//! Yosys subprocess helpers: baseline timing and memory, rename, normalization.

use crate::io::path_error;
use std::{
    fs,
    path::Path,
    process::{Command, Output},
    time::Instant,
};

/// Target bytes of design processed per rename sample; sets the repeat count.
const RENAME_BUDGET_BYTES: u64 = 16 * 1024 * 1024;

/// Baseline commands run after the design is read.
const PIPELINE_COMMANDS: [&str; 3] = ["opt_expr", "opt_clean", "write_verilog -noattr"];

/// A design on disk, in the format Yosys reads it from.
#[derive(Debug, Clone, Copy)]
pub enum Design<'a> {
    Verilog(&'a Path),
    Checkpoint(&'a Path),
}

impl Design<'_> {
    fn read_pass(self) -> &'static str {
        match self {
            Self::Verilog(_) => "read_verilog",
            Self::Checkpoint(_) => "read_ilang",
        }
    }

    fn read_command(self) -> String {
        let (Self::Verilog(path) | Self::Checkpoint(path)) = self;
        format!("{} {}", self.read_pass(), quote_path(path))
    }
}

/// Quote a path for use inside a Yosys script.
pub fn quote_path(path: &Path) -> String {
    format!(
        "\"{}\"",
        path.to_string_lossy()
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
    )
}

