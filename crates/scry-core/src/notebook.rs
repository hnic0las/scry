//! Jupyter notebooks (`.ipynb`): git merges their JSON line by line, so a
//! conflict leaves markers through outputs, execution counts and metadata,
//! and Jupyter no longer opens the file. Most of it is noise: both sides ran
//! the same cells. This merges the three versions cell by cell instead,
//! settles what code can settle, and leaves only the cells whose source both
//! sides changed, with git's markers between the lines of their `source`
//! array, in a form where any resolution is still a valid notebook.

use std::collections::HashSet;
use std::io;

use serde::{Deserialize, Serialize};
use serde_json::ser::PrettyFormatter;
use serde_json::{Map, Value};

use crate::conflict::{self, Segment};

/// Whether `path` names a notebook.
pub fn is_notebook(path: &str) -> bool {
    path.ends_with(".ipynb")
}

/// Whose outputs to keep for a cell both sides ran, with the same source.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outputs {
    #[default]
    Ours,
    Theirs,
    /// Neither: the cell is to run again.
    Clear,
}

/// A cell whose source both sides changed, left to the merge editor.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CellConflict {
    /// The cell's position in the merged notebook, from 1.
    pub cell: usize,
    /// "code", "markdown" or "raw".
    pub kind: String,
    /// Its first line that is not blank, as ours has it.
    pub preview: String,
}

/// What merging settled without asking.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Settled {
    /// Cells both sides ran, with the same source and other outputs or
    /// another execution count: one side's are kept, or none.
    pub outputs: usize,
    /// Cells whose outputs were cleared: their source is merged from both
    /// sides, so neither side's outputs are its own. A cell left in
    /// conflict is not counted: cleared too, it gets one side's outputs
    /// back when resolved as that side has it.
    pub cleared: usize,
    /// Cells whose source both sides changed on different lines.
    pub sources: usize,
    /// Metadata values both sides changed differently, kept as ours.
    pub metadata: usize,
    /// Places where both sides added cells: all kept, ours first.
    pub kept_both: usize,
    /// Cells one side deleted and the other changed: kept.
    pub kept_changed: usize,
}

/// A notebook's three versions merged.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotebookMerge {
    /// The file to write: a valid notebook when `conflicts` is empty,
    /// otherwise with markers in the cells listed there.
    pub text: String,
    pub conflicts: Vec<CellConflict>,
    pub settled: Settled,
    /// Cells in the merged notebook.
    pub cells: usize,
    /// What each side's run left in the code cells listed in `conflicts`,
    /// whose outputs are cleared: given back by `View::file` to a cell
    /// resolved as one side has it.
    pub ran: Vec<Ran>,
}

/// A code cell left in conflict, as each side ran it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ran {
    /// The cell's position in the merged notebook, from 0.
    pub cell: usize,
    pub id: Option<String>,
    pub ours: RanSide,
    pub theirs: RanSide,
}

/// One side's source of a cell, with what running it left.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RanSide {
    pub source: String,
    pub outputs: Value,
    pub execution_count: Value,
}

/// Merges three texts line by line as `git merge-file --zdiff3` does, and
/// gives the result with its markers.
pub type MergeLines<'a> = dyn FnMut(&str, &str, &str) -> Result<String, String> + 'a;

/// Merges a notebook's `base`, `ours` and `theirs`. `merge_lines` merges a
/// cell's source, with markers of `marker_size`.
pub fn merge(
    base: &str,
    ours: &str,
    theirs: &str,
    outputs: Outputs,
    marker_size: usize,
    merge_lines: &mut MergeLines,
) -> Result<NotebookMerge, String> {
    // Both sides added the file: every cell is one they added.
    let base = if base.trim().is_empty() {
        r#"{"cells": [], "nbformat": 4}"#
    } else {
        base
    };
    let base_root = parse(base, "the base")?;
    let ours_root = parse(ours, "ours")?;
    let theirs_root = parse(theirs, "theirs")?;
    let unit = indent_of(ours);
    let mut merger = Merger {
        outputs,
        marker_size,
        merge_lines,
        prefix: unit.repeat(4),
        mark: mark(&[base, ours, theirs]),
        blocks: Vec::new(),
        settled: Settled::default(),
    };
    let cells = merger.cells(
        &cells_of(&base_root),
        &cells_of(&ours_root),
        &cells_of(&theirs_root),
    )?;

    let mut root = ours_root.clone();
    let keys: Vec<String> = keys(&[&ours_root, &theirs_root, &base_root])
        .into_iter()
        .filter(|key| !matches!(key.as_str(), "cells" | "nbformat" | "nbformat_minor"))
        .collect();
    for key in keys {
        let merged = three(
            base_root.get(&key),
            ours_root.get(&key),
            theirs_root.get(&key),
            &mut merger.settled.metadata,
        );
        set(&mut root, &key, merged);
    }
    let minor = [&ours_root, &theirs_root]
        .iter()
        .filter_map(|root| root.get("nbformat_minor").and_then(Value::as_u64))
        .max()
        .unwrap_or(0);
    root.insert(String::from("nbformat_minor"), Value::from(minor));
    let mut cells = cells;
    if minor >= 5 {
        give_ids(&mut cells);
    }
    let conflicts = cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| {
            let block = merger.block_of(cell)?;
            Some(CellConflict {
                cell: index + 1,
                kind: kind_of(cell).to_string(),
                preview: block.preview.clone(),
            })
        })
        .collect();
    let ran = cells
        .iter()
        .enumerate()
        .filter_map(|(index, cell)| {
            let [ours, theirs] = merger.block_of(cell)?.ran.clone()?;
            Some(Ran {
                cell: index,
                id: cell.get("id").and_then(Value::as_str).map(String::from),
                ours,
                theirs,
            })
        })
        .collect();
    let count = cells.len();
    root.insert(String::from("cells"), Value::Array(cells));

    let mut text = String::new();
    for line in write(&Value::Object(root), &unit).split_inclusive('\n') {
        match merger.block_in(line) {
            Some(block) => {
                text.push_str(&block.text);
                text.push_str(&format!("{}\"\"\n", merger.prefix));
            }
            None => text.push_str(line),
        }
    }
    if !ours.ends_with('\n') {
        text.pop();
    }
    Ok(NotebookMerge {
        text,
        conflicts,
        settled: merger.settled,
        cells: count,
        ran,
    })
}

/// Whether every conflict of a notebook's text can be resolved in the merge
/// editor without breaking the file: each line of each side is a JSON
/// string ending with a line break, and a comma, as `merge` writes a
/// conflicted cell's source.
pub fn editable(segments: &[Segment]) -> bool {
    let line = |line: &str| {
        line.trim()
            .strip_suffix(',')
            .and_then(|text| serde_json::from_str::<String>(text).ok())
            .is_some_and(|text| text.ends_with('\n'))
    };
    conflict::conflicts(segments).all(|conflict| {
        [
            Some(&conflict.ours),
            conflict.base.as_ref(),
            Some(&conflict.theirs),
        ]
        .into_iter()
        .flatten()
        .all(|side| side.text.lines().all(line))
    })
}

