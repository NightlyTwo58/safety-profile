//! Raw timing reports for the `compare` binary.

use crate::{stats::Summary, STAGE_NAMES};
use std::{fmt::Write as _, fs, path::Path};

/// Yosys measurements for one circuit.
#[derive(Debug, Clone)]
pub struct YosysRow {
    pub pipeline: Summary,
    /// Per-command CPU timings reported by Yosys's detailed timing output.
    pub stages: Vec<(String, Summary)>,
}

/// `RenameNets` timings; present only when `--rename` was given.
#[derive(Debug, Clone, Copy)]
pub struct RenameRow {
    pub ours: Summary,
    pub yosys: Option<Summary>,
    pub yosys_rounds: usize,
}

/// All measurements for one circuit.
#[derive(Debug)]
pub struct Row {
    pub name: String,
    pub stages: Vec<Summary>,
    pub ours: Summary,
    pub rename: Option<RenameRow>,
    pub yosys: Option<YosysRow>,
}

/// Collected rows.
pub struct Report {
    rows: Vec<Row>,
}

const COMPARE_HEADER: &str = "circuit,Yosys,Safety\n";
const AUX_HEADER: &str = "circuit,tool,measurement,statistic,value\n";

fn csv_cell(summary: Option<Summary>) -> String {
    summary.map_or_else(String::new, |summary| format!("{:.1}", summary.median))
}

fn aux_rows(out: &mut String, circuit: &str, tool: &str, measurement: &str, summary: Summary) {
    let _ = writeln!(out, "{circuit},{tool},{measurement},minimum microseconds,{:.1}", summary.min);
    let _ = writeln!(
        out,
        "{circuit},{tool},{measurement},standard deviation microseconds,{:.1}",
        summary.stddev
    );
    let _ = writeln!(out, "{circuit},{tool},{measurement},iterations,{}", summary.n);
}

fn display_name(name: &str) -> String {
    name.replace('_', " ")
}

impl Report {
    pub fn new() -> Self {
        Self { rows: Vec::new() }
    }

    pub fn push(&mut self, row: Row) {
        self.rows.push(row);
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    /// Header for `compare.csv` and `--csv`: one median row per circuit.
    pub fn summary_csv_header(&self) -> &'static str {
        COMPARE_HEADER
    }

    pub fn summary_csv_row(&self, row: &Row) -> String {
        format!(
            "{},{},{}\n",
            row.name,
            csv_cell(row.yosys.as_ref().map(|yosys| yosys.pipeline)),
            row.ours.median
        )
    }

    pub fn table_header(&self) -> String {
        "=== Raw pipeline timings (median microseconds) ===\n\ncircuit             Yosys            Safety\n".into()
    }

    pub fn table_row(&self, row: &Row) -> String {
        format!(
            "{:<19} {:<16} {:.1}\n",
            row.name,
            csv_cell(row.yosys.as_ref().map(|yosys| yosys.pipeline)),
            row.ours.median,
        )
    }

    /// Write one wide median table per result type and a long auxiliary table
    /// for repeat-run data that does not belong in the primary comparison.
    pub fn write_csvs(&self, dir: &Path) -> Result<(), String> {
        let mut compare = String::from(COMPARE_HEADER);
        let mut rename = String::from(COMPARE_HEADER);
        let mut safety = String::from("circuit");
        for stage in STAGE_NAMES {
            let _ = write!(safety, ",{stage}");
        }
        safety.push_str("\n");

        let yosys_names = self
            .rows
            .iter()
            .find_map(|row| row.yosys.as_ref())
            .map(|yosys| yosys.stages.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut yosys = String::from("circuit");
        for stage in &yosys_names {
            let _ = write!(yosys, ",{}", display_name(stage));
        }
        yosys.push_str("\n");

        let mut aux = String::from(AUX_HEADER);
        for row in &self.rows {
            compare.push_str(&self.summary_csv_row(row));
            let _ = write!(safety, "{}", row.name);
            for (name, summary) in STAGE_NAMES.iter().zip(&row.stages) {
                let _ = write!(safety, ",{:.1}", summary.median);
                aux_rows(&mut aux, &row.name, "Safety", name, *summary);
            }
            safety.push('\n');
            aux_rows(&mut aux, &row.name, "Safety", "pipeline", row.ours);

            if let Some(yosys_row) = &row.yosys {
                let _ = write!(yosys, "{}", row.name);
                for (name, summary) in &yosys_row.stages {
                    let _ = write!(yosys, ",{:.1}", summary.median);
                    aux_rows(
                        &mut aux,
                        &row.name,
                        "Yosys",
                        &display_name(name),
                        *summary,
                    );
                }
                yosys.push('\n');
                aux_rows(&mut aux, &row.name, "Yosys", "pipeline", yosys_row.pipeline);
            }

            if let Some(rename_row) = row.rename {
                let _ = writeln!(
                    rename,
                    "{},{},{}",
                    row.name,
                    csv_cell(rename_row.yosys),
                    rename_row.ours.median
                );
                aux_rows(&mut aux, &row.name, "Safety", "rename", rename_row.ours);
                if let Some(yosys_rename) = rename_row.yosys {
                    aux_rows(&mut aux, &row.name, "Yosys", "rename", yosys_rename);
                    let _ = writeln!(
                        aux,
                        "{},Yosys,rename,pairs per sample,{}",
                        row.name, rename_row.yosys_rounds
                    );
                }
            }
        }

        let mut files = vec![
            ("compare.csv", compare),
            ("Safety.csv", safety),
            ("aux_data.csv", aux),
        ];
        if !yosys_names.is_empty() {
            files.push(("Yosys.csv", yosys));
        }
        if self.rows.iter().any(|row| row.rename.is_some()) {
            files.push(("compare rename.csv", rename));
        }
        for (file, body) in files {
            let path = dir.join(file);
            fs::write(&path, body).map_err(|error| format!("{}: {error}", path.display()))?;
        }
        Ok(())
    }
}
