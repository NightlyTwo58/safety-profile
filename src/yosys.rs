//! Yosys subprocess helpers: baseline timing, rename timing, normalization.

use std::{
    fs,
    path::Path,
    process::{Command, Output},
    time::Instant,
};

/// Target bytes of design processed per rename sample; sets the repeat count.
const RENAME_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

/// Quote a path for use inside a Yosys script.
pub fn quote(path: &Path) -> String {
    format!(
        "\"{}\"",
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

/// Raw timings reported by Yosys for one pipeline invocation.
pub struct PipelineRun {
    pub total_micros: u128,
    pub stages: Vec<(String, u128)>,
}

/// Run a pipeline and collect Yosys's own per-command timing report.
///
/// Unlike the total, which is wall-clock time and includes process startup,
/// stage times are the CPU times Yosys attributes to each command.
pub fn run_pipeline(script: &str) -> Result<PipelineRun, String> {
    let start = Instant::now();
    let output = capture(&["-Q", "-d"], script)?;
    let total_micros = start.elapsed().as_micros();
    let report = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let stages = pipeline_stage_micros(&report)
        .ok_or("could not read Yosys pipeline stage timings from -d output")?;
    Ok(PipelineRun {
        total_micros,
        stages,
    })
}

/// Run Yosys with `flags` and `script`, capturing its output.
fn capture(flags: &[&str], script: &str) -> Result<Output, String> {
    let output = Command::new("yosys")
        .args(flags)
        .args(["-p", script])
        .output()
        .map_err(|e| format!("failed to spawn yosys: {e}"))?;
    if output.status.success() {
        Ok(output)
    } else {
        let stderr = String::from_utf8_lossy(&output.stderr);
        Err(format!("yosys exited with {}\n{stderr}", output.status))
    }
}

/// Script for the baseline flow equivalent to this crate's pipeline.
pub fn pipeline_script(input: &Path, _output: &Path) -> String {
    format!(
        "read_verilog {}; opt_expr; opt_clean; write_verilog -noattr",
        quote(input)
    )
}

pub fn write_checkpoint(input: &Path, checkpoint: &Path) -> Result<(), String> {
    capture(&["-Q"], &format!("read_verilog {}; write_ilang {}", quote(input), quote(checkpoint))).map(|_| ())
}

pub fn checkpoint_pipeline_script(checkpoint: &Path, _output: &Path) -> String {
    format!("read_ilang {}; opt_expr; opt_clean; write_verilog -noattr", quote(checkpoint))
}

/// Peak resident memory after each command in the baseline pipeline.
///
/// Yosys prints one process-wide high-water mark at the end of an invocation.
/// To make that value stage-specific, each sample is a fresh invocation ending
/// at the relevant command.  The returned values are therefore cumulative
/// high-water marks, and callers turn them into per-stage increments.
pub fn pipeline_stage_peak_bytes(input: &Path) -> Result<Vec<u64>, String> {
    pipeline_stage_peak_bytes_from_read(format!("read_verilog {}", quote(input)))
}

pub fn checkpoint_pipeline_stage_peak_bytes(checkpoint: &Path) -> Result<Vec<u64>, String> {
    pipeline_stage_peak_bytes_from_read(format!("read_ilang {}", quote(checkpoint)))
}

fn pipeline_stage_peak_bytes_from_read(read: String) -> Result<Vec<u64>, String> {
    let prefixes = [
        read.clone(),
        format!("{read}; opt_expr"),
        format!("{read}; opt_expr; opt_clean"),
        format!("{read}; opt_expr; opt_clean; write_verilog -noattr"),
    ];
    prefixes.iter().map(|script| peak_bytes(script)).collect()
}

/// Number of rename pairs per sample, scaled inversely with design size.
pub fn rename_rounds(input: &Path) -> Result<usize, String> {
    let bytes = fs::metadata(input)
        .map_err(|e| format!("{}: {e}", input.display()))?
        .len()
        .max(1);
    Ok((RENAME_BUDGET_BYTES / bytes).clamp(1, 1_000) as usize)
}

/// Script that reloads the design and runs the rename pair `rounds` times.
fn rename_script(read: String, rounds: usize) -> String {
    let mut script = format!("{read}; design -save profiler_rename_base; ");
    for _ in 0..rounds {
        script.push_str(
            "design -load profiler_rename_base; rename -hide *; rename -enumerate -pattern __%__ *; ",
        );
    }
    script
}

/// Extra peak resident memory attributable to one Yosys rename pair.
///
/// The baseline includes parsing and saving the design.  Measuring the pair in
/// a fresh process and subtracting that baseline keeps this comparable with
/// Safety's separately measured rename pass.
pub fn rename_peak_bytes(input: &Path) -> Result<u64, String> {
    rename_peak_bytes_from_read(format!("read_verilog {}", quote(input)))
}

pub fn checkpoint_rename_peak_bytes(checkpoint: &Path) -> Result<u64, String> {
    rename_peak_bytes_from_read(format!("read_ilang {}", quote(checkpoint)))
}

fn rename_peak_bytes_from_read(read: String) -> Result<u64, String> {
    let setup = format!("{read}; design -save profiler_rename_base");
    let baseline = peak_bytes(&setup)?;
    let with_rename = peak_bytes(&rename_script(read, 1))?;
    Ok(with_rename.saturating_sub(baseline))
}

/// Seconds attributed to `rename` in a Yosys `-d` timing report.
fn rename_seconds(report: &str) -> Option<f64> {
    let timings = report.split("Time spent:").last()?;
    timings.lines().find_map(|line| {
        let fields: Vec<_> = line.split_whitespace().collect();
        if fields.last() != Some(&"rename") {
            return None;
        }
        let sec = fields.iter().position(|f| *f == "sec")?;
        fields.get(sec.checked_sub(1)?)?.parse().ok()
    })
}

/// Parse the per-command entries from Yosys's detailed timing report.
fn pipeline_stage_micros(report: &str) -> Option<Vec<(String, u128)>> {
    let timings = report.rsplit_once("Time spent:")?.1;
    let commands = if timings.contains("read_ilang") {
        ["read_ilang", "opt_expr", "opt_clean", "write_verilog"]
    } else {
        ["read_verilog", "opt_expr", "opt_clean", "write_verilog"]
    };
    commands
        .into_iter()
        .map(|command| {
            let entries: Vec<_> = timings
                .split([',', '\n'])
                .filter(|entry| entry.contains(command))
                .collect();
            (!entries.is_empty()).then(|| {
                let seconds = entries
                    .into_iter()
                    .filter_map(seconds_in_timing_entry)
                    .sum::<f64>();
                (command.to_string(), (seconds * 1_000_000.0).round() as u128)
            })
        })
        .collect()
}

/// Find the number immediately before `sec`, accepting `0 sec)` as well as
/// `1.5 sec rename`.
fn seconds_in_timing_entry(entry: &str) -> Option<f64> {
    let fields: Vec<_> = entry.split_whitespace().collect();
    let sec = fields.iter().position(|field| field.trim_matches(|c| c == '(' || c == ')') == "sec")?;
    fields.get(sec.checked_sub(1)?)?.trim_matches(|c| c == '(' || c == ')').parse().ok()
}

/// Microseconds per rename pair, read from Yosys's own timing report.
///
/// Excludes parsing and process startup.
pub fn rename_micros(input: &Path, rounds: usize) -> Result<u128, String> {
    rename_micros_from_read(format!("read_verilog {}", quote(input)), rounds)
}

pub fn checkpoint_rename_micros(checkpoint: &Path, rounds: usize) -> Result<u128, String> {
    rename_micros_from_read(format!("read_ilang {}", quote(checkpoint)), rounds)
}

fn rename_micros_from_read(read: String, rounds: usize) -> Result<u128, String> {
    let output = capture(&["-Q", "-d"], &rename_script(read, rounds))?;
    let report = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let seconds =
        rename_seconds(&report).ok_or("could not read rename timing from Yosys -d output")?;
    Ok((seconds * 1_000_000.0 / rounds as f64).round() as u128)
}

/// Normalize raw primitives into named cell instances via `techmap`.
pub fn normalize(input: &Path, output: &Path, techmap: &Path) -> Result<(), String> {
    let script = format!(
        "read_verilog {}; proc; techmap -map {}; clean -purge; write_verilog -noattr {}",
        quote(input),
        quote(techmap),
        quote(output),
    );
    capture(&["-q"], &script).map(|_| ())
}

/// Peak resident memory of a Yosys run in bytes.
pub fn peak_bytes(script: &str) -> Result<u64, String> {
    let output = capture(&["-Q"], script)?;
    let log = format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    peak_mb(&log)
        .map(|mb| (mb * 1024.0 * 1024.0) as u64)
        .ok_or_else(|| "could not read peak memory from Yosys output".to_string())
}

fn peak_mb(log: &str) -> Option<f64> {
    let (_, tail) = log.rsplit_once("MEM:")?;
    tail.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_special_characters() {
        assert_eq!(quote(Path::new("a b.v")), "\"a b.v\"");
        assert_eq!(quote(Path::new("a\"b")), "\"a\\\"b\"");
    }

    #[test]
    fn rename_script_repeats() {
        let s = rename_script("read_verilog \"x.v\"".into(), 3);
        assert_eq!(s.matches("rename -hide").count(), 3);
    }

    #[test]
    fn parses_rename_seconds() {
        let report = "Time spent: 50% 3x foo (0 sec)\n  1.5 sec rename";
        assert_eq!(rename_seconds(report), Some(1.5));
        assert_eq!(rename_seconds("no timings"), None);
    }

    #[test]
    fn parses_pipeline_stage_seconds() {
        let report = "Time spent: 40% 1x read_verilog (1.2 sec), 30% 1x opt_expr (0.9 sec), 20% 1x opt_clean (0.6 sec), 10% 1x write_verilog (0.3 sec)";
        assert_eq!(
            pipeline_stage_micros(report),
            Some(vec![
                ("read_verilog".into(), 1_200_000),
                ("opt_expr".into(), 900_000),
                ("opt_clean".into(), 600_000),
                ("write_verilog".into(), 300_000),
            ])
        );
    }

    #[test]
    fn parses_peak_mb() {
        let log = "End of script. Logfile hash: 0123, CPU: user 0.01s system 0.01s, MEM: 26.35 MB peak\n";
        assert_eq!(peak_mb(log), Some(26.35));
        assert_eq!(peak_mb("no footer"), None);
    }
}