/// A notebook saved with every conflict resolved, with its cells' sources
/// as Jupyter writes them: `merge` leaves an empty string at the end of a
/// conflicted cell's source, and a line break before it. `None` when there
/// is nothing to change, or when the text is not a notebook.
pub fn finish(text: &str) -> Option<String> {
    let mut root: Value = serde_json::from_str(text).ok()?;
    let mut changed = false;
    for cell in root.get_mut("cells")?.as_array_mut()? {
        let Some(lines) = cell.get_mut("source").and_then(Value::as_array_mut) else {
            continue;
        };
        if lines.last().and_then(Value::as_str) != Some("") {
            continue;
        }
        lines.pop();
        changed = true;
        let Some(last) = lines.last().and_then(Value::as_str) else {
            continue;
        };
        match last.strip_suffix('\n') {
            Some("") => {
                lines.pop();
            }
            Some(line) => {
                let line = Value::from(line);
                lines.pop();
                lines.push(line);
            }
            None => {}
        }
    }
    if !changed {
        return None;
    }
    let mut written = write(&root, &indent_of(text));
    if !text.ends_with('\n') {
        written.pop();
    }
    Some(written)
}

/// A notebook whose conflicts are all in its cells' sources, shown to the
/// merge editor as code: each cell's source in clear under a line that
/// names the cell, as in the "percent" script format, instead of the JSON
/// strings the file holds. The editor resolves that text; `file` writes
/// the notebook with the resolutions.
#[derive(Debug, Clone)]
pub struct View {
    root: Map<String, Value>,
    /// The cells with a conflict, by position: their source in pieces.
    cells: Vec<(usize, Vec<Piece>)>,
    conflicts: usize,
    text: String,
    marker_size: usize,
    comment: &'static str,
    indent: String,
    final_break: bool,
    /// Each conflict's sides as the cells have them: ours, base, theirs.
    sides: Vec<[Option<String>; 3]>,
    ran: Vec<Ran>,
}

/// A part of a conflicted cell's source.
#[derive(Debug, Clone)]
enum Piece {
    Text(String),
    /// The conflict at this position in the file.
    Conflict(usize),
}

impl View {
    /// The view of a notebook's `text`, `segments` being its conflicts as
    /// parsed, if it has any. `None` when a conflict is elsewhere than in a
    /// cell's source, or not in the form `editable` tells: the file is
    /// then shown as it is.
    pub fn of(text: &str, segments: &[Segment], marker_size: usize) -> Option<View> {
        if !editable(segments) {
            return None;
        }
        let mark = mark(&[text]);
        let mut json = String::new();
        let mut conflicts = Vec::new();
        for segment in segments {
            match segment {
                Segment::Common(common) => json.push_str(common),
                Segment::Conflict(conflict) => {
                    json.push_str(&format!("\"{mark}{}\",\n", conflicts.len()));
                    conflicts.push(conflict);
                }
            }
        }
        let root = parse(&json, "the file").ok()?;
        let comment = comment_of(language_name(&root).unwrap_or("python"));
        let decoded = |side: &str| -> Option<String> {
            side.lines()
                .map(|line| serde_json::from_str::<String>(line.trim().strip_suffix(',')?).ok())
                .collect()
        };

        // Markers longer than any line of a source starts with.
        let mut size = marker_size;
        let mut cells = Vec::new();
        let mut found = 0;
        let sources: Vec<(&str, Vec<&str>)> = root
            .get("cells")?
            .as_array()?
            .iter()
            .map(|cell| {
                let lines = match cell.get("source") {
                    Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect(),
                    Some(Value::String(text)) => vec![text.as_str()],
                    _ => Vec::new(),
                };
                (kind_of(cell), lines)
            })
            .collect();
        for (index, (_, lines)) in sources.iter().enumerate() {
            if !lines.iter().any(|line| line.starts_with(&mark)) {
                continue;
            }
            let mut pieces: Vec<Piece> = Vec::new();
            for line in lines {
                match line.strip_prefix(&mark) {
                    Some(number) => {
                        let number: usize = number.parse().ok()?;
                        conflicts.get(number)?;
                        found += 1;
                        pieces.push(Piece::Conflict(number));
                    }
                    None => match pieces.last_mut() {
                        Some(Piece::Text(text)) => text.push_str(line),
                        _ => pieces.push(Piece::Text(line.to_string())),
                    },
                }
            }
            // Without the empty string `merge` ends such a source with, the
            // source has no line break of ours at its end: the view adds
            // one, which `file` takes off like the other.
            if lines.last() != Some(&"") {
                match pieces.last_mut() {
                    Some(Piece::Text(text)) => text.push('\n'),
                    _ => pieces.push(Piece::Text(String::from("\n"))),
                }
            }
            cells.push((index, pieces));
        }
        if found != conflicts.len() {
            return None;
        }
        let sides: Vec<[Option<String>; 3]> = conflicts
            .iter()
            .map(|conflict| {
                Some([
                    Some(decoded(&conflict.ours.text)?),
                    match &conflict.base {
                        Some(base) => Some(decoded(&base.text)?),
                        None => None,
                    },
                    Some(decoded(&conflict.theirs.text)?),
                ])
            })
            .collect::<Option<_>>()?;
        let every_line = sources
            .iter()
            .flat_map(|(_, lines)| lines.iter().flat_map(|line| line.lines()))
            .chain(
                sides
                    .iter()
                    .flatten()
                    .flatten()
                    .flat_map(|side| side.lines()),
            );
        for line in every_line {
            if let Some(first) = line.chars().next().filter(|c| "<|=>".contains(*c)) {
                size = size.max(line.chars().take_while(|c| *c == first).count() + 1);
            }
        }

        let mut shown = String::new();
        for (index, (kind, lines)) in sources.iter().enumerate() {
            let code = *kind == "code";
            shown.push_str(&format!("{comment} %% Cell {}", index + 1));
            if !code {
                shown.push_str(&format!(" [{kind}]"));
            }
            shown.push('\n');
            let show = |text: &str| -> String {
                if code {
                    return text.to_string();
                }
                text.split_inclusive('\n')
                    .map(|line| match line.trim_end_matches(['\n', '\r']) {
                        "" => format!("{comment}{line}"),
                        _ => format!("{comment} {line}"),
                    })
                    .collect()
            };
            match cells.iter().find(|(cell, _)| *cell == index) {
                None => shown.push_str(&show(&format!("{}\n", lines.concat()))),
                Some((_, pieces)) => {
                    for piece in pieces {
                        match piece {
                            Piece::Text(text) => shown.push_str(&show(text)),
                            Piece::Conflict(number) => {
                                let conflict = conflicts[*number];
                                let [ours, base, theirs] = &sides[*number];
                                let marker = |c: &str, label: &str| match label {
                                    "" => format!("{}\n", c.repeat(size)),
                                    label => format!("{} {label}\n", c.repeat(size)),
                                };
                                shown.push_str(&marker("<", &conflict.ours.label));
                                shown.push_str(&show(ours.as_deref().unwrap_or("")));
                                if let (Some(base), Some(side)) = (base, &conflict.base) {
                                    shown.push_str(&marker("|", &side.label));
                                    shown.push_str(&show(base));
                                }
                                shown.push_str(&marker("=", ""));
                                shown.push_str(&show(theirs.as_deref().unwrap_or("")));
                                shown.push_str(&marker(">", &conflict.theirs.label));
                            }
                        }
                    }
                }
            }
            shown.push('\n');
        }
        Some(View {
            root,
            cells,
            conflicts: conflicts.len(),
            text: shown,
            marker_size: size,
            comment,
            indent: indent_of(text),
            final_break: text.ends_with('\n'),
            sides,
            ran: Vec::new(),
        })
    }

