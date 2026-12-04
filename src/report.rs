//! Raw timing reports for the `compare` binary.

use crate::{stats::Summary, STAGE_NAMES};
use std::{fmt::Write as _, fs, path::Path};

#[derive(Debug, Clone)]
pub struct YosysRow {
    pub pipeline: Summary,
    pub stages: Vec<(String, Summary)>,
    /// Incremental peak memory, in bytes, for the matching Yosys command.
    pub memory: Vec<u64>,
    pub total_memory: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct RenameRow {
    pub ours: Summary,
    /// Extra heap needed by Safety's standalone rename pass.
    pub ours_memory: u64,
    pub yosys: Option<Summary>,
    /// Extra peak resident memory needed by Yosys's rename pair.
    pub yosys_memory: Option<u64>,
    pub yosys_rounds: usize,
}

#[derive(Debug)]
pub struct Row {
    pub name: String,
    pub stages: Vec<Summary>,
    pub stage_memory: Vec<u64>,
    pub total_memory: u64,
    pub ours: Summary,
    pub rename: Option<RenameRow>,
    pub yosys: Option<YosysRow>,
}

pub struct Report {
    rows: Vec<Row>,
}

const AUX_HEADER: &str = "circuit,tool,kind,stage,value\n";

fn gib(bytes: u64) -> String {
    format!("{:.2}", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
}

fn aux_summary(out: &mut String, circuit: &str, tool: &str, stage: &str, summary: Summary) {
    let _ = writeln!(out, "{circuit},{tool},time median microseconds,{stage},{:.1}", summary.median);
    let _ = writeln!(out, "{circuit},{tool},time minimum microseconds,{stage},{:.1}", summary.min);
    let _ = writeln!(out, "{circuit},{tool},time standard deviation microseconds,{stage},{:.1}", summary.stddev);
    let _ = writeln!(out, "{circuit},{tool},time iterations,{stage},{}", summary.n);
}

impl Report {
    pub fn new() -> Self { Self { rows: Vec::new() } }
    pub fn push(&mut self, row: Row) { self.rows.push(row); }
    pub fn is_empty(&self) -> bool { self.rows.is_empty() }

    pub fn table_header(&self) -> String {
        "=== Pipeline timings (median microseconds) ===\n\ncircuit             Yosys            Safety\n".into()
    }

    pub fn table_row(&self, row: &Row) -> String {
        let yosys = row.yosys.as_ref().map(|y| format!("{:.1}", y.pipeline.median)).unwrap_or_default();
        format!("{:<19} {:<16} {:.1}\n", row.name, yosys, row.ours.median)
    }

    pub fn write_csvs(&self, dir: &Path) -> Result<(), String> {
        let mut report = String::from(
            "Safety,,,Yosys,,\nstage,Time (Microseconds),Memory (GB),stage,Time (Microseconds),Memory (GB)\n",
        );
        let mut aux = String::from(AUX_HEADER);

        for row in &self.rows {
            let yosys = row.yosys.as_ref();
            let yosys_stages = yosys.map(|y| y.stages.as_slice()).unwrap_or(&[]);
            let yosys_memory = yosys.map(|y| y.memory.as_slice()).unwrap_or(&[]);
            for i in 0..7 {
                let safety_index = match i { 0..=4 => Some(i), 6 => Some(5), _ => None };
                let safety_stage = if i == 5 { "rename" } else { safety_index.map(|n| STAGE_NAMES[n]).unwrap_or("") };
                let safety_time = if i == 5 {
                    row.rename.map(|r| format!("{:.0}", r.ours.median)).unwrap_or_default()
                } else {
                    safety_index.and_then(|n| row.stages.get(n)).map(|s| format!("{:.0}", s.median)).unwrap_or_default()
                };
                let safety_memory = if i == 5 {
                    row.rename.map(|r| gib(r.ours_memory)).unwrap_or_default()
                } else {
                    safety_index.and_then(|n| row.stage_memory.get(n)).map(|&m| gib(m)).unwrap_or_default()
                };
                // This placement is part of the established report contract:
                // the separate rename operation shares the fold row, while
                // Yosys's total pipeline time shares Safety's rename row.
                let y_index = match i { 0 => Some(0), 1 => Some(1), 2 => Some(2), 4 => Some(3), _ => None };
                let (yosys_stage, yosys_time, yosys_memory) = if i == 3 {
                    (
                        "rename".to_string(),
                        row.rename.and_then(|r| r.yosys).map(|s| format!("{:.0}", s.median)).unwrap_or_default(),
                        row.rename.and_then(|r| r.yosys_memory).map(gib).unwrap_or_default(),
                    )
                } else if i == 5 {
                    ("pipeline".to_string(), yosys.map(|y| format!("{:.0}", y.pipeline.median)).unwrap_or_default(), String::new())
                } else if let Some(index) = y_index {
                    yosys_stages.get(index)
                        .map(|(name, s)| (name.replace('_', " "), format!("{:.0}", s.median), yosys_memory.get(index).map(|&m| gib(m)).unwrap_or_default()))
                        .unwrap_or((String::new(), String::new(), String::new()))
                } else {
                    (String::new(), String::new(), String::new())
                };
                let _ = writeln!(report, "{safety_stage},{safety_time},{safety_memory},{yosys_stage},{yosys_time},{yosys_memory}");
            }
            let _ = writeln!(report, "Total Memory,,{},,,{}", gib(row.total_memory), yosys.map(|y| gib(y.total_memory)).unwrap_or_default());
            if let Some(rename) = row.rename {
                let _ = writeln!(report, "Rename Time,{:.0},,,{},", rename.ours.median, rename.yosys.map(|s| format!("{:.0}", s.median)).unwrap_or_default());
            }
            let _ = writeln!(report, "Opt Time,{:.0},,,{},", row.ours.median, yosys.map(|y| format!("{:.0}", y.pipeline.median)).unwrap_or_default());

            for ((stage, time), memory) in STAGE_NAMES.iter().zip(&row.stages).zip(&row.stage_memory) {
                aux_summary(&mut aux, &row.name, "Safety", stage, *time);
                let _ = writeln!(aux, "{},Safety,memory peak bytes,{stage},{memory}", row.name);
            }
            aux_summary(&mut aux, &row.name, "Safety", "pipeline", row.ours);
            let _ = writeln!(aux, "{},Safety,memory total peak bytes,pipeline,{}", row.name, row.total_memory);
            if let Some(y) = yosys {
                for ((name, time), memory) in y.stages.iter().zip(&y.memory) {
                    aux_summary(&mut aux, &row.name, "Yosys", name, *time);
                    let _ = writeln!(aux, "{},Yosys,memory peak bytes,{name},{memory}", row.name);
                }
                aux_summary(&mut aux, &row.name, "Yosys", "pipeline", y.pipeline);
                let _ = writeln!(aux, "{},Yosys,memory total peak bytes,pipeline,{}", row.name, y.total_memory);
            }
            if let Some(rename) = row.rename {
                aux_summary(&mut aux, &row.name, "Safety", "rename", rename.ours);
                let _ = writeln!(aux, "{},Safety,memory peak bytes,rename,{}", row.name, rename.ours_memory);
                if let Some(yosys_rename) = rename.yosys {
                    aux_summary(&mut aux, &row.name, "Yosys", "rename", yosys_rename);
                    if let Some(memory) = rename.yosys_memory {
                        let _ = writeln!(aux, "{},Yosys,memory peak bytes,rename,{memory}", row.name);
                    }
                    let _ = writeln!(aux, "{},Yosys,rename pairs per sample,rename,{}", row.name, rename.yosys_rounds);
                }
            }
        }
        for (name, contents) in [("report.csv", report), ("aux_stats.csv", aux)] {
            let path = dir.join(name);
            fs::write(&path, contents).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        Ok(())
    }
}
