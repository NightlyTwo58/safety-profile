//! Checkpoints: saved netlists that later runs load instead of the original input.

use crate::{
    compile_source,
    io::{OutDir, path_error, read_verilog_source, write_file},
    stage_emit, yosys,
};
use std::path::{Path, PathBuf};

fn safety_path(out: &OutDir, name: &str) -> Result<PathBuf, String> {
    out.checkpoint_path("safety", name, "v")
        .map_err(|e| e.to_string())
}

/// Compile `source` and save the unoptimized netlist as Verilog.
pub fn write_safety(
    out: &OutDir,
    input: &Path,
    name: &str,
    source: &str,
) -> Result<PathBuf, String> {
    let netlist = compile_source(source, input).map_err(|e| e.to_string())?;
    let verilog = stage_emit(&netlist).map_err(|e| e.to_string())?;
    let path = safety_path(out, name)?;
    write_file(&path, verilog)?;
    Ok(path)
}

/// Load a Safety checkpoint, returning its source and path.
pub fn read_safety(out: &OutDir, name: &str) -> Result<(String, PathBuf), String> {
    let path = safety_path(out, name)?;
    let source = read_verilog_source(&path)
        .map_err(|_| path_error(&path, "checkpoint not found; run with --checkpoint first"))?;
    Ok((source, path))
}

/// Save the Safety checkpoint and, unless skipped, the Yosys one.
pub fn write_all(
    out: &OutDir,
    input: &Path,
    name: &str,
    source: &str,
    skip_yosys: bool,
) -> Result<(), String> {
    write_safety(out, input, name, source)?;
    if !skip_yosys {
        let path = out
            .checkpoint_path("yosys", name, "il")
            .map_err(|e| e.to_string())?;
        yosys::write_checkpoint(input, &path).map_err(|e| format!("yosys error: {e}"))?;
    }
    Ok(())
}