    /// The view with what each side's run left in its conflicted cells
    /// (`NotebookMerge::ran`), for `file` to give back.
    pub fn with_ran(mut self, ran: Vec<Ran>) -> View {
        self.ran = ran;
        self
    }

    /// A conflict's source lines on one side, as the cell has them (a
    /// markdown cell's without the view's comment sign).
    pub fn side(&self, conflict: usize, ours: bool) -> Option<&str> {
        let [ours_side, _, theirs_side] = self.sides.get(conflict)?;
        if ours { ours_side } else { theirs_side }.as_deref()
    }

    /// The notebook as code, with markers of `marker_size`.
    pub fn text(&self) -> &str {
        &self.text
    }

    pub fn marker_size(&self) -> usize {
        self.marker_size
    }

    /// The name of the language of its code cells ("python", "R"…), as
    /// the notebook's metadata have it.
    pub fn language(&self) -> Option<&str> {
        language_name(&self.root)
    }

    /// The notebook's file with each conflict resolved by the text the
    /// editor has for it, in the view's form; `None` unless there is one
    /// text per conflict.
    pub fn file(&self, resolutions: &[&str]) -> Option<String> {
        if resolutions.len() != self.conflicts {
            return None;
        }
        let mut root = self.root.clone();
        let cells = root.get_mut("cells")?.as_array_mut()?;
        for (index, pieces) in &self.cells {
            let cell = cells.get_mut(*index)?.as_object_mut()?;
            let code = cell.get("cell_type").and_then(Value::as_str) == Some("code");
            let mut source = String::new();
            for piece in pieces {
                match piece {
                    Piece::Text(text) => source.push_str(text),
                    Piece::Conflict(number) if code => source.push_str(resolutions[*number]),
                    Piece::Conflict(number) => {
                        // A line typed without the comment sign is kept whole.
                        for line in resolutions[*number].split_inclusive('\n') {
                            let line = line.strip_prefix(self.comment).unwrap_or(line);
                            source.push_str(line.strip_prefix(' ').unwrap_or(line));
                        }
                    }
                }
            }
            if source.ends_with('\n') {
                source.pop();
            }
            // Resolved as one side has it: that side's run is its own.
            let id = cell.get("id").and_then(Value::as_str);
            let side = self
                .ran
                .iter()
                .find(|ran| ran.cell == *index && ran.id.as_deref() == id)
                .and_then(|ran| {
                    [&ran.ours, &ran.theirs]
                        .into_iter()
                        .find(|side| side.source == source)
                });
            if let (true, Some(side)) = (code, side) {
                cell.insert(String::from("outputs"), side.outputs.clone());
                cell.insert(
                    String::from("execution_count"),
                    side.execution_count.clone(),
                );
            }
            cell.insert(
                String::from("source"),
                Value::Array(source.split_inclusive('\n').map(Value::from).collect()),
            );
        }
        let mut written = write(&Value::Object(root), &self.indent);
        if !self.final_break {
            written.pop();
        }
        Some(written)
    }
}

/// The language of a notebook's code cells, as its metadata name it.
fn language_name(root: &Map<String, Value>) -> Option<&str> {
    let metadata = root.get("metadata")?;
    metadata
        .pointer("/language_info/name")
        .or_else(|| metadata.pointer("/kernelspec/language"))
        .and_then(Value::as_str)
}

/// The extension files in a notebook's language have, to find its grammar.
pub fn extension_of(language: &str) -> String {
    match language.to_ascii_lowercase().as_str() {
        "python" | "ipython" => "py",
        "javascript" | "node" => "js",
        "typescript" => "ts",
        "rust" => "rs",
        "kotlin" => "kt",
        "ruby" => "rb",
        "bash" | "shell" => "sh",
        "c++" | "c++11" | "c++14" | "c++17" => "cpp",
        "julia" => "jl",
        other => return other.to_string(),
    }
    .to_string()
}

/// The sign that starts a line comment in a notebook's language.
fn comment_of(language: &str) -> &'static str {
    match extension_of(language).as_str() {
        "js" | "ts" | "rs" | "kt" | "cpp" | "c" | "go" | "java" | "swift" | "scala" | "cs" => "//",
        _ => "#",
    }
}

struct Merger<'a, 'b> {
    outputs: Outputs,
    marker_size: usize,
    merge_lines: &'a mut MergeLines<'b>,
    /// The indentation of a source line in the file.
    prefix: String,
    /// What stands for a conflicted source while the notebook is written:
    /// text none of the versions holds.
    mark: String,
    blocks: Vec<Block>,
    settled: Settled,
}

/// A conflicted cell's source lines, with markers.
struct Block {
    text: String,
    preview: String,
    /// For a code cell: ours and theirs as each ran it.
    ran: Option<[RanSide; 2]>,
}

/// A cell of one version.
struct Cell<'a> {
    map: &'a Map<String, Value>,
    kind: &'a str,
    id: Option<&'a str>,
    source: String,
}

impl<'a> Cell<'a> {
    fn of(value: &'a Value) -> Option<Cell<'a>> {
        let map = value.as_object()?;
        Some(Cell {
            map,
            kind: map.get("cell_type").and_then(Value::as_str).unwrap_or(""),
            id: map.get("id").and_then(Value::as_str),
            source: text_of(map.get("source")),
        })
    }

    /// Whether `other` is this cell in another version.
    fn is(&self, other: &Cell) -> bool {
        if self.id.is_some() && self.id == other.id {
            return true;
        }
        self.kind == other.kind && similar(&self.source, &other.source)
    }

    /// What running the cell left: its outputs and execution count.
    fn ran(&self) -> (Value, Value) {
        (
            self.map
                .get("outputs")
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
            self.map
                .get("execution_count")
                .cloned()
                .unwrap_or(Value::Null),
        )
    }
}

/// Where a merged cell's source comes from.
enum From {
    Ours,
    Theirs,
    /// Both sides have it.
    Both,
    /// Lines of each side, or a conflict.
    Mixed,
}

impl Merger<'_, '_> {
    fn cells(
        &mut self,
        base: &[Cell],
        ours: &[Cell],
        theirs: &[Cell],
    ) -> Result<Vec<Value>, String> {
        let in_ours = align(base, ours);
        let in_theirs = align(base, theirs);
        let added_ours = added(base.len(), ours.len(), &in_ours);
        let added_theirs = added(base.len(), theirs.len(), &in_theirs);
        let of = |pairs: &[(usize, usize)], index: usize| {
            pairs
                .iter()
                .find(|(base, _)| *base == index)
                .map(|(_, side)| *side)
        };
        let mut cells = Vec::new();
        for index in 0..=base.len() {
            self.added(
                &mut cells,
                &pick(ours, &added_ours[index]),
                &pick(theirs, &added_theirs[index]),
            )?;
            let Some(base) = base.get(index) else {
                break;
            };
            match (
                of(&in_ours, index).map(|at| &ours[at]),
                of(&in_theirs, index).map(|at| &theirs[at]),
            ) {
                (None, None) => {}
                (Some(kept), None) | (None, Some(kept)) => {
                    if kept.source != base.source || kept.kind != base.kind {
                        self.settled.kept_changed += 1;
                        cells.push(Value::Object(kept.map.clone()));
                    }
                }
                (Some(ours), Some(theirs)) => cells.push(self.cell(Some(base), ours, theirs)?),
            }
        }
        Ok(cells)
    }

