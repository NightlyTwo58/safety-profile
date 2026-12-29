//! The two CSV reports produced by `compare`.

use crate::{STAGE_NAMES, io::write_file, stats::Summary};
use std::{
    fmt::{Display, Write as _},
    path::Path,
};

#[derive(Debug, Clone)]
pub struct YosysRow {
    pub pipeline: Summary,
    pub stages: Vec<(String, Summary)>,
    /// Peak memory, in bytes, added by the matching Yosys command.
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
const REPORT_HEADER: &str = "Safety,,,Yosys,,\nstage,Time (Microseconds),Memory (GB),stage,Time (Microseconds),Memory (GB)\n";

#[derive(Clone, Copy)]
enum SafetyCell {
    Stage(usize),
    Rename,
}

#[derive(Clone, Copy)]
enum YosysCell {
    Stage(usize),
    Rename,
    Empty,
}

/// Established side-by-side row placement of `report.csv`.
const LAYOUT: [(SafetyCell, YosysCell); 7] = [
    (SafetyCell::Stage(0), YosysCell::Stage(0)),
    (SafetyCell::Stage(1), YosysCell::Stage(1)),
    (SafetyCell::Stage(2), YosysCell::Stage(2)),
    (SafetyCell::Stage(3), YosysCell::Empty),
    (SafetyCell::Stage(4), YosysCell::Empty),
    (SafetyCell::Rename, YosysCell::Rename),
    (SafetyCell::Stage(5), YosysCell::Stage(3)),
];

fn gib(bytes: u64) -> String {
    format!("{:.2}", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
}

fn micros(summary: Summary) -> String {
    format!("{:.0}", summary.median)
}

/// Label, time, and memory columns for Safety.
fn safety_columns(row: &Row, cell: SafetyCell) -> [String; 3] {
    let (label, time, memory) = match cell {
        SafetyCell::Stage(i) => (
            STAGE_NAMES[i],
            row.stages.get(i).copied(),
            row.stage_memory.get(i).copied(),
        ),
        SafetyCell::Rename => (
            "rename",
            row.rename.map(|r| r.ours),
            row.rename.map(|r| r.ours_memory),
        ),
    };
    // A rename that was not measured reads as zero.
    if matches!(cell, SafetyCell::Rename) && row.rename.is_none() {
        return [label, "0", "0"].map(String::from);
    }
    [
        label.to_string(),
        time.map(micros).unwrap_or_default(),
        memory.map(gib).unwrap_or_default(),
    ]
}

/// Label, time, and memory columns for Yosys.
fn yosys_columns(row: &Row, cell: YosysCell) -> [String; 3] {
    let yosys = row.yosys.as_ref();
    let (label, time, memory) = match cell {
        YosysCell::Stage(i) => match yosys.and_then(|y| Some((y, y.stages.get(i)?))) {
            Some((y, (name, time))) => (
                name.replace('_', " "),
                Some(*time),
                y.memory.get(i).copied(),
            ),
            None => (String::new(), None, None),
        },
        YosysCell::Rename => (
            "rename".to_string(),
            row.rename.and_then(|r| r.yosys),
            row.rename.and_then(|r| r.yosys_memory),
        ),
        YosysCell::Empty => (String::new(), None, None),
    };
    if matches!(cell, YosysCell::Rename) && yosys.is_some() && row.rename.is_none() {
        return [label.as_str(), "0", "0"].map(String::from);
    }
    [
        label,
        time.map(micros).unwrap_or_default(),
        memory.map(gib).unwrap_or_default(),
    ]
}

/// Append one circuit to `report.csv`.
fn write_report_rows(out: &mut String, row: &Row) {
    for (safety, yosys) in LAYOUT {
        let safety = safety_columns(row, safety).join(",");
        let yosys = yosys_columns(row, yosys).join(",");
        let _ = writeln!(out, "{safety},{yosys}");
    }
    let yosys = row.yosys.as_ref();
    let yosys_memory = yosys.map(|y| gib(y.total_memory)).unwrap_or_default();
    let _ = writeln!(
        out,
        "Total Memory,,{},,,{yosys_memory}",
        gib(row.total_memory)
    );
    if let Some(rename) = row.rename {
        let yosys_time = rename.yosys.map(micros).unwrap_or_default();
        let _ = writeln!(out, "Rename Time,{},,,{yosys_time},", micros(rename.ours));
    }
    let yosys_time = yosys.map(|y| micros(y.pipeline)).unwrap_or_default();
    let _ = writeln!(out, "Total Time,{},,,{yosys_time},", micros(row.ours));
}

/// Writer for `aux_stats.csv` lines sharing a circuit and tool.
struct AuxWriter<'a> {
    out: &'a mut String,
    circuit: &'a str,
    tool: &'a str,
}

impl AuxWriter<'_> {
    fn line(&mut self, kind: &str, stage: &str, value: impl Display) {
        let _ = writeln!(
            self.out,
            "{},{},{kind},{stage},{value}",
            self.circuit, self.tool
        );
    }

