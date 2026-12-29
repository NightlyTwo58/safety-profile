//! Peak heap usage per pipeline stage, measured with a tracking allocator.
//!
//! `peak` is the highest live heap above the stage's starting level;
//! `retained` is the growth still live when the stage ends. `total` is the
//! highest live heap of the whole run above its starting level.

use clap::Parser;
use safety_profiler::{
    STAGE_NAMES,
    cli::{InputArgs, exit_code},
    io::{OutDir, file_stem, read_verilog_source, write_file},
    mem::{self, TrackingAlloc},
    profile_memory, run_pipeline,
    yosys::{self, Design},
};
use std::{fmt::Write as _, path::Path, process::ExitCode};

#[global_allocator]
static ALLOC: TrackingAlloc = TrackingAlloc;

/// Profile heap usage of the pipeline stages.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Skip Yosys
    #[arg(long)]
    no_yosys: bool,

    #[command(flatten)]
    input: InputArgs,
}

fn yosys_peak(input: &Path) -> Result<usize, String> {
    let script = yosys::pipeline_script(Design::Verilog(input));
    let peak = yosys::measure_peak_bytes(&script).map_err(|e| format!("yosys error: {e}"))?;
    Ok(peak as usize)
}

fn run(cli: Cli) -> Result<usize, String> {
    let inputs = cli.input.select_inputs()?;

    let out = OutDir::new(&cli.input.out_dir);
    let mut header = format!("{:<18}", "circuit");
    for s in STAGE_NAMES {
        let _ = write!(header, " {s:>9}");
    }
    let _ = write!(header, " {:>9}", "total");
    if !cli.no_yosys {
        let _ = write!(header, " {:>9}", "yosys");
    }
    println!("=== Peak memory per stage (KiB) ===\n\n{header}");
    let mut safety_csv = String::from("Safety,statistic,circuit\n");
    let mut compare_csv = String::from("Yosys,Safety,statistic,circuit\n");
    let mut failures = 0;

    for input in &inputs {
        let name = file_stem(input);
        let result = read_verilog_source(input)
            .map_err(|e| format!("read error: {e}"))
            .and_then(|src| {
                // Untimed warmup, so one-time allocations are not counted.
                run_pipeline(&src, input).map_err(|e| format!("pipeline error: {e}"))?;
                profile_memory(&src, input)
            });
        let usage = match result {
            Ok(u) => u,
            Err(e) => {
                eprintln!("  {name}: {e}");
                failures += 1;
                continue;
            }
        };

        let (peak, retained) = mem::total_usage(&usage);
        let mut line = format!("{name:<18}");
        for (stage, u) in STAGE_NAMES.iter().zip(&usage) {
            let _ = write!(line, " {:>9.1}", u.peak as f64 / 1024.0);
            let _ = writeln!(safety_csv, "{},{} peak bytes,{name}", u.peak, stage);
            let _ = writeln!(safety_csv, "{},{} retained bytes,{name}", u.retained, stage);
        }
        let _ = write!(line, " {:>9.1}", peak as f64 / 1024.0);
        let _ = writeln!(safety_csv, "{peak},total peak bytes,{name}");
        let _ = writeln!(safety_csv, "{retained},total retained bytes,{name}");
        if !cli.no_yosys {
            match yosys_peak(input) {
                Ok(y) => {
                    let _ = write!(line, " {:>9.1}", y as f64 / 1024.0);
                    let _ = writeln!(compare_csv, "{y},{peak},peak bytes,{name}");
                }
                Err(e) => {
                    eprintln!("  {name}: {e}");
                    failures += 1;
                }
            }
        }
        println!("{line}");
    }

    let dir = out.stats_dir().map_err(|e| e.to_string())?;
    let safety_path = dir.join("Safety memory.csv");
    write_file(&safety_path, safety_csv)?;
    let compare_path = dir.join("compare memory.csv");
    write_file(&compare_path, compare_csv)?;
    eprintln!(
        "\nWritten to {} and {}",
        safety_path.display(),
        compare_path.display()
    );
    Ok(failures)
}

fn main() -> ExitCode {
    exit_code(run(Cli::parse()), "circuit")
}