    /// The cells the sides added at one place: a cell both added is merged,
    /// the others are all kept, ours first.
    fn added(
        &mut self,
        cells: &mut Vec<Value>,
        ours: &[&Cell],
        theirs: &[&Cell],
    ) -> Result<(), String> {
        let pairs = align_by(ours, theirs, |a, b| a.is(b));
        let (mut at_ours, mut at_theirs) = (0, 0);
        let mut alone = (false, false);
        let ends = [(ours.len(), theirs.len())];
        for (to_ours, to_theirs) in pairs.iter().chain(&ends) {
            for cell in &ours[at_ours..*to_ours] {
                alone.0 = true;
                cells.push(Value::Object(cell.map.clone()));
            }
            for cell in &theirs[at_theirs..*to_theirs] {
                alone.1 = true;
                cells.push(Value::Object(cell.map.clone()));
            }
            if let (Some(ours), Some(theirs)) = (ours.get(*to_ours), theirs.get(*to_theirs)) {
                cells.push(self.cell(None, ours, theirs)?);
            }
            (at_ours, at_theirs) = (to_ours + 1, to_theirs + 1);
        }
        if alone == (true, true) {
            self.settled.kept_both += 1;
        }
        Ok(())
    }

    /// A cell both sides have, merged; `base` is `None` when both added it.
    fn cell(&mut self, base: Option<&Cell>, ours: &Cell, theirs: &Cell) -> Result<Value, String> {
        let mut cell = ours.map.clone();
        let kind = match base {
            Some(base) if base.kind == ours.kind => theirs.kind,
            _ => ours.kind,
        };
        cell.insert(String::from("cell_type"), Value::from(kind));
        if ours.id.is_none()
            && let Some(id) = theirs.id
        {
            cell.insert(String::from("id"), Value::from(id));
        }

        let base_source = base.map(|base| base.source.as_str());
        let blocks = self.blocks.len();
        let from = if ours.source == theirs.source {
            From::Both
        } else if base_source == Some(theirs.source.as_str()) {
            From::Ours
        } else if base_source == Some(ours.source.as_str()) {
            cell.insert(String::from("source"), source_of(theirs));
            From::Theirs
        } else {
            let from = self.source(&mut cell, base_source, ours, theirs)?;
            // Left in conflict: what each side ran is kept beside it.
            if kind == "code"
                && self.blocks.len() > blocks
                && let Some(block) = self.blocks.last_mut()
            {
                let side = |cell: &Cell| {
                    let (outputs, execution_count) = cell.ran();
                    RanSide {
                        source: cell.source.clone(),
                        outputs,
                        execution_count,
                    }
                };
                block.ran = Some([side(ours), side(theirs)]);
            }
            from
        };

        if kind == "code" {
            let (ours_ran, theirs_ran) = (ours.ran(), theirs.ran());
            let ran = match from {
                From::Ours => Some(ours_ran),
                From::Theirs => Some(theirs_ran),
                From::Both if ours_ran == theirs_ran => Some(ours_ran),
                From::Both => {
                    let base_ran = base.map(Cell::ran);
                    if base_ran.as_ref() == Some(&ours_ran) {
                        Some(theirs_ran)
                    } else if base_ran.as_ref() == Some(&theirs_ran) {
                        Some(ours_ran)
                    } else {
                        self.settled.outputs += 1;
                        match self.outputs {
                            Outputs::Ours => Some(ours_ran),
                            Outputs::Theirs => Some(theirs_ran),
                            Outputs::Clear => None,
                        }
                    }
                }
                From::Mixed => {
                    let empty = |ran: &(Value, Value)| {
                        ran.0.as_array().is_none_or(Vec::is_empty) && ran.1.is_null()
                    };
                    // A cell left in conflict is not counted: it gets a
                    // side's run back when resolved as that side.
                    if self.blocks.len() == blocks && (!empty(&ours_ran) || !empty(&theirs_ran)) {
                        self.settled.cleared += 1;
                    }
                    None
                }
            };
            let (outputs, count) = ran.unwrap_or((Value::Array(Vec::new()), Value::Null));
            cell.insert(String::from("outputs"), outputs);
            cell.insert(String::from("execution_count"), count);
        } else {
            cell.shift_remove("outputs");
            cell.shift_remove("execution_count");
        }

        let handled = ["cell_type", "source", "outputs", "execution_count", "id"];
        let empty = Map::new();
        let base_map = base.map_or(&empty, |base| base.map);
        for key in keys(&[ours.map, theirs.map, base_map]) {
            if handled.contains(&key.as_str()) {
                continue;
            }
            let merged = three(
                base_map.get(&key),
                ours.map.get(&key),
                theirs.map.get(&key),
                &mut self.settled.metadata,
            );
            set(&mut cell, &key, merged);
        }
        Ok(Value::Object(cell))
    }

    /// Merges a source both sides changed, line by line.
    fn source(
        &mut self,
        cell: &mut Map<String, Value>,
        base: Option<&str>,
        ours: &Cell,
        theirs: &Cell,
    ) -> Result<From, String> {
        let lines = |source: &str| -> String {
            format!("{source}\n")
                .split_inclusive('\n')
                .map(|line| format!("{}{},\n", self.prefix, Value::from(line)))
                .collect()
        };
        // A cell both sides added has no base lines at all.
        let base = base.map(lines).unwrap_or_default();
        let merged = (self.merge_lines)(&base, &lines(&ours.source), &lines(&theirs.source))?;
        let segments = conflict::parse_with_marker_size(&merged, self.marker_size)
            .map_err(|error| format!("a cell's merged source cannot be read: {error}"))?;
        if conflict::conflicts(&segments).next().is_some() {
            cell.insert(
                String::from("source"),
                Value::Array(vec![Value::from(format!(
                    "{}{}",
                    self.mark,
                    self.blocks.len()
                ))]),
            );
            self.blocks.push(Block {
                text: merged,
                preview: ours
                    .source
                    .lines()
                    .find(|line| !line.trim().is_empty())
                    .unwrap_or("")
                    .trim()
                    .to_string(),
                ran: None,
            });
            return Ok(From::Mixed);
        }
        let mut source = String::new();
        for line in merged.lines() {
            let line = line.trim().trim_end_matches(',');
            source.push_str(
                &serde_json::from_str::<String>(line)
                    .map_err(|error| format!("a cell's merged source cannot be read: {error}"))?,
            );
        }
        if source.ends_with('\n') {
            source.pop();
        }
        Ok(if source == ours.source {
            From::Ours
        } else if source == theirs.source {
            cell.insert(String::from("source"), source_of(theirs));
            From::Theirs
        } else {
            self.settled.sources += 1;
            cell.insert(
                String::from("source"),
                Value::Array(source.split_inclusive('\n').map(Value::from).collect()),
            );
            From::Mixed
        })
    }

