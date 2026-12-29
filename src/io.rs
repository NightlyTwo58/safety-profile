//! Input discovery and output layout shared by every binary.
//!
//! Output layout (root defaults to `output/`; directories are created on demand):
//!
//! ```text
//! output/
//!   stats/          compare CSV files
//!   flamegraphs/    <circuit>.pipeline.svg
//!   verilog/ours/   emitted netlists from this pipeline
//!   verilog/yosys/  emitted netlists from Yosys
//! ```

use std::{
    borrow::Cow,
    fmt::Display,
    fs, io,
    path::{Path, PathBuf},
};

/// Format an I/O or tool error with the path it concerns.
pub fn path_error(path: &Path, error: impl Display) -> String {
    format!("{}: {error}", path.display())
}

/// Write `contents` to `path`.
pub fn write_file(path: &Path, contents: impl AsRef<[u8]>) -> Result<(), String> {
    fs::write(path, contents).map_err(|e| path_error(path, e))
}

/// File stem of `path`.
pub fn file_stem(path: &Path) -> String {
    path.file_stem()
        .unwrap_or_default()
        .to_string_lossy()
        .into_owned()
}

/// Read a Verilog file, renaming Xilinx-style `INV` pins (`I`, `O`) to `A`, `ZN`.
///
/// TODO: find a permanent fix for the `INV` ports in `openrisc_luts`.
pub fn read_verilog_source(path: &Path) -> Result<String, String> {
    let src = fs::read_to_string(path).map_err(|e| path_error(path, e))?;
    Ok(fix_inv_ports(&src).into_owned())
}

fn fix_inv_ports(src: &str) -> Cow<'_, str> {
    if !src.contains(".I(") {
        return Cow::Borrowed(src);
    }
    let mut out = String::with_capacity(src.len());
    let mut in_inv = false;
    for line in src.split_inclusive('\n') {
        let t = line.trim_start();
        if t.starts_with("INV ") {
            in_inv = true;
        }
        if in_inv {
            out.push_str(&line.replace(".I(", ".A(").replace(".O(", ".ZN("));
            if t.contains(");") {
                in_inv = false;
            }
        } else {
            out.push_str(line);
        }
    }
    Cow::Owned(out)
}

/// True for valid pipeline inputs: `*.v`, excluding generated files and `techmap.v`.
fn is_input(path: &Path) -> bool {
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
    path.extension().is_some_and(|e| e == "v")
        && !name.ends_with(".out.v")
        && !name.ends_with(".normalized.v")
        && name != "techmap.v"
}

/// Resolve CLI paths into a sorted, de-duplicated list of Verilog files.
///
/// Files are taken as given. Directories are expanded non-recursively to their
/// inputs. `filter` keeps only files whose stem contains the substring.
pub fn collect_inputs(paths: &[PathBuf], filter: Option<&str>) -> Result<Vec<PathBuf>, String> {
    let mut out = Vec::new();
    for path in paths {
        if path.is_dir() {
            let entries = fs::read_dir(path).map_err(|e| path_error(path, e))?;
            out.extend(
                entries
                    .filter_map(|e| e.ok().map(|e| e.path()))
                    .filter(|p| is_input(p)),
            );
        } else if path.is_file() {
            out.push(path.clone());
        } else {
            return Err(path_error(path, "no such file or directory"));
        }
    }
    if let Some(filter) = filter {
        out.retain(|p| file_stem(p).contains(filter));
    }
    out.sort();
    out.dedup();
    if out.is_empty() {
        return Err("no matching .v files found".into());
    }
    Ok(out)
}

/// Remove inputs whose stem contains any of `excludes`; returns how many were removed.
pub fn exclude_inputs(inputs: &mut Vec<PathBuf>, excludes: &[String]) -> usize {
    let before = inputs.len();
    inputs.retain(|p| {
        let stem = file_stem(p);
        !excludes.iter().any(|x| stem.contains(x.as_str()))
    });
    before - inputs.len()
}

/// Root of all generated artifacts.
pub struct OutDir(PathBuf);

impl OutDir {
    pub fn new(root: impl Into<PathBuf>) -> Self {
        Self(root.into())
    }

    fn subdir(&self, parts: &[&str]) -> io::Result<PathBuf> {
        let path = parts.iter().fold(self.0.clone(), |acc, s| acc.join(s));
        fs::create_dir_all(&path)?;
        Ok(path)
    }

    pub fn stats_dir(&self) -> io::Result<PathBuf> {
        self.subdir(&["stats"])
    }

    pub fn flamegraph_dir(&self) -> io::Result<PathBuf> {
        self.subdir(&["flamegraphs"])
    }

    /// Path of the pipeline flamegraph for the circuit named `stem`.
    pub fn flamegraph_path(&self, stem: &str) -> io::Result<PathBuf> {
        Ok(self.flamegraph_dir()?.join(format!("{stem}.pipeline.svg")))
    }

    /// Verilog directory for `tool`, either `"ours"` or `"yosys"`.
    pub fn verilog_dir(&self, tool: &str) -> io::Result<PathBuf> {
        self.subdir(&["verilog", tool])
    }

    pub fn checkpoint_path(&self, tool: &str, name: &str, extension: &str) -> io::Result<PathBuf> {
        Ok(self
            .subdir(&["checkpoints", tool])?
            .join(format!("{name}.{extension}")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn skips_generated_files() {
        assert!(is_input(Path::new("c17.v")));
        assert!(!is_input(Path::new("c17.out.v")));
        assert!(!is_input(Path::new("c17.normalized.v")));
        assert!(!is_input(Path::new("techmap.v")));
        assert!(!is_input(Path::new("c17.txt")));
    }

    #[test]
    fn exclude_counts_removed() {
        let mut v = vec![PathBuf::from("a/c17.v"), PathBuf::from("a/gnd.v")];
        assert_eq!(exclude_inputs(&mut v, &["gnd".to_string()]), 1);
        assert_eq!(v, [PathBuf::from("a/c17.v")]);
    }
}
