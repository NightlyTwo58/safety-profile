//! Compare this pipeline against a Yosys baseline on Verilog circuits.
//!
//! Both tools are reported as raw timing data. Yosys stage timings come from
//! its detailed timing report; total timings are wall-clock measurements.

use clap::Parser;
use safety_profiler::{
    STAGE_NAMES,
    cli::{InputArgs, exit_code},
    compile_source, flame,
    io::{OutDir, file_stem, read_verilog_source},
    mem::{self, TrackingAlloc},
    profile_memory,
    report::{RenameRow, Report, Row, YosysRow},
    run_pipeline, run_rename_nets, stage_rename_nets,
    stats::Summary,
    yosys::{self, Design},
};
use std::{path::Path, process::ExitCode, time::Duration};

#[global_allocator]
static ALLOC: TrackingAlloc = TrackingAlloc;

/// Benchmark the safety pass pipeline against Yosys.
#[derive(Parser)]
#[command(version)]
struct Cli {
    #[command(flatten)]
    input: InputArgs,

    /// Timed iterations per circuit and tool.
    #[arg(short, long, default_value_t = 20)]
    iters: usize,

    /// Untimed warmup iterations per circuit and tool.
    #[arg(long, default_value_t = 3)]
    warmup: usize,

    /// Record the sequential net-renaming measurements.
    #[arg(long)]
    rename: bool,

    /// Skip Yosys.
    #[arg(long)]
    no_yosys: bool,

    /// Write a flamegraph per circuit.
    #[arg(long)]
    flamegraph: bool,

    /// Wall-clock budget per flamegraph, in seconds.
    #[arg(long, default_value_t = 2.0)]
    flame_secs: f64,
}

/// Run `f` for the warmup count, then return the results of the timed runs.
fn repeat<T>(cli: &Cli, mut f: impl FnMut() -> Result<T, String>) -> Result<Vec<T>, String> {
    for _ in 0..cli.warmup {
        f()?;
    }
    (0..cli.iters.max(1)).map(|_| f()).collect()
}

/// Per-stage and total timing summaries for our pipeline.
fn time_ours(cli: &Cli, src: &str, path: &Path) -> Result<(Vec<Summary>, Summary), String> {
    let runs = repeat(cli, || {
        run_pipeline(src, path).map_err(|e| format!("pipeline error: {e}"))
    })?;
    let stages = STAGE_NAMES
        .iter()
        .map(|name| {
            let samples: Vec<_> = runs.iter().map(|r| r.stage(name).micros()).collect();
            Summary::from_micros(&samples)
        })
        .collect();
    let totals: Vec<_> = runs.iter().map(|r| r.total_micros()).collect();
    Ok((stages, Summary::from_micros(&totals)))
}

/// Peak memory added by each command, from cumulative peaks.
fn added_peaks(cumulative: &[u64]) -> Vec<u64> {
    let mut high = 0;
    cumulative
        .iter()
        .map(|&peak| {
            let added = peak.saturating_sub(high);
            high = high.max(peak);
            added
        })
        .collect()
}

fn measure_yosys(cli: &Cli, input: &Path) -> Result<YosysRow, String> {
    let design = Design::Verilog(input);
    let runs = repeat(cli, || {
        yosys::time_pipeline(design).map_err(|e| format!("yosys error: {e}"))
    })?;
    let totals: Vec<_> = runs.iter().map(|r| r.total_micros).collect();
    let stages = runs[0]
        .stages
        .iter()
        .enumerate()
        .map(|(i, (name, _))| {
            let samples: Vec<_> = runs.iter().map(|r| r.stages[i].1).collect();
            (name.clone(), Summary::from_micros(&samples))
        })
        .collect();
    let cumulative =
        yosys::measure_stage_peak_bytes(design).map_err(|e| format!("yosys memory error: {e}"))?;
    Ok(YosysRow {
        pipeline: Summary::from_micros(&totals),
        stages,
        memory: added_peaks(&cumulative),
        total_memory: cumulative.into_iter().max().unwrap_or(0),
    })
}