    /// The block a merged cell's source stands for.
    fn block_of(&self, cell: &Value) -> Option<&Block> {
        let lines = cell.get("source")?.as_array()?;
        let index = lines.first()?.as_str()?.strip_prefix(&self.mark)?;
        self.blocks.get(index.parse::<usize>().ok()?)
    }

    /// The block a line of the written notebook stands for.
    fn block_in(&self, line: &str) -> Option<&Block> {
        let index = line
            .trim()
            .strip_prefix('"')?
            .strip_suffix('"')?
            .strip_prefix(&self.mark)?;
        self.blocks.get(index.parse::<usize>().ok()?)
    }
}

fn parse(text: &str, which: &str) -> Result<Map<String, Value>, String> {
    let value: Value = serde_json::from_str(text)
        .map_err(|error| format!("{which} is not valid JSON: {error}"))?;
    let Value::Object(root) = value else {
        return Err(format!("{which} is not a notebook"));
    };
    if root.get("nbformat").and_then(Value::as_u64) != Some(4) {
        return Err(format!(
            "{which} is not in the notebook format 4, the only one merged"
        ));
    }
    if !root.get("cells").is_some_and(Value::is_array) {
        return Err(format!("{which} has no cells"));
    }
    Ok(root)
}

fn cells_of(root: &Map<String, Value>) -> Vec<Cell<'_>> {
    root.get("cells")
        .and_then(Value::as_array)
        .map(|cells| cells.iter().filter_map(Cell::of).collect())
        .unwrap_or_default()
}

fn kind_of(cell: &Value) -> &str {
    cell.get("cell_type").and_then(Value::as_str).unwrap_or("")
}

/// A source as one text: notebooks hold it as a string or as its lines.
fn text_of(source: Option<&Value>) -> String {
    match source {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Array(lines)) => lines.iter().filter_map(Value::as_str).collect(),
        _ => String::new(),
    }
}

fn source_of(cell: &Cell) -> Value {
    cell.map
        .get("source")
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()))
}

/// Whether two sources are one cell's, edited: the same text, or half of
/// the longer one's lines in common.
fn similar(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let lines = |text: &'_ str| -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|line| !line.is_empty())
            .map(str::to_string)
            .collect()
    };
    let (a, b) = (lines(a), lines(b));
    if a.is_empty() || b.is_empty() {
        return false;
    }
    let common = align_by(&a, &b, |a, b| a == b).len();
    common * 2 >= a.len().max(b.len())
}

fn align(base: &[Cell], side: &[Cell]) -> Vec<(usize, usize)> {
    align_by(base, side, |a, b| a.is(b))
}

/// The longest run of pairs, in order, that `same` holds for.
fn align_by<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> Vec<(usize, usize)> {
    let mut start = 0;
    while start < a.len() && start < b.len() && same(&a[start], &b[start]) {
        start += 1;
    }
    let (a_rest, b_rest) = (&a[start..], &b[start..]);
    let (rows, columns) = (a_rest.len(), b_rest.len());
    let matches: Vec<bool> = a_rest
        .iter()
        .flat_map(|a| b_rest.iter().map(|b| same(a, b)))
        .collect();
    // lengths[i][j]: the longest run in a_rest[i..] and b_rest[j..].
    let mut lengths = vec![0u32; (rows + 1) * (columns + 1)];
    let at = |row: usize, column: usize| row * (columns + 1) + column;
    for row in (0..rows).rev() {
        for column in (0..columns).rev() {
            lengths[at(row, column)] = if matches[row * columns + column] {
                lengths[at(row + 1, column + 1)] + 1
            } else {
                lengths[at(row + 1, column)].max(lengths[at(row, column + 1)])
            };
        }
    }
    let mut pairs: Vec<(usize, usize)> = (0..start).map(|index| (index, index)).collect();
    let (mut row, mut column) = (0, 0);
    while row < rows && column < columns {
        if matches[row * columns + column]
            && lengths[at(row, column)] == lengths[at(row + 1, column + 1)] + 1
        {
            pairs.push((start + row, start + column));
            row += 1;
            column += 1;
        } else if lengths[at(row + 1, column)] >= lengths[at(row, column + 1)] {
            row += 1;
        } else {
            column += 1;
        }
    }
    pairs
}

/// The cells a side added, by the base cell they come before (the base's
/// length for those after its last cell).
fn added(base: usize, side: usize, pairs: &[(usize, usize)]) -> Vec<Vec<usize>> {
    let mut added = vec![Vec::new(); base + 1];
    let mut next = 0;
    for index in 0..side {
        if pairs.get(next).is_some_and(|(_, at)| *at == index) {
            next += 1;
        } else {
            added[pairs.get(next).map_or(base, |(base, _)| *base)].push(index);
        }
    }
    added
}

fn pick<'a, 'b>(cells: &'a [Cell<'b>], indexes: &[usize]) -> Vec<&'a Cell<'b>> {
    indexes.iter().map(|index| &cells[*index]).collect()
}

/// The keys of the maps, in the order of the first that has each.
fn keys(maps: &[&Map<String, Value>]) -> Vec<String> {
    let mut keys: Vec<String> = Vec::new();
    for map in maps {
        for key in map.keys() {
            if !keys.contains(key) {
                keys.push(key.clone());
            }
        }
    }
    keys
}

fn set(map: &mut Map<String, Value>, key: &str, value: Option<Value>) {
    match value {
        Some(value) => {
            map.insert(key.to_string(), value);
        }
        None => {
            map.shift_remove(key);
        }
    }
}

/// A value merged from its three versions, key by key when they are
/// objects. Where both sides changed it differently, ours is kept and
/// `conflicts` counts it.
fn three(
    base: Option<&Value>,
    ours: Option<&Value>,
    theirs: Option<&Value>,
    conflicts: &mut usize,
) -> Option<Value> {
    if ours == theirs || base == theirs {
        return ours.cloned();
    }
    if base == ours {
        return theirs.cloned();
    }
    let (Some(Value::Object(ours_map)), Some(Value::Object(theirs_map))) = (ours, theirs) else {
        *conflicts += 1;
        return ours.cloned();
    };
    let empty = Map::new();
    let base_map = base.and_then(Value::as_object).unwrap_or(&empty);
    let mut merged = Map::new();
    for key in keys(&[ours_map, theirs_map]) {
        if let Some(value) = three(
            base_map.get(&key),
            ours_map.get(&key),
            theirs_map.get(&key),
            conflicts,
        ) {
            merged.insert(key, value);
        }
    }
    Some(Value::Object(merged))
}

