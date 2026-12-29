//! Arguments and exit handling shared by the binaries.

use crate::io::{collect_inputs, exclude_inputs};
use std::{path::PathBuf, process::ExitCode};

/// Input selection and output location.
#[derive(clap::Args)]
pub struct InputArgs {
    /// Verilog files and/or directories.
    #[arg(value_name = "PATH", default_value = "inputs")]
    pub paths: Vec<PathBuf>,

    /// Only circuits whose file stem contains this substring.
    #[arg(short, long)]
    pub filter: Option<String>,

    /// Skip circuits whose file stem contains this substring (repeatable).
    #[arg(long = "exclude", value_name = "TEXT")]
    pub excludes: Vec<String>,

    /// Root directory for generated artifacts.
    #[arg(short, long, default_value = "output")]
    pub out_dir: PathBuf,
}

impl InputArgs {
    /// Collect the selected inputs, reporting how many were excluded.
    pub fn select_inputs(&self) -> Result<Vec<PathBuf>, String> {
        let mut inputs = collect_inputs(&self.paths, self.filter.as_deref())?;
        let excluded = exclude_inputs(&mut inputs, &self.excludes);
        if excluded > 0 {
            eprintln!("Excluded {excluded} input(s) by --exclude.");
        }
        if inputs.is_empty() {
            return Err("no matching .v files remain after exclusions".into());
        }
        Ok(inputs)
    }
}

/// Convert a failure count or fatal error into an exit code. `unit` names what failed.
pub fn exit_code(result: Result<usize, String>, unit: &str) -> ExitCode {
    match result {
        Ok(0) => return ExitCode::SUCCESS,
        Ok(failures) => eprintln!("{failures} {unit}(s) failed."),
        Err(e) => eprintln!("error: {e}"),
    }
    ExitCode::FAILURE
}