/// Per-stage peaks and the full-pipeline peak of our pipeline, in bytes.
fn measure_our_memory(src: &str, path: &Path) -> Result<(Vec<u64>, u64), String> {
    let usage = profile_memory(src, path)?;
    let (total, _) = mem::total_usage(&usage);
    Ok((usage.iter().map(|u| u.peak as u64).collect(), total as u64))
}

fn measure_rename(cli: &Cli, input: &Path, src: &str) -> Result<RenameRow, String> {
    let samples = repeat(cli, || {
        run_rename_nets(src, input)
            .map(|stage| stage.micros())
            .map_err(|e| format!("rename nets error: {e}"))
    })?;
    // Parsing and compilation are excluded, matching the timing.
    let netlist = compile_source(src, input).map_err(|e| e.to_string())?;
    let (_, usage) = mem::measure(|| stage_rename_nets(&netlist))?;

    let mut row = RenameRow {
        ours: Summary::from_micros(&samples),
        ours_memory: usage.peak as u64,
        yosys: None,
        yosys_memory: None,
        yosys_rounds: 0,
    };
    if !cli.no_yosys {
        let design = Design::Verilog(input);
        let rounds = yosys::rename_rounds(input)?;
        let samples = repeat(cli, || yosys::time_rename(design, rounds))
            .map_err(|e| format!("yosys rename error: {e}"))?;
        row.yosys = Some(Summary::from_micros(&samples));
        row.yosys_memory = Some(yosys::measure_rename_peak_bytes(design)?);
        row.yosys_rounds = rounds;
    }
    Ok(row)
}

/// Measure one circuit with our pipeline and, unless disabled, Yosys.
fn bench(cli: &Cli, input: &Path, src: &str, name: &str) -> Result<Row, String> {
    let (stages, ours) = time_ours(cli, src, input)?;
    let (stage_memory, total_memory) = measure_our_memory(src, input)?;
    let rename = if cli.rename {
        Some(measure_rename(cli, input, src)?)
    } else {
        None
    };
    let baseline = if cli.no_yosys {
        None
    } else {
        Some(measure_yosys(cli, input)?)
    };
    Ok(Row {
        name: name.to_string(),
        stages,
        stage_memory,
        total_memory,
        ours,
        rename,
        yosys: baseline,
    })
}

fn write_flamegraph(
    cli: &Cli,
    out: &OutDir,
    input: &Path,
    src: &str,
    name: &str,
) -> Result<(), String> {
    let svg = out.flamegraph_path(name).map_err(|e| e.to_string())?;
    let budget = Duration::from_secs_f64(cli.flame_secs);
    let iters = flame::profile_pipeline(src, input, budget, &svg)?;
    eprintln!(
        "  {name}: flamegraph ({iters} iterations) -> {}",
        svg.display()
    );
    Ok(())
}

/// Run every selected circuit; returns the number that failed.
fn run(cli: Cli) -> Result<usize, String> {
    let inputs = cli.input.select_inputs()?;

    let out = OutDir::new(&cli.input.out_dir);
    let mut report = Report::new();
    print!("{}", report.table_header());

    let mut failures = 0;
    for input in &inputs {
        let name = file_stem(input);
        let measured = read_verilog_source(input)
            .map_err(|e| format!("read error: {e}"))
            .and_then(|src| bench(&cli, input, &src, &name).map(|row| (src, row)));
        let (src, row) = match measured {
            Ok(v) => v,
            Err(e) => {
                eprintln!("  {name}: {e}");
                failures += 1;
                continue;
            }
        };

        print!("{}", report.table_row(&row));
        report.push(row);

        let flame = cli
            .flamegraph
            .then(|| write_flamegraph(&cli, &out, input, &src, &name));
        if let Some(Err(e)) = flame {
            eprintln!("  {name}: flamegraph failed: {e}");
        }
    }

    if report.is_empty() {
        eprintln!("\nNo successful comparisons; no stats files written.");
    } else {
        let dir = out.stats_dir().map_err(|e| e.to_string())?;
        report.write_csvs(&dir)?;
        eprintln!("\nStats written to {}", dir.display());
    }
    Ok(failures)
}

fn main() -> ExitCode {
    exit_code(run(Cli::parse()), "circuit")
}