/// Gives an id to the cells without one, or with one a cell before them
/// has: the format asks for unique ids from 4.5.
fn give_ids(cells: &mut [Value]) {
    let mut used: HashSet<String> = cells
        .iter()
        .filter_map(|cell| cell.get("id").and_then(Value::as_str))
        .map(str::to_string)
        .collect();
    let mut seen = HashSet::new();
    for (index, cell) in cells.iter_mut().enumerate() {
        let id = cell.get("id").and_then(Value::as_str).map(str::to_string);
        if let Some(id) = id
            && seen.insert(id)
        {
            continue;
        }
        let source = text_of(cell.get("source"));
        let mut hash = 0xcbf2_9ce4_8422_2325u64 ^ index as u64;
        for byte in source.bytes() {
            hash = (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3);
        }
        let mut id = format!("{:08x}", hash as u32);
        while !used.insert(id.clone()) {
            hash = hash.wrapping_mul(0x0100_0000_01b3).wrapping_add(1);
            id = format!("{:08x}", hash as u32);
        }
        seen.insert(id.clone());
        if let Some(cell) = cell.as_object_mut() {
            // After the cell's type, where Jupyter's sorted keys have it.
            let at = cell
                .keys()
                .position(|key| key == "cell_type")
                .map_or(0, |at| at + 1);
            cell.shift_insert(at.min(cell.len()), String::from("id"), Value::from(id));
        }
    }
}

/// The indentation the file is written with: Jupyter's is one space.
fn indent_of(text: &str) -> String {
    text.lines()
        .find_map(|line| {
            let indent: String = line
                .chars()
                .take_while(|c| *c == ' ' || *c == '\t')
                .collect();
            (!indent.is_empty()).then_some(indent)
        })
        .unwrap_or_else(|| String::from(" "))
}

/// Text none of the versions holds.
fn mark(texts: &[&str]) -> String {
    let mut mark = String::from("scry-conflict-");
    while texts.iter().any(|text| text.contains(&mark)) {
        mark.push('-');
    }
    mark
}

/// The notebook as Jupyter writes it, with a final line break.
fn write(value: &Value, indent: &str) -> String {
    let mut bytes = Vec::new();
    let mut serializer = serde_json::Serializer::with_formatter(
        &mut bytes,
        Jupyter(PrettyFormatter::with_indent(indent.as_bytes())),
    );
    // Writing JSON values to memory does not fail.
    let _ = value.serialize(&mut serializer);
    let mut text = String::from_utf8(bytes).unwrap_or_default();
    text.push('\n');
    text
}

/// Indented JSON with numbers as Python writes them, so that a number
/// in a cell nobody touched (`1e-05` in an output) is written back as it
/// was, and the next save in Jupyter changes nothing.
struct Jupyter<'a>(PrettyFormatter<'a>);

impl serde_json::ser::Formatter for Jupyter<'_> {
    fn write_f64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: f64) -> io::Result<()> {
        writer.write_all(python_float(value).as_bytes())
    }

    fn begin_array<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_array(writer)
    }

    fn end_array<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_object(writer)
    }

    fn end_object<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.0.begin_object_key(writer, first)
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.0.end_object_value(writer)
    }
}