/// Run Yosys with `flags` and `script`.
fn run_yosys(flags: &[&str], script: &str) -> Result<Output, String> {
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

/// Stdout followed by stderr.
fn log_text(output: &Output) -> String {
    format!(
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    )
}

/// The read command followed by the first `count` pipeline commands.
fn script_prefix(design: Design, count: usize) -> String {
    let mut script = design.read_command();
    for command in &PIPELINE_COMMANDS[..count] {
        script.push_str("; ");
        script.push_str(command);
    }
    script
}

/// Script for the baseline flow equivalent to this crate's pipeline.
pub fn pipeline_script(design: Design) -> String {
    script_prefix(design, PIPELINE_COMMANDS.len())
}

/// Save `input` as an RTLIL checkpoint.
pub fn write_checkpoint(input: &Path, checkpoint: &Path) -> Result<(), String> {
    let script = format!(
        "{}; write_ilang {}",
        Design::Verilog(input).read_command(),
        quote_path(checkpoint)
    );
    run_yosys(&["-Q"], &script).map(|_| ())
}

/// Timings of one baseline pipeline invocation.
pub struct PipelineRun {
    /// Wall-clock time, including process startup.
    pub total_micros: u128,
    /// CPU time Yosys attributes to each command.
    pub stages: Vec<(String, u128)>,
}

/// Run the baseline pipeline and collect its timings.
pub fn time_pipeline(design: Design) -> Result<PipelineRun, String> {
    let start = Instant::now();
    let output = run_yosys(&["-Q", "-d"], &pipeline_script(design))?;
    let total_micros = start.elapsed().as_micros();
    let stages = parse_stage_micros(&log_text(&output), design.read_pass())
        .ok_or("could not read Yosys pipeline stage timings from -d output")?;
    Ok(PipelineRun {
        total_micros,
        stages,
    })
}

/// Peak resident memory of a Yosys run in bytes.
pub fn measure_peak_bytes(script: &str) -> Result<u64, String> {
    let output = run_yosys(&["-Q"], script)?;
    parse_peak_mb(&log_text(&output))
        .map(|mb| (mb * 1024.0 * 1024.0) as u64)
        .ok_or_else(|| "could not read peak memory from Yosys output".to_string())
}

/// Cumulative peak memory through each baseline command.
///
/// Each value comes from a fresh invocation ending at that command.
pub fn measure_stage_peak_bytes(design: Design) -> Result<Vec<u64>, String> {
    (0..=PIPELINE_COMMANDS.len())
        .map(|count| measure_peak_bytes(&script_prefix(design, count)))
        .collect()
}

/// Number of rename pairs per sample, scaled inversely with design size.
pub fn rename_rounds(input: &Path) -> Result<usize, String> {
    let bytes = fs::metadata(input)
        .map_err(|e| path_error(input, e))?
        .len()
        .max(1);
    Ok((RENAME_BUDGET_BYTES / bytes).clamp(1, 1_000) as usize)
}

/// Script that reads the design, saves it, then reloads and renames `rounds` times.
fn rename_script(design: Design, rounds: usize) -> String {
    let mut script = format!(
        "{}; design -save profiler_rename_base",
        design.read_command()
    );
    for _ in 0..rounds {
        script.push_str(
            "; design -load profiler_rename_base; rename -hide *; rename -enumerate -pattern __%__ *",
        );
    }
    script
}

/// Extra peak memory of one rename pair over reading and saving the design.
pub fn measure_rename_peak_bytes(design: Design) -> Result<u64, String> {
    let baseline = measure_peak_bytes(&rename_script(design, 0))?;
    let with_rename = measure_peak_bytes(&rename_script(design, 1))?;
    Ok(with_rename.saturating_sub(baseline))
}

/// Microseconds per rename pair, as reported by Yosys.
pub fn time_rename(design: Design, rounds: usize) -> Result<u128, String> {
    let output = run_yosys(&["-Q", "-d"], &rename_script(design, rounds))?;
    let seconds = parse_pass_seconds(&log_text(&output), "rename")
        .ok_or("could not read rename timing from Yosys -d output")?;
    Ok((seconds * 1_000_000.0 / rounds as f64).round() as u128)
}

/// Map raw primitives to named cell instances with `techmap`.
pub fn normalize(input: &Path, output: &Path, techmap: &Path) -> Result<(), String> {
    let script = format!(
        "{}; proc; techmap -map {}; clean -purge; write_verilog -noattr {}",
        Design::Verilog(input).read_command(),
        quote_path(techmap),
        quote_path(output),
    );
    run_yosys(&["-q"], &script).map(|_| ())
}

/// Total seconds for `pass` in a `-d` timing report.
///
/// Records end in `<seconds> sec <pass>`, one per line.
fn parse_pass_seconds(report: &str, pass: &str) -> Option<f64> {
    let (_, timings) = report.rsplit_once("Time spent:")?;
    timings
        .lines()
        .filter_map(|line| {
            let fields: Vec<_> = line.split_whitespace().collect();
            match fields[..] {
                [.., seconds, "sec", name] if name == pass => seconds.parse::<f64>().ok(),
                _ => None,
            }
        })
        .reduce(|a, b| a + b)
}

/// Time of each pipeline pass in microseconds.
fn parse_stage_micros(report: &str, read_pass: &str) -> Option<Vec<(String, u128)>> {
    std::iter::once(read_pass)
        .chain(PIPELINE_COMMANDS)
        .map(|command| {
            let pass = command.split_whitespace().next()?;
            let seconds = parse_pass_seconds(report, pass)?;
            Some((pass.to_string(), (seconds * 1_000_000.0).round() as u128))
        })
        .collect()
}

/// Peak memory in MB from the Yosys footer.
fn parse_peak_mb(log: &str) -> Option<f64> {
    let (_, tail) = log.rsplit_once("MEM:")?;
    tail.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_special_characters() {
        assert_eq!(quote_path(Path::new("a b.v")), "\"a b.v\"");
        assert_eq!(quote_path(Path::new("a\"b")), "\"a\\\"b\"");
    }

    #[test]
    fn rename_script_repeats() {
        let s = rename_script(Design::Verilog(Path::new("x.v")), 3);
        assert_eq!(s.matches("rename -hide").count(), 3);
    }

    #[test]
    fn parses_rename_seconds() {
        let report = "Time spent: 50% 3x foo (0 sec)\n  1.5 sec rename";
        assert_eq!(parse_pass_seconds(report, "rename"), Some(1.5));
        assert_eq!(parse_pass_seconds("no timings", "rename"), None);
    }

    #[test]
    fn parses_pipeline_stage_seconds() {
        let report = "Time spent:\n  40%     1 calls    1.200 sec read_verilog\n  30%     1 calls    0.900 sec opt_expr\n  20%     1 calls    0.600 sec opt_clean\n  10%     1 calls    0.300 sec write_verilog\n";
        assert_eq!(
            parse_stage_micros(report, "read_verilog"),
            Some(vec![
                ("read_verilog".into(), 1_200_000),
                ("opt_expr".into(), 900_000),
                ("opt_clean".into(), 600_000),
                ("write_verilog".into(), 300_000),
            ])
        );
    }

    #[test]
    fn detailed_timing_does_not_cross_assign_stages() {
        let report = "Time spent:\n  94%     1 calls   46.859 sec read_verilog\n   3%     1 calls    1.500 sec opt_expr\n   2%     1 calls    0.900 sec opt_clean\n   1%     1 calls    0.300 sec write_verilog\n";
        let stages = parse_stage_micros(report, "read_verilog").unwrap();
        assert_eq!(stages[0].1, 46_859_000);
        assert_eq!(stages[1].1, 1_500_000);
        assert_eq!(stages[2].1, 900_000);
        assert_eq!(stages[3].1, 300_000);
    }

    #[test]
    fn parses_peak_mb() {
        let log =
            "End of script. Logfile hash: 0123, CPU: user 0.01s system 0.01s, MEM: 26.35 MB peak\n";
        assert_eq!(parse_peak_mb(log), Some(26.35));
        assert_eq!(parse_peak_mb("no footer"), None);
    }
}
