//! Compare this pipeline against a Yosys baseline on Verilog circuits.
//!
//! Both tools are reported as raw timing data. Yosys stage timings come from
//! its detailed timing report; total timings are wall-clock measurements.

use clap::Parser;
use safety_profiler::{
    flame,
    io::{collect_inputs, exclude_inputs, stem, OutDir},
    mem::{self, TrackingAlloc},
    report::{RenameRow, Report, Row, YosysRow},
    run_pipeline, run_rename_nets, stage_clean, stage_compile, stage_emit, stage_fold,
    stage_parse, stage_rename_nets,
    stats::Summary,
    yosys, STAGE_NAMES,
};

#[global_allocator]
static ALLOC: TrackingAlloc = TrackingAlloc;
use std::{
    path::{Path, PathBuf},
    process::ExitCode,
    time::Duration,
};

/// Benchmark the safety pass pipeline against Yosys.
#[derive(Parser)]
#[command(version)]
struct Cli {
    /// Verilog files and/or directories to benchmark.
    #[arg(value_name = "PATH", default_value = "inputs")]
    paths: Vec<PathBuf>,

    /// Only run circuits whose file stem contains this substring.
    #[arg(short, long)]
    filter: Option<String>,

    /// Skip circuits whose file stem contains this substring (repeatable).
    #[arg(long = "exclude", value_name = "TEXT")]
    excludes: Vec<String>,

