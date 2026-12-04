use crate::{io::{read_source, OutDir}, stage_compile, stage_emit, stage_parse, yosys};
use std::{fs, path::{Path, PathBuf}};

pub fn write_safety(out: &OutDir, input: &Path, name: &str, source: &str) -> Result<PathBuf, String> {
    let ast = stage_parse(source, input).map_err(|e| e.to_string())?;
    let netlist = stage_compile(&ast).map_err(|e| e.to_string())?;
    let verilog = stage_emit(&netlist).map_err(|e| e.to_string())?;
    let path = out.checkpoint("safety", name, "v").map_err(|e| e.to_string())?;
    fs::write(&path, verilog).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok(path)
}

pub fn safety_input(out: &OutDir, name: &str) -> Result<(String, PathBuf), String> {
    let path = out.checkpoint("safety", name, "v").map_err(|e| e.to_string())?;
    let source = read_source(&path).map_err(|_| format!("{}: checkpoint not found; run with --checkpoint first", path.display()))?;
    Ok((source, path))
}

pub fn write(out: &OutDir, input: &Path, name: &str, source: &str, skip_yosys: bool) -> Result<(), String> {
    write_safety(out, input, name, source)?;
    if !skip_yosys {
        let path = out.checkpoint("yosys", name, "il").map_err(|e| e.to_string())?;
        yosys::write_checkpoint(input, &path).map_err(|e| format!("yosys error: {e}"))?;
    }
    Ok(())
}