/// `value` as Python's `repr` writes a float: the shortest digits that
/// read back the same, with an exponent under `1e-04` and from `1e+16`
/// (`1e-05`, `1.5e+20`), and `.0` after a whole number.
fn python_float(value: f64) -> String {
    let shortest = format!("{value:e}");
    let Some((mantissa, exponent)) = shortest.split_once('e') else {
        return shortest;
    };
    let Ok(exponent) = exponent.parse::<i32>() else {
        return shortest;
    };
    if !(-4..16).contains(&exponent) {
        let sign = if exponent < 0 { '-' } else { '+' };
        return format!("{mantissa}e{sign}{:02}", exponent.abs());
    }
    let (sign, mantissa) = match mantissa.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", mantissa),
    };
    let digits: String = mantissa.chars().filter(|digit| *digit != '.').collect();
    if exponent < 0 {
        let zeros = "0".repeat(exponent.unsigned_abs() as usize - 1);
        return format!("{sign}0.{zeros}{digits}");
    }
    let whole = exponent as usize + 1;
    if digits.len() <= whole {
        let zeros = "0".repeat(whole - digits.len());
        format!("{sign}{digits}{zeros}.0")
    } else {
        format!("{sign}{}.{}", &digits[..whole], &digits[whole..])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A notebook of code cells: (id, source, execution count, output).
    fn notebook(cells: &[(&str, &str, Option<u32>, &str)]) -> String {
        let cells: Vec<Value> = cells
            .iter()
            .map(|(id, source, count, output)| {
                let outputs = if output.is_empty() {
                    json!([])
                } else {
                    json!([{"name": "stdout", "output_type": "stream", "text": [output]}])
                };
                json!({
                    "cell_type": "code",
                    "execution_count": count,
                    "id": id,
                    "metadata": {},
                    "outputs": outputs,
                    "source": source.split_inclusive('\n').collect::<Vec<_>>(),
                })
            })
            .collect();
        write(
            &json!({
                "cells": cells,
                "metadata": {"language_info": {"name": "python", "version": "3.11.4"}},
                "nbformat": 4,
                "nbformat_minor": 5,
            }),
            " ",
        )
    }

    /// Stands for `git merge-file`: a conflict whenever both sides differ
    /// from the base, without looking at lines.
    fn whole(base: &str, ours: &str, theirs: &str) -> Result<String, String> {
        Ok(format!(
            "<<<<<<< ours\n{ours}||||||| base\n{base}=======\n{theirs}>>>>>>> theirs\n"
        ))
    }

    fn merged(base: &str, ours: &str, theirs: &str, outputs: Outputs) -> NotebookMerge {
        merge(base, ours, theirs, outputs, 7, &mut whole).unwrap()
    }

    fn cells(text: &str) -> Vec<Value> {
        let root: Value = serde_json::from_str(text).unwrap();
        root["cells"].as_array().unwrap().clone()
    }

    #[test]
    fn cells_both_sides_ran_are_settled_without_a_conflict() {
        let base = notebook(&[
            ("a", "x = 1", Some(1), "1"),
            ("b", "print(x)", Some(2), "1"),
        ]);
        let ours = notebook(&[
            ("a", "x = 1", Some(5), "1"),
            ("b", "print(x)", Some(6), "1"),
        ]);
        let theirs = notebook(&[
            ("a", "x = 1", Some(9), "1"),
            ("b", "print(x)", Some(2), "1"),
        ]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert!(merge.conflicts.is_empty());
        assert_eq!(merge.settled.outputs, 1);
        let cells = cells(&merge.text);
        // Both ran the first: ours. Only ours ran the second.
        assert_eq!(cells[0]["execution_count"], 5);
        assert_eq!(cells[1]["execution_count"], 6);
        let theirs_kept = merged(&base, &ours, &theirs, Outputs::Theirs);
        assert_eq!(
            super::tests::cells(&theirs_kept.text)[0]["execution_count"],
            9
        );
        let cleared = merged(&base, &ours, &theirs, Outputs::Clear);
        let first = &super::tests::cells(&cleared.text)[0];
        assert_eq!(first["execution_count"], Value::Null);
        assert_eq!(first["outputs"], json!([]));
    }

    #[test]
    fn outputs_follow_the_side_whose_source_is_kept() {
        let base = notebook(&[("a", "x = 1", Some(1), "1")]);
        // Ours ran it again; theirs changed the source and ran it.
        let ours = notebook(&[("a", "x = 1", Some(7), "1")]);
        let theirs = notebook(&[("a", "x = 2", Some(3), "2")]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        let cell = &cells(&merge.text)[0];
        assert_eq!(cell["source"], json!(["x = 2"]));
        assert_eq!(cell["execution_count"], 3);
        assert_eq!(cell["outputs"][0]["text"], json!(["2"]));
        assert_eq!(merge.settled, Settled::default());
    }

    #[test]
    fn a_source_both_changed_is_left_with_markers_any_resolution_keeps_valid() {
        let base = notebook(&[("a", "x = 1\nprint(x)", Some(1), "1")]);
        let ours = notebook(&[("a", "x = 2\nprint(x)", Some(2), "2")]);
        let theirs = notebook(&[("a", "x = 3\nprint(x)", Some(3), "3")]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert_eq!(
            merge.conflicts,
            vec![CellConflict {
                cell: 1,
                kind: String::from("code"),
                preview: String::from("x = 2"),
            }]
        );
        assert_eq!(merge.settled.cleared, 0);
        assert!(merge.text.contains(
            "   \"source\": [\n<<<<<<< ours\n    \"x = 2\\n\",\n    \"print(x)\\n\",\n||||||| base\n"
        ));
        assert!(merge.text.contains(">>>>>>> theirs\n    \"\"\n   ]\n"));

        let segments = conflict::parse(&merge.text).unwrap();
        assert!(editable(&segments));
        // Each side taken, then both: a notebook every time.
        for take in [0, 1, 2] {
            let resolved: String = segments
                .iter()
                .map(|segment| match segment {
                    Segment::Common(text) => text.clone(),
                    Segment::Conflict(conflict) => match take {
                        0 => conflict.ours.text.clone(),
                        1 => conflict.theirs.text.clone(),
                        _ => format!("{}{}", conflict.ours.text, conflict.theirs.text),
                    },
                })
                .collect();
            let finished = finish(&resolved).unwrap();
            let cell = &cells(&finished)[0];
            let expected = match take {
                0 => json!(["x = 2\n", "print(x)"]),
                1 => json!(["x = 3\n", "print(x)"]),
                _ => json!(["x = 2\n", "print(x)\n", "x = 3\n", "print(x)"]),
            };
            assert_eq!(cell["source"], expected);
            assert_eq!(cell["outputs"], json!([]));
            assert_eq!(cell["execution_count"], Value::Null);
            assert_eq!(finish(&finished), None);
        }
    }

    /// A notebook with a markdown cell and a code cell, both changed on
    /// both sides, merged then seen as code.
    fn viewed() -> (NotebookMerge, View) {
        let with = |title: &str, load: &str| {
            let mut root: Value = serde_json::from_str(&notebook(&[
                ("a", "import os", None, ""),
                ("b", &format!("x = {load}\nprint(x)"), Some(1), "1"),
            ]))
            .unwrap();
            let cells = root["cells"].as_array_mut().unwrap();
            cells.insert(
                0,
                json!({"cell_type": "markdown", "id": "t", "metadata": {}, "source": [format!("# {title}\n"), "\n", "Notes"]}),
            );
            write(&root, " ")
        };
        let merge = merged(
            &with("Study", "1"),
            &with("Our study", "2"),
            &with("Their study", "3"),
            Outputs::Ours,
        );
        let segments = conflict::parse(&merge.text).unwrap();
        let view = View::of(&merge.text, &segments, 7).unwrap();
        (merge, view)
    }

    #[test]
    fn a_merged_notebook_is_shown_as_code_cell_by_cell() {
        let (_, view) = viewed();
        assert_eq!(view.language(), Some("python"));
        assert_eq!(
            view.text(),
            "# %% Cell 1 [markdown]\n\
             <<<<<<< ours\n# # Our study\n#\n# Notes\n\
             ||||||| base\n# # Study\n#\n# Notes\n\
             =======\n# # Their study\n#\n# Notes\n\
             >>>>>>> theirs\n\
             \n\
             # %% Cell 2\nimport os\n\
             \n\
             # %% Cell 3\n\
             <<<<<<< ours\nx = 2\nprint(x)\n\
             ||||||| base\nx = 1\nprint(x)\n\
             =======\nx = 3\nprint(x)\n\
             >>>>>>> theirs\n\
             \n"
        );
    }

    #[test]
    fn a_cell_resolved_as_one_side_has_it_gets_that_side_s_outputs_back() {
        let base = notebook(&[("a", "x = 1\nprint(x)", Some(1), "1")]);
        let ours = notebook(&[("a", "x = 2\nprint(x)", Some(5), "2")]);
        let theirs = notebook(&[("a", "x = 3\nprint(x)", Some(9), "3")]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert_eq!(merge.ran.len(), 1);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7)
            .unwrap()
            .with_ran(merge.ran.clone());
        assert_eq!(view.side(0, true), Some("x = 2\nprint(x)\n"));
        let saved = |resolution: &str| cells(&view.file(&[resolution]).unwrap())[0].clone();

        let as_theirs = saved("x = 3\nprint(x)\n");
        assert_eq!(as_theirs["execution_count"], 9);
        assert_eq!(as_theirs["outputs"], cells(&theirs)[0]["outputs"]);
        assert_eq!(saved("x = 2\nprint(x)\n")["execution_count"], 5);
        // Another source than either side ran: to run again.
        let typed = saved("x = 4\nprint(x)\n");
        assert_eq!(typed["execution_count"], Value::Null);
        assert_eq!(typed["outputs"], json!([]));
    }

    #[test]
    fn the_view_s_resolutions_are_written_to_the_notebook_s_file() {
        let (merge, view) = viewed();
        // The first as theirs shows it, the second typed by hand.
        let file = view
            .file(&["# # Their study\n#\n# Notes\n", "x = 4\n\nprint(x)\n"])
            .unwrap();
        let cells = cells(&file);
        assert_eq!(
            cells[0]["source"],
            json!(["# Their study\n", "\n", "Notes"])
        );
        assert_eq!(cells[1]["source"], json!(["import os"]));
        assert_eq!(cells[2]["source"], json!(["x = 4\n", "\n", "print(x)"]));
        assert_eq!(cells[2]["outputs"], json!([]));
        assert!(file.ends_with("}\n"));
        // The same as resolving the file's own lines.
        let segments = conflict::parse(&merge.text).unwrap();
        let theirs: String = segments
            .iter()
            .map(|segment| match segment {
                Segment::Common(text) => text.clone(),
                Segment::Conflict(conflict) => conflict.theirs.text.clone(),
            })
            .collect();
        assert_eq!(
            view.file(&["# # Their study\n#\n# Notes\n", "x = 3\nprint(x)\n"]),
            finish(&theirs)
        );
        // A cell emptied, a markdown line typed without its comment sign.
        let file = view.file(&["Plain title\n", ""]).unwrap();
        assert_eq!(
            super::tests::cells(&file)[0]["source"],
            json!(["Plain title"])
        );
        assert_eq!(super::tests::cells(&file)[2]["source"], json!([]));
        assert_eq!(view.file(&["only one"]), None);
    }

    #[test]
    fn a_notebook_git_merged_by_lines_has_no_view() {
        let text = "{\n \"cells\": [\n  {\n<<<<<<< ours\n   \"execution_count\": 5,\n=======\n   \"execution_count\": 9,\n>>>>>>> theirs\n  }\n ]\n}\n";
        assert!(View::of(text, &conflict::parse(text).unwrap(), 7).is_none());
    }

    #[test]
    fn a_source_line_that_looks_like_a_marker_gets_longer_markers() {
        let base = notebook(&[("a", "x = 1", None, "")]);
        let ours = notebook(&[("a", "x = 2\n=======", None, "")]);
        let theirs = notebook(&[("a", "x = 3", None, "")]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert_eq!(view.marker_size(), 8);
        let shown = conflict::parse_with_marker_size(view.text(), 8).unwrap();
        let conflict = conflict::conflicts(&shown).next().unwrap();
        assert_eq!(conflict.ours.text, "x = 2\n=======\n");
    }

    #[test]
    fn git_s_own_conflicts_are_not_editable() {
        let text = "{\n \"cells\": [\n  {\n<<<<<<< ours\n   \"execution_count\": 5,\n=======\n   \"execution_count\": 9,\n>>>>>>> theirs\n  }\n ]\n}\n";
        assert!(!editable(&conflict::parse(text).unwrap()));
        // The last line of a source has no comma: taking both would break it.
        let text = "<<<<<<< ours\n    \"x = 2\"\n=======\n    \"x = 3\"\n>>>>>>> theirs\n";
        assert!(!editable(&conflict::parse(text).unwrap()));
    }

    #[test]
    fn cells_are_added_and_deleted_as_each_side_did() {
        let base = notebook(&[
            ("a", "x = 1", None, ""),
            ("b", "y = 2", None, ""),
            ("c", "z = 3", None, ""),
        ]);
        // Ours adds one after the first and deletes the last.
        let ours = notebook(&[
            ("a", "x = 1", None, ""),
            ("n", "import os", None, ""),
            ("b", "y = 2", None, ""),
        ]);
        // Theirs deletes the second and adds one at the end.
        let theirs = notebook(&[
            ("a", "x = 1", None, ""),
            ("c", "z = 3", None, ""),
            ("m", "done()", None, ""),
        ]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        let ids: Vec<String> = cells(&merge.text)
            .iter()
            .map(|cell| cell["id"].as_str().unwrap().to_string())
            .collect();
        assert_eq!(ids, ["a", "n", "m"]);
        assert_eq!(merge.settled, Settled::default());
        assert_eq!(merge.cells, 3);
    }

    #[test]
    fn a_cell_one_side_deleted_and_the_other_changed_is_kept() {
        let base = notebook(&[("a", "x = 1", None, ""), ("b", "y = 2\nz = 3", None, "")]);
        let ours = notebook(&[("a", "x = 1", None, "")]);
        let theirs = notebook(&[("a", "x = 1", None, ""), ("b", "y = 2\nz = 4", None, "")]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert_eq!(merge.settled.kept_changed, 1);
        assert_eq!(cells(&merge.text)[1]["source"], json!(["y = 2\n", "z = 4"]));
    }

    #[test]
    fn cells_both_sides_added_at_one_place_are_all_kept_ours_first() {
        let base = notebook(&[("a", "x = 1", None, "")]);
        let ours = notebook(&[
            ("a", "x = 1", None, ""),
            ("o", "import os", None, ""),
            ("s", "same()", None, ""),
        ]);
        let theirs = notebook(&[
            ("a", "x = 1", None, ""),
            ("t", "import sys", None, ""),
            ("u", "same()", None, ""),
        ]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        let ids: Vec<String> = cells(&merge.text)
            .iter()
            .map(|cell| cell["id"].as_str().unwrap().to_string())
            .collect();
        // The cell both added with the same source is there once.
        assert_eq!(ids, ["a", "o", "t", "s"]);
        assert_eq!(merge.settled.kept_both, 1);
        assert!(merge.conflicts.is_empty());
    }

    #[test]
    fn metadata_is_merged_by_key_and_ours_is_kept_on_a_conflict() {
        let with = |version: &str, extra: Value| {
            let mut root: Value =
                serde_json::from_str(&notebook(&[("a", "x = 1", None, "")])).unwrap();
            root["metadata"]["language_info"]["version"] = Value::from(version);
            if !extra.is_null() {
                root["metadata"]["extra"] = extra;
            }
            write(&root, " ")
        };
        let merge = merged(
            &with("3.11.4", Value::Null),
            &with("3.12.1", Value::Null),
            &with("3.10.9", json!(true)),
            Outputs::Ours,
        );
        let root: Value = serde_json::from_str(&merge.text).unwrap();
        assert_eq!(root["metadata"]["language_info"]["version"], "3.12.1");
        assert_eq!(root["metadata"]["extra"], true);
        assert_eq!(merge.settled.metadata, 1);
    }

    #[test]
    fn the_file_is_written_as_ours_is_and_ids_stay_unique() {
        let base = notebook(&[("a", "x = 1", None, ""), ("b", "y = 2", None, "")]);
        let ours = notebook(&[
            ("a", "x = 1", None, ""),
            ("dup", "import os", None, ""),
            ("b", "y = 2", None, ""),
        ]);
        let theirs = notebook(&[
            ("a", "x = 1", None, ""),
            ("b", "y = 2", None, ""),
            ("dup", "import sys", None, ""),
        ]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        let cells = cells(&merge.text);
        assert_eq!(cells.len(), 4);
        assert_eq!(cells[1]["id"], "dup");
        assert_ne!(cells[3]["id"], "dup");
        assert_eq!(cells[3]["source"], json!(["import sys"]));
        assert!(
            merge
                .text
                .starts_with("{\n \"cells\": [\n  {\n   \"cell_type\": \"code\",\n")
        );
        assert!(merge.text.ends_with("}\n"));
        // Nothing to merge: the file is ours, byte for byte.
        assert_eq!(merged(&base, &ours, &base, Outputs::Ours).text, ours);
    }

    /// Numbers are written as Python writes them, so a cell nobody
    /// touched comes back as Jupyter left it.
    #[test]
    fn numbers_are_written_as_python_writes_them() {
        let text = "{\n \"a\": [\n  1e-05,\n  1e+16,\n  0.0001,\n  1000000000000000.0,\n  1.5e-07,\n  -2.5,\n  3.0,\n  12,\n  -0.0,\n  1.2345e+20,\n  123.456\n ]\n}\n";
        let value: Value = serde_json::from_str(text).unwrap();
        assert_eq!(write(&value, " "), text);
    }

    #[test]
    fn what_is_not_a_notebook_is_refused() {
        let good = notebook(&[]);
        let refused =
            |text: &str| merge(&good, text, &good, Outputs::Ours, 7, &mut whole).unwrap_err();
        assert!(refused("<<<<<<< ours").starts_with("ours is not valid JSON"));
        assert_eq!(refused("[]"), "ours is not a notebook");
        assert_eq!(
            refused("{\"nbformat\": 3, \"worksheets\": []}"),
            "ours is not in the notebook format 4, the only one merged"
        );
    }
}