    fn timing(&mut self, stage: &str, s: Summary) {
        self.line(
            "time median microseconds",
            stage,
            format_args!("{:.1}", s.median),
        );
        self.line(
            "time minimum microseconds",
            stage,
            format_args!("{:.1}", s.min),
        );
        self.line(
            "time standard deviation microseconds",
            stage,
            format_args!("{:.1}", s.stddev),
        );
        self.line("time iterations", stage, s.n);
    }

    fn peak(&mut self, stage: &str, bytes: u64) {
        self.line("memory peak bytes", stage, bytes);
    }

    fn total(&mut self, time: Summary, bytes: u64) {
        self.timing("pipeline", time);
        self.line("memory total peak bytes", "pipeline", bytes);
    }
}

/// Append one circuit to `aux_stats.csv`.
fn write_aux_rows(out: &mut String, row: &Row) {
    let circuit = row.name.as_str();
    let mut safety = AuxWriter {
        out: &mut *out,
        circuit,
        tool: "Safety",
    };
    for ((stage, time), memory) in STAGE_NAMES.iter().zip(&row.stages).zip(&row.stage_memory) {
        safety.timing(stage, *time);
        safety.peak(stage, *memory);
    }
    safety.total(row.ours, row.total_memory);

    if let Some(y) = &row.yosys {
        let mut yosys = AuxWriter {
            out: &mut *out,
            circuit,
            tool: "Yosys",
        };
        for ((stage, time), memory) in y.stages.iter().zip(&y.memory) {
            yosys.timing(stage, *time);
            yosys.peak(stage, *memory);
        }
        yosys.total(y.pipeline, y.total_memory);
    }

    let Some(rename) = row.rename else { return };
    let mut safety = AuxWriter {
        out: &mut *out,
        circuit,
        tool: "Safety",
    };
    safety.timing("rename", rename.ours);
    safety.peak("rename", rename.ours_memory);
    if let Some(time) = rename.yosys {
        let mut yosys = AuxWriter {
            out,
            circuit,
            tool: "Yosys",
        };
        yosys.timing("rename", time);
        if let Some(bytes) = rename.yosys_memory {
            yosys.peak("rename", bytes);
        }
        yosys.line("rename pairs per sample", "rename", rename.yosys_rounds);
    }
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

    pub fn table_header(&self) -> String {
        "=== Pipeline timings (median microseconds) ===\n\ncircuit             Yosys            Safety\n".into()
    }

    pub fn table_row(&self, row: &Row) -> String {
        let yosys = row
            .yosys
            .as_ref()
            .map(|y| format!("{:.1}", y.pipeline.median))
            .unwrap_or_default();
        format!("{:<19} {:<16} {:.1}\n", row.name, yosys, row.ours.median)
    }

    /// Write `report.csv` (side by side) and `aux_stats.csv` (long form) to `dir`.
    pub fn write_csvs(&self, dir: &Path) -> Result<(), String> {
        let mut report = String::from(REPORT_HEADER);
        let mut aux = String::from(AUX_HEADER);
        for row in &self.rows {
            write_report_rows(&mut report, row);
            write_aux_rows(&mut aux, row);
        }
        write_file(&dir.join("report.csv"), report)?;
        write_file(&dir.join("aux_stats.csv"), aux)
    }
}