    /// Root directory for generated artifacts.
    #[arg(short, long, default_value = "output")]
    out_dir: PathBuf,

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

/// Run `f` for the warmup count, then the timed count, and summarize the timed runs.
fn sample(cli: &Cli, mut f: impl FnMut() -> Result<u128, String>) -> Result<Summary, String> {
    for _ in 0..cli.warmup {
        f()?;
    }
    let samples = (0..cli.iters.max(1))
        .map(|_| f())
        .collect::<Result<Vec<_>, _>>()?;
    Ok(Summary::from_micros(&samples))
}

/// Per-stage and total summaries for our pipeline, plus the last emitted Verilog.
fn measure_ours(
    cli: &Cli,
    src: &str,
    path: &Path,
) -> Result<(Vec<Summary>, Summary, String), String> {
    let run = || run_pipeline(src, path).map_err(|e| format!("pipeline error: {e}"));
    for _ in 0..cli.warmup {
        run()?;
    }
    let iters = cli.iters.max(1);
    let mut per_stage = vec![Vec::with_capacity(iters); STAGE_NAMES.len()];
    let mut totals = Vec::with_capacity(iters);
    let mut verilog = String::new();
    for _ in 0..iters {
        let result = run()?;
        for (samples, name) in per_stage.iter_mut().zip(STAGE_NAMES) {
            samples.push(result.stage(name).micros());
        }
        totals.push(result.total_micros());
        verilog = result.verilog;
    }
    let stages = per_stage.iter().map(|s| Summary::from_micros(s)).collect();
    Ok((stages, Summary::from_micros(&totals), verilog))
}

fn measure_yosys(cli: &Cli, input: &Path) -> Result<YosysRow, String> {
    let script = yosys::pipeline_script(input, Path::new("-"));
    for _ in 0..cli.warmup {
        yosys::run_pipeline(&script).map_err(|e| format!("yosys error: {e}"))?;
    }
    let mut totals = Vec::with_capacity(cli.iters.max(1));
    let mut stages = vec![Vec::with_capacity(cli.iters.max(1)); 4];
    let mut names = Vec::new();
    for _ in 0..cli.iters.max(1) {
        let run = yosys::run_pipeline(&script).map_err(|e| format!("yosys error: {e}"))?;
        totals.push(run.total_micros);
        if names.is_empty() {
            names = run.stages.iter().map(|(name, _)| name.clone()).collect();
        }
        for (samples, (_, micros)) in stages.iter_mut().zip(run.stages) {
            samples.push(micros);
        }
    }
    let cumulative = yosys::pipeline_stage_peak_bytes(input)
        .map_err(|e| format!("yosys memory error: {e}"))?;
    let mut previous = 0;
    let memory = cumulative.iter().map(|&peak| {
        let increment = peak.saturating_sub(previous);
        previous = previous.max(peak);
        increment
    }).collect();
    Ok(YosysRow {
        pipeline: Summary::from_micros(&totals),
        stages: names.into_iter().zip(stages).map(|(name, samples)| (name, Summary::from_micros(&samples))).collect(),
        memory,
        total_memory: cumulative.into_iter().max().unwrap_or(0),
    })
}

struct Usage { start: usize, peak: usize }

fn measure_memory<T>(f: impl FnOnce() -> Result<T, safety_profiler::PipelineError>) -> Result<(T, Usage), String> {
    let start = mem::reset_peak();
    let value = f().map_err(|e| e.to_string())?;
    Ok((value, Usage { start, peak: mem::peak().saturating_sub(start) }))
}

/// Return incremental stage peaks and the full-pipeline peak, all in bytes.
fn measure_our_memory(src: &str, path: &Path) -> Result<(Vec<u64>, u64), String> {
    let (ast, parse) = measure_memory(|| stage_parse(src, path))?;
    let (netlist, compile) = measure_memory(|| stage_compile(&ast))?;
    let (_, clean1) = measure_memory(|| stage_clean(&netlist))?;
    let (_, fold) = measure_memory(|| stage_fold(&netlist))?;
    let (_, clean2) = measure_memory(|| stage_clean(&netlist))?;
    let (_, emit) = measure_memory(|| stage_emit(&netlist))?;
    let usage = vec![parse, compile, clean1, fold, clean2, emit];
    let base = usage[0].start;
    let total = usage.iter().map(|u| u.start.saturating_sub(base) + u.peak).max().unwrap_or(0) as u64;
    Ok((usage.iter().map(|u| u.peak as u64).collect(), total))
}

fn measure_rename(cli: &Cli, input: &Path, src: &str) -> Result<RenameRow, String> {
    let ours = sample(cli, || {
        run_rename_nets(src, input)
            .map(|stage| stage.micros())
            .map_err(|e| format!("rename nets error: {e}"))
    })?;
    // Setup is deliberately outside this measurement, matching the timing:
    // rename is a distinct operation, not part of the normal pipeline.
    let ast = stage_parse(src, input).map_err(|e| e.to_string())?;
    let netlist = stage_compile(&ast).map_err(|e| e.to_string())?;
    let (_, usage) = measure_memory(|| stage_rename_nets(&netlist))?;
    let (yosys, yosys_memory, yosys_rounds) = if cli.no_yosys {
        (None, None, 0)
    } else {
        let rounds = yosys::rename_rounds(input)?;
        let summary = sample(cli, || yosys::rename_micros(input, rounds))
            .map_err(|e| format!("yosys rename error: {e}"))?;
        let memory = yosys::rename_peak_bytes(input)?;
        (Some(summary), Some(memory), rounds)
    };
    Ok(RenameRow {
        ours,
        ours_memory: usage.peak as u64,
        yosys,
        yosys_memory,
        yosys_rounds,
    })
}

/// Measure one circuit with our pipeline and, unless disabled, Yosys.
fn bench(cli: &Cli, input: &Path, src: &str, name: &str) -> Result<Row, String> {
    let (stages, ours, _verilog) = measure_ours(cli, src, input)?;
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
    let svg = out.pipeline_flamegraph(name).map_err(|e| e.to_string())?;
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
    let mut inputs = collect_inputs(&cli.paths, cli.filter.as_deref())?;
    let excluded = exclude_inputs(&mut inputs, &cli.excludes);
    if excluded > 0 {
        eprintln!("Excluded {excluded} input(s) by --exclude.");
    }
    if inputs.is_empty() {
        return Err("no matching .v files remain after exclusions".into());
    }

    let out = OutDir::new(&cli.out_dir);
    let mut report = Report::new();
    print!("{}", report.table_header());

    let mut failures = 0;
    for input in &inputs {
        let name = stem(input);
        let measured = safety_profiler::io::read_source(input)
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
        let dir = out.stats().map_err(|e| e.to_string())?;
        report.write_csvs(&dir)?;
        eprintln!("\nStats written to {}", dir.display());
    }
    Ok(failures)
}

fn main() -> ExitCode {
    match run(Cli::parse()) {
        Ok(0) => ExitCode::SUCCESS,
        Ok(n) => {
            eprintln!("{n} circuit(s) failed.");
            ExitCode::FAILURE
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
