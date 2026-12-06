//! Jupyter notebooks (`.ipynb`): git merges their JSON line by line, so a
//! conflict leaves markers through outputs, execution counts and metadata,
//! and Jupyter no longer opens the file. Most of it is noise: both sides ran
//! the same cells. This merges the three versions cell by cell instead,
//! settles what code can settle, and leaves only the cells whose source both
//! sides changed, with git's markers between the lines of their `source`
//! array, in a form where any resolution is still a valid notebook.

use std::collections::{HashMap, HashSet};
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

impl Settled {
    /// What was settled, a sentence for each kind there is.
    pub fn notes(&self) -> Vec<String> {
        let cells = |count: usize| format!("{count} {}", if count == 1 { "cell" } else { "cells" });
        [
            (
                self.outputs,
                format!(
                    "{} both sides ran, with the same source: outputs kept from ours",
                    cells(self.outputs)
                ),
            ),
            (
                self.sources,
                format!("{} with lines from both sides, merged", cells(self.sources)),
            ),
            (
                self.cleared,
                format!(
                    "{} with outputs cleared: the source comes from both sides, to run again",
                    cells(self.cleared)
                ),
            ),
            (
                self.kept_both,
                format!(
                    "{} place(s) where both sides added cells: all kept, ours first",
                    self.kept_both
                ),
            ),
            (
                self.kept_changed,
                format!(
                    "{} one side deleted or moved and the other changed: kept",
                    cells(self.kept_changed)
                ),
            ),
            (
                self.metadata,
                format!(
                    "{} metadata value(s) both sides changed: kept from ours",
                    self.metadata
                ),
            ),
        ]
        .into_iter()
        .filter(|(count, _)| *count > 0)
        .map(|(_, note)| note)
        .collect()
    }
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
    /// The cell's `outputs` and `execution_count`, as JSON.
    pub outputs: String,
    pub execution_count: String,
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
    let mut numbers = Numbers::default();
    let base_root = parse(base, "the base", &mut numbers)?;
    let ours_root = parse(ours, "ours", &mut numbers)?;
    let theirs_root = parse(theirs, "theirs", &mut numbers)?;
    let minor = [&ours_root, &theirs_root]
        .iter()
        .filter_map(|root| numbers.whole(root.get("nbformat_minor")))
        .max()
        .unwrap_or(0);
    let minor_written = numbers.value(&minor.to_string());
    let numbers = &numbers;
    let style = Style::of_versions(ours, theirs, base);
    let mut merger = Merger {
        numbers,
        outputs,
        marker_size,
        merge_lines,
        prefix: style.indent.repeat(4),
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
    root.insert(String::from("nbformat_minor"), minor_written);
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
    for line in style
        .json(&Value::Object(root), numbers)
        .split_inclusive('\n')
    {
        match merger.block_in(line) {
            Some(block) => {
                text.push_str(&block.text);
                text.push_str(&format!("{}\"\"\n", merger.prefix));
            }
            None => text.push_str(line),
        }
    }
    Ok(NotebookMerge {
        text: style.finished(text),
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
    let mut numbers = Numbers::default();
    let mut root = numbers.read(text).ok()?;
    let mut changed = false;
    for cell in root.get_mut("cells")?.as_array_mut()? {
        changed |= tidy(cell);
    }
    changed.then(|| write(&root, &Style::of(text), &numbers))
}

/// Takes off the empty string `merge` leaves at the end of a conflicted
/// cell's source, and the line break before it; tells whether it did.
fn tidy(cell: &mut Value) -> bool {
    let Some(lines) = cell.get_mut("source").and_then(Value::as_array_mut) else {
        return false;
    };
    if lines.last().and_then(Value::as_str) != Some("") {
        return false;
    }
    lines.pop();
    let Some(last) = lines.last().and_then(Value::as_str) else {
        return true;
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
    true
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
    style: Style,
    numbers: Numbers,
    /// Every conflicted source ends with the empty string `merge` writes.
    in_cells: bool,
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
        let mut numbers = Numbers::default();
        let root = parse(&json, "the file", &mut numbers).ok()?;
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
        let mut in_cells = true;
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
                in_cells = false;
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
            style: Style::of(text),
            numbers,
            in_cells,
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

    /// Whether the file is as `merge` writes it: each conflicted source
    /// ends with an empty string. Git's own line merge can leave a
    /// conflict in a source alone too, with one side's outputs around it.
    pub fn in_cells(&self) -> bool {
        self.in_cells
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
        let mut numbers = self.numbers.clone();
        let cells = root.get_mut("cells")?.as_array_mut()?;
        // A cell resolved in the file itself, its markers taken off.
        for (index, cell) in cells.iter_mut().enumerate() {
            if !self
                .cells
                .iter()
                .any(|(conflicted, _)| *conflicted == index)
            {
                tidy(cell);
            }
        }
        for (index, pieces) in &self.cells {
            let cell = cells.get_mut(*index)?.as_object_mut()?;
            let code = cell.get("cell_type").and_then(Value::as_str) == Some("code");
            let mut source = String::new();
            for piece in pieces {
                match piece {
                    Piece::Text(text) => source.push_str(text),
                    Piece::Conflict(number) if code => source.push_str(resolutions[*number]),
                    Piece::Conflict(number) => {
                        // The view writes the sign and a space before a
                        // line, the sign alone for a blank one: a line
                        // typed otherwise (`## Section`) is kept whole.
                        for line in resolutions[*number].split_inclusive('\n') {
                            let shown = line.strip_prefix(self.comment).and_then(|rest| {
                                rest.strip_prefix(' ').or_else(|| {
                                    rest.trim_end_matches(['\n', '\r'])
                                        .is_empty()
                                        .then_some(rest)
                                })
                            });
                            source.push_str(shown.unwrap_or(line));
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
            // Any other source is neither side's: to run again, whatever
            // the file held for the cell.
            if code {
                let (outputs, count) = match side {
                    Some(side) => (
                        numbers.read(&side.outputs).ok()?,
                        numbers.read(&side.execution_count).ok()?,
                    ),
                    None => (Value::Array(Vec::new()), Value::Null),
                };
                cell.insert(String::from("outputs"), outputs);
                cell.insert(String::from("execution_count"), count);
            }
            cell.insert(
                String::from("source"),
                Value::Array(source.split_inclusive('\n').map(Value::from).collect()),
            );
        }
        Some(write(&Value::Object(root), &self.style, &numbers))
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
    numbers: &'a Numbers,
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

    /// Whether `other` is this cell in another version: the cell with its
    /// id, or, when neither's id is in the other's version (`mine` and
    /// `others` are the ids each version has), one of its kind with a
    /// similar source.
    fn is(&self, other: &Cell, mine: &HashSet<&str>, others: &HashSet<&str>) -> bool {
        if self.id.is_some() && self.id == other.id {
            return true;
        }
        self.free(others)
            && other.free(mine)
            && self.kind == other.kind
            && similar(&self.source, &other.source)
    }

    /// Whether the cell's id, if it has one, is not in `others`: a cell
    /// whose id another version has is that cell there, and no other.
    fn free(&self, others: &HashSet<&str>) -> bool {
        self.id.is_none_or(|id| !others.contains(id))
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

/// The three versions' cells, and which is which from one to another.
struct Aligned<'a, 'b> {
    base: &'a [Cell<'b>],
    ours: &'a [Cell<'b>],
    theirs: &'a [Cell<'b>],
    /// Pairs of a base cell and the side's cell it is, in order.
    in_ours: Vec<(usize, usize)>,
    in_theirs: Vec<(usize, usize)>,
    /// Cells a side moved: where the side has each, to where the base has it.
    moved_ours: HashMap<usize, usize>,
    moved_theirs: HashMap<usize, usize>,
    /// The same from the base: where a side moved each cell to.
    away_ours: HashMap<usize, usize>,
    away_theirs: HashMap<usize, usize>,
    ours_ids: HashSet<&'b str>,
    theirs_ids: HashSet<&'b str>,
}

impl Aligned<'_, '_> {
    /// Where ours has the base's cell at `index`, unless it moved it.
    fn ours_of(&self, index: usize) -> Option<usize> {
        paired(&self.in_ours, index)
    }

    fn theirs_of(&self, index: usize) -> Option<usize> {
        paired(&self.in_theirs, index)
    }
}

fn paired(pairs: &[(usize, usize)], base: usize) -> Option<usize> {
    pairs
        .binary_search_by_key(&base, |(base, _)| *base)
        .ok()
        .map(|at| pairs[at].1)
}

fn ids_of<'a>(cells: &[Cell<'a>]) -> HashSet<&'a str> {
    cells.iter().filter_map(|cell| cell.id).collect()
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
        let moved_ours = moved(base, ours, &in_ours);
        let moved_theirs = moved(base, theirs, &in_theirs);
        let aligned = Aligned {
            base,
            ours,
            theirs,
            away_ours: moved_ours.iter().map(|(to, from)| (*from, *to)).collect(),
            away_theirs: moved_theirs.iter().map(|(to, from)| (*from, *to)).collect(),
            ours_ids: ids_of(ours),
            theirs_ids: ids_of(theirs),
            in_ours,
            in_theirs,
            moved_ours,
            moved_theirs,
        };
        let added_ours = added(base.len(), ours.len(), &aligned.in_ours);
        let added_theirs = added(base.len(), theirs.len(), &aligned.in_theirs);
        let mut cells = Vec::new();
        for index in 0..=base.len() {
            self.added(
                &mut cells,
                &aligned,
                &added_ours[index],
                &added_theirs[index],
            )?;
            let Some(base) = base.get(index) else {
                break;
            };
            // Moved by a side: merged where that side has it.
            if aligned.away_ours.contains_key(&index) || aligned.away_theirs.contains_key(&index) {
                continue;
            }
            match (
                aligned.ours_of(index).map(|at| &ours[at]),
                aligned.theirs_of(index).map(|at| &theirs[at]),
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

    /// The cells the sides have at one place and the base has not there
    /// (`ours` and `theirs` are their positions in each version): a cell
    /// both added is merged, the others are all kept, ours first. A cell a
    /// side moved there is merged with what the other side made of it.
    fn added(
        &mut self,
        cells: &mut Vec<Value>,
        aligned: &Aligned,
        ours: &[usize],
        theirs: &[usize],
    ) -> Result<(), String> {
        let pairs = align_by(ours, theirs, |a, b| {
            !aligned.moved_ours.contains_key(a)
                && !aligned.moved_theirs.contains_key(b)
                && aligned.ours[*a].is(&aligned.theirs[*b], &aligned.ours_ids, &aligned.theirs_ids)
        });
        let (mut at_ours, mut at_theirs) = (0, 0);
        let mut alone = (false, false);
        let ends = [(ours.len(), theirs.len())];
        for (to_ours, to_theirs) in pairs.iter().chain(&ends) {
            for index in &ours[at_ours..*to_ours] {
                let cell = &aligned.ours[*index];
                let Some(base) = aligned.moved_ours.get(index) else {
                    alone.0 = true;
                    cells.push(Value::Object(cell.map.clone()));
                    continue;
                };
                let theirs = aligned
                    .theirs_of(*base)
                    .or_else(|| aligned.away_theirs.get(base).copied());
                match theirs {
                    Some(at) => cells.push(self.cell(
                        Some(&aligned.base[*base]),
                        cell,
                        &aligned.theirs[at],
                    )?),
                    // Theirs deleted it: a cell moved is a cell changed.
                    None => {
                        self.settled.kept_changed += 1;
                        cells.push(Value::Object(cell.map.clone()));
                    }
                }
            }
            for index in &theirs[at_theirs..*to_theirs] {
                let cell = &aligned.theirs[*index];
                let Some(base) = aligned.moved_theirs.get(index) else {
                    alone.1 = true;
                    cells.push(Value::Object(cell.map.clone()));
                    continue;
                };
                // Moved by ours too: it is where ours has it.
                if aligned.away_ours.contains_key(base) {
                    continue;
                }
                match aligned.ours_of(*base) {
                    Some(at) => cells.push(self.cell(
                        Some(&aligned.base[*base]),
                        &aligned.ours[at],
                        cell,
                    )?),
                    None => {
                        self.settled.kept_changed += 1;
                        cells.push(Value::Object(cell.map.clone()));
                    }
                }
            }
            if let (Some(ours), Some(theirs)) = (ours.get(*to_ours), theirs.get(*to_theirs)) {
                cells.push(self.cell(None, &aligned.ours[*ours], &aligned.theirs[*theirs])?);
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
                let numbers = self.numbers;
                let side = |cell: &Cell| {
                    let (outputs, execution_count) = cell.ran();
                    RanSide {
                        source: cell.source.clone(),
                        outputs: numbers.json(&outputs),
                        execution_count: numbers.json(&execution_count),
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

fn parse(text: &str, which: &str, numbers: &mut Numbers) -> Result<Map<String, Value>, String> {
    if text.trim().is_empty() {
        return Err(format!(
            "{which} has no notebook: that side deleted the file"
        ));
    }
    let value = numbers
        .read(text)
        .map_err(|error| format!("{which} is not valid JSON: {error}"))?;
    let Value::Object(root) = value else {
        return Err(format!("{which} is not a notebook"));
    };
    if numbers.whole(root.get("nbformat")) != Some(4) {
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

/// The pairs of a base cell and the side's cell it is, in order.
fn align(base: &[Cell], side: &[Cell]) -> Vec<(usize, usize)> {
    let (base_ids, side_ids) = (ids_of(base), ids_of(side));
    let pairs = align_by(base, side, |a, b| a.is(b, &base_ids, &side_ids));
    // Between two pairs, as many cells left on each side, of the same
    // kinds: each rewritten where it was, when the format has no ids to
    // tell (two cells with ids of their own are two cells).
    let rewritten = |from: (usize, usize), to: (usize, usize)| -> Vec<(usize, usize)> {
        let (left, right) = (from.0..to.0, from.1..to.1);
        let same = left.len() == right.len()
            && left.clone().zip(right.clone()).all(|(a, b)| {
                let (a, b) = (&base[a], &side[b]);
                a.kind == b.kind
                    && (a.id.is_none() || b.id.is_none())
                    && a.free(&side_ids)
                    && b.free(&base_ids)
            });
        if same {
            left.zip(right).collect()
        } else {
            Vec::new()
        }
    };
    let mut all = Vec::new();
    let mut from = (0, 0);
    for pair in pairs {
        all.extend(rewritten(from, pair));
        all.push(pair);
        from = (pair.0 + 1, pair.1 + 1);
    }
    all.extend(rewritten(from, (base.len(), side.len())));
    all
}

/// The cells a side moved: a base cell the side has no cell for in order,
/// whose id one of the side's other cells has. Each by where the side has
/// it, to where the base has it.
fn moved(base: &[Cell], side: &[Cell], pairs: &[(usize, usize)]) -> HashMap<usize, usize> {
    let in_order: HashSet<usize> = pairs.iter().map(|(_, at)| *at).collect();
    let mut elsewhere: HashMap<&str, usize> = HashMap::new();
    for (index, cell) in side.iter().enumerate() {
        if let (false, Some(id)) = (in_order.contains(&index), cell.id) {
            elsewhere.entry(id).or_insert(index);
        }
    }
    let mut moved = HashMap::new();
    for (index, cell) in base.iter().enumerate() {
        if paired(pairs, index).is_some() {
            continue;
        }
        if let Some(at) = cell.id.and_then(|id| elsewhere.remove(id)) {
            moved.insert(at, index);
        }
    }
    moved
}

/// The longest run of pairs, in order, that `same` holds for.
fn align_by<T>(a: &[T], b: &[T], same: impl Fn(&T, &T) -> bool) -> Vec<(usize, usize)> {
    let mut start = 0;
    while start < a.len() && start < b.len() && same(&a[start], &b[start]) {
        start += 1;
    }
    let mut end = 0;
    while end < a.len() - start
        && end < b.len() - start
        && same(&a[a.len() - 1 - end], &b[b.len() - 1 - end])
    {
        end += 1;
    }
    let (a_rest, b_rest) = (&a[start..a.len() - end], &b[start..b.len() - end]);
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
    pairs.extend(
        (0..end)
            .rev()
            .map(|index| (a.len() - 1 - index, b.len() - 1 - index)),
    );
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
            // An id used twice is changed where the cell has it.
            if let Some(used) = cell.get_mut("id") {
                *used = Value::from(id);
                continue;
            }
            // After the cell's type, where Jupyter's sorted keys have it.
            let at = cell
                .keys()
                .position(|key| key == "cell_type")
                .map_or(0, |at| at + 1);
            cell.shift_insert(at.min(cell.len()), String::from("id"), Value::from(id));
        }
    }
}

/// How a notebook's file is written, as the file it comes from is.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Style {
    /// Jupyter's is one space.
    indent: String,
    /// Lines end with a carriage return and a line feed.
    crlf: bool,
    /// Characters outside ASCII are written as `\u` escapes, as Python
    /// does with `ensure_ascii`; Jupyter writes them as they are.
    ascii: bool,
    final_break: bool,
}

impl Style {
    fn of(text: &str) -> Style {
        Style::of_versions(text, "", "")
    }

    /// Ours' style; whether to escape is told by the first version that
    /// has a character to escape, one way or the other.
    fn of_versions(ours: &str, theirs: &str, base: &str) -> Style {
        let indent = ours
            .lines()
            .find_map(|line| {
                let indent: String = line
                    .chars()
                    .take_while(|c| *c == ' ' || *c == '\t')
                    .collect();
                (!indent.is_empty()).then_some(indent)
            })
            .unwrap_or_else(|| String::from(" "));
        Style {
            indent,
            crlf: ours.contains("\r\n"),
            ascii: [ours, theirs, base]
                .into_iter()
                .find_map(escapes)
                .unwrap_or(false),
            final_break: ours.ends_with('\n'),
        }
    }

    /// `value` as indented JSON with line feeds and a final one, before
    /// `finished`: `merge` puts the conflicted sources in between.
    fn json(&self, value: &Value, numbers: &Numbers) -> String {
        let mut bytes = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(
            &mut bytes,
            Jupyter {
                pretty: PrettyFormatter::with_indent(self.indent.as_bytes()),
                ascii: self.ascii,
                numbers,
            },
        );
        // Writing JSON values to memory does not fail.
        let _ = value.serialize(&mut serializer);
        let mut text = String::from_utf8(bytes).unwrap_or_default();
        text.push('\n');
        text
    }

    /// The file's text from `json`'s: its line ends and its last one.
    fn finished(&self, mut text: String) -> String {
        if !self.final_break && text.ends_with('\n') {
            text.pop();
        }
        // Every line feed is between two values: those of the strings
        // are escaped.
        if self.crlf {
            text = text.replace('\n', "\r\n");
        }
        text
    }
}

/// Whether a JSON text escapes its characters outside ASCII: `None` when
/// it has none, written either way.
fn escapes(text: &str) -> Option<bool> {
    if !text.is_ascii() {
        return Some(false);
    }
    let mut rest = text;
    while let Some(at) = rest.find('\\') {
        rest = &rest[at + 1..];
        match rest.strip_prefix('u') {
            Some(digits) => {
                let unit = digits
                    .get(..4)
                    .and_then(|hex| u32::from_str_radix(hex, 16).ok());
                if unit.is_some_and(|unit| unit >= 0x80) {
                    return Some(true);
                }
            }
            // Whatever is escaped, a backslash too, is not looked at again.
            None => rest = rest.get(1..).unwrap_or(""),
        }
    }
    None
}

/// Text none of the versions holds.
fn mark(texts: &[&str]) -> String {
    let mut mark = String::from("scry-conflict-");
    while texts.iter().any(|text| text.contains(&mark)) {
        mark.push('-');
    }
    mark
}

/// The notebook as Jupyter writes it, in `style`.
fn write(value: &Value, style: &Style, numbers: &Numbers) -> String {
    style.finished(style.json(value, numbers))
}

/// The numbers of the JSON texts read, as they are written there. A
/// number read as a float and written back can be another one: a float of
/// 17 digits a unit off, an integer above 64 bits as a float, `1e-05` as
/// `1e-5`. So each number is read as its place in this table instead, and
/// written back as its own text: a number nobody touched is never changed.
/// Values read with one table are compared and written with that table.
#[derive(Debug, Clone, Default)]
struct Numbers {
    texts: Vec<String>,
    places: HashMap<String, u64>,
}

impl Numbers {
    /// `text` as a value whose numbers are places in the table.
    fn read(&mut self, text: &str) -> Result<Value, serde_json::Error> {
        // Checked as it is first: the numbers' own syntax, and an error
        // that tells where in the text.
        serde_json::from_str::<serde::de::IgnoredAny>(text)?;
        let mut placed = String::with_capacity(text.len());
        let mut rest = text;
        while let Some(at) = rest.find(|c: char| c == '"' || c == '-' || c.is_ascii_digit()) {
            placed.push_str(&rest[..at]);
            rest = &rest[at..];
            if let Some(string) = rest.strip_prefix('"') {
                // A string is passed as it is, to the quote that closes it.
                let mut escaped = false;
                let close = string.find(|c: char| {
                    let closes = c == '"' && !escaped;
                    escaped = c == '\\' && !escaped;
                    closes
                });
                let end = close.map_or(rest.len(), |close| close + 2);
                placed.push_str(&rest[..end]);
                rest = &rest[end..];
            } else {
                let end = rest
                    .find(|c: char| !matches!(c, '0'..='9' | '-' | '+' | '.' | 'e' | 'E'))
                    .unwrap_or(rest.len());
                placed.push_str(&self.place(&rest[..end]).to_string());
                rest = &rest[end..];
            }
        }
        placed.push_str(rest);
        serde_json::from_str(&placed)
    }

    fn place(&mut self, number: &str) -> u64 {
        if let Some(place) = self.places.get(number) {
            return *place;
        }
        let place = self.texts.len() as u64;
        self.texts.push(number.to_string());
        self.places.insert(number.to_string(), place);
        place
    }

    /// The value of a number written as `number`.
    fn value(&mut self, number: &str) -> Value {
        Value::from(self.place(number))
    }

    /// A number as it was written.
    fn text(&self, place: u64) -> Option<&str> {
        self.texts
            .get(usize::try_from(place).ok()?)
            .map(String::as_str)
    }

    /// A whole number's value.
    fn whole(&self, value: Option<&Value>) -> Option<u64> {
        self.text(value?.as_u64()?)?.parse().ok()
    }

    /// `value` as JSON on one line.
    fn json(&self, value: &Value) -> String {
        let mut bytes = Vec::new();
        let mut serializer = serde_json::Serializer::with_formatter(&mut bytes, OneLine(self));
        // Writing JSON values to memory does not fail.
        let _ = value.serialize(&mut serializer);
        String::from_utf8(bytes).unwrap_or_default()
    }

    /// Writes the number at `place`; a number that was not read from a
    /// text (in the tests) is itself.
    fn write<W: ?Sized + io::Write>(&self, writer: &mut W, place: u64) -> io::Result<()> {
        match self.text(place) {
            Some(text) => writer.write_all(text.as_bytes()),
            None => write!(writer, "{place}"),
        }
    }
}

/// JSON on one line, with the numbers of a table.
struct OneLine<'a>(&'a Numbers);

impl serde_json::ser::Formatter for OneLine<'_> {
    fn write_u64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: u64) -> io::Result<()> {
        self.0.write(writer, value)
    }
}

/// Indented JSON as Python writes it, with the numbers of a table.
struct Jupyter<'a> {
    pretty: PrettyFormatter<'a>,
    ascii: bool,
    numbers: &'a Numbers,
}

impl serde_json::ser::Formatter for Jupyter<'_> {
    fn write_u64<W: ?Sized + io::Write>(&mut self, writer: &mut W, value: u64) -> io::Result<()> {
        self.numbers.write(writer, value)
    }

    fn write_string_fragment<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        fragment: &str,
    ) -> io::Result<()> {
        if !self.ascii || fragment.is_ascii() {
            return writer.write_all(fragment.as_bytes());
        }
        let mut units = [0u16; 2];
        for character in fragment.chars() {
            if character.is_ascii() {
                writer.write_all(&[character as u8])?;
                continue;
            }
            for unit in character.encode_utf16(&mut units) {
                write!(writer, "\\u{unit:04x}")?;
            }
        }
        Ok(())
    }

    fn begin_array<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.begin_array(writer)
    }

    fn end_array<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.end_array(writer)
    }

    fn begin_array_value<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.pretty.begin_array_value(writer, first)
    }

    fn end_array_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.end_array_value(writer)
    }

    fn begin_object<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.begin_object(writer)
    }

    fn end_object<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.end_object(writer)
    }

    fn begin_object_key<W: ?Sized + io::Write>(
        &mut self,
        writer: &mut W,
        first: bool,
    ) -> io::Result<()> {
        self.pretty.begin_object_key(writer, first)
    }

    fn begin_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.begin_object_value(writer)
    }

    fn end_object_value<W: ?Sized + io::Write>(&mut self, writer: &mut W) -> io::Result<()> {
        self.pretty.end_object_value(writer)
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
            &jupyter(),
            &Numbers::default(),
        )
    }

    /// Jupyter's own style: one space, a final line break.
    fn jupyter() -> Style {
        Style {
            indent: String::from(" "),
            crlf: false,
            ascii: false,
            final_break: true,
        }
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
            write(&root, &jupyter(), &Numbers::default())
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
        assert_eq!(merge.ran[0].theirs.execution_count, "9");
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
            write(&root, &jupyter(), &Numbers::default())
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
        let mut numbers = Numbers::default();
        let value = numbers.read(text).unwrap();
        assert_eq!(write(&value, &jupyter(), &numbers), text);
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

    /// `git merge-file --zdiff3`, as the session gives it to `merge`.
    fn by_lines(base: &str, ours: &str, theirs: &str) -> Result<String, String> {
        let folder = tempfile::tempdir().unwrap();
        let file = |name: &str, text: &str| {
            let path = folder.path().join(name);
            std::fs::write(&path, text).unwrap();
            path
        };
        let files = [
            file("ours", ours),
            file("base", base),
            file("theirs", theirs),
        ];
        let output = std::process::Command::new("git")
            .args(["merge-file", "--stdout", "--zdiff3"])
            .args(["-L", "ours", "-L", "base", "-L", "theirs"])
            .args(&files)
            .env("GIT_CONFIG_GLOBAL", folder.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .unwrap();
        Ok(String::from_utf8(output.stdout).unwrap())
    }

    /// `text` in the format before 4.5: no cell has an id.
    fn without_ids(text: &str) -> String {
        let mut root: Value = serde_json::from_str(text).unwrap();
        root["nbformat_minor"] = json!(4);
        for cell in root["cells"].as_array_mut().unwrap() {
            cell.as_object_mut().unwrap().shift_remove("id");
        }
        write(&root, &Style::of(text), &Numbers::default())
    }

    fn sources(text: &str) -> Vec<(String, String)> {
        cells(text)
            .iter()
            .map(|cell| {
                (
                    cell["id"].as_str().unwrap_or("").to_string(),
                    text_of(cell.get("source")),
                )
            })
            .collect()
    }

    fn pair(id: &str, source: &str) -> (String, String) {
        (id.to_string(), source.to_string())
    }

    /// A cell nobody touched keeps its numbers digit for digit: a float
    /// of 17 digits, an integer above 64 bits, and forms Python does not
    /// write.
    #[test]
    fn numbers_nobody_touched_are_written_back_digit_for_digit() {
        let numbers = "0.0009221885624698875,\n      393.35362306983956,\n      \
                       9.200864349327219,\n      123456789012345678901234567890,\n      \
                       1E5,\n      1.50,\n      -0.0,\n      1e-05";
        let with = |source: &str| {
            notebook(&[("a", "load()", Some(1), "NUMBERS"), ("b", source, None, "")])
                .replace("\"NUMBERS\"", numbers)
        };
        let (base, ours, theirs) = (with("x = 1"), with("x = 2"), with("x = 3"));
        assert!(ours.contains(numbers));
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert_eq!(merge.conflicts.len(), 1);
        assert!(merge.text.contains(numbers), "{}", merge.text);
        // And through the view, once the cell left is resolved.
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert_eq!(view.file(&["x = 2\n"]).unwrap(), ours);
    }

    mod written_back {
        use super::*;
        use proptest::prelude::*;

        fn number() -> impl Strategy<Value = String> {
            prop_oneof![
                any::<f64>()
                    .prop_filter("finite", |value| value.is_finite())
                    .prop_map(|value| format!("{value:?}")),
                any::<f64>()
                    .prop_filter("finite", |value| value.is_finite())
                    .prop_map(|value| format!("{value:e}")),
                any::<i64>().prop_map(|value| value.to_string()),
                "[1-9][0-9]{20,40}",
                "-?(0|[1-9][0-9]{0,2})\\.[0-9]{1,20}",
                "[1-9](\\.[0-9]{1,5})?[eE][+-]?[0-9]{1,3}",
            ]
        }

        proptest! {
            #![proptest_config(ProptestConfig::with_cases(256))]

            /// A notebook merged with itself is itself, byte for byte.
            #[test]
            fn a_notebook_merged_with_itself_is_unchanged(
                numbers in proptest::collection::vec(number(), 1..8),
                sources in proptest::collection::vec("[ -~é\u{1F600}\n]{0,40}", 0..6),
                final_break in any::<bool>(),
            ) {
                let cells: Vec<(String, &str)> = sources
                    .iter()
                    .enumerate()
                    .map(|(index, source)| (format!("c{index}"), source.as_str()))
                    .collect();
                let cells: Vec<(&str, &str, Option<u32>, &str)> = cells
                    .iter()
                    .map(|(id, source)| (id.as_str(), *source, Some(3), "NUMBERS"))
                    .collect();
                let mut text = notebook(&cells)
                    .replace("\"NUMBERS\"", &numbers.join(",\n      "));
                if !final_break {
                    text.pop();
                }
                let merge = merge(&text, &text, &text, Outputs::Ours, 7, &mut whole).unwrap();
                prop_assert!(merge.conflicts.is_empty());
                prop_assert_eq!(merge.text, text);
            }
        }
    }

    /// A cell whose id the other version has is that cell there, however
    /// alike another cell's source is.
    #[test]
    fn a_cell_is_paired_by_its_id_before_its_source() {
        let base = notebook(&[("a", "import x", None, ""), ("b", "plot()", None, "")]);
        let ours = notebook(&[
            ("a", "import x", None, ""),
            ("n", "plot()", None, ""),
            ("b", "plot()\nsave()", None, ""),
        ]);
        let theirs = notebook(&[("a", "import x", None, ""), ("b", "plot(x)", Some(4), "4")]);
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        // `whole` conflicts on b, which both changed; n is ours' new cell.
        assert_eq!(merge.conflicts.len(), 1);
        assert_eq!(merge.conflicts[0].cell, 3);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        let file = view.file(&["plot(x)\nsave()\n"]).unwrap();
        assert_eq!(
            sources(&file),
            [
                pair("a", "import x"),
                pair("n", "plot()"),
                pair("b", "plot(x)\nsave()")
            ]
        );
        assert_eq!(cells(&file)[1]["outputs"], json!([]));
    }

    /// Without ids, a cell each side rewrote at one place is one cell
    /// in conflict, not two cells kept.
    #[test]
    fn a_cell_both_sides_rewrote_without_ids_is_one_cell_in_conflict() {
        let with = |first: &str| {
            without_ids(&notebook(&[
                (".", first, None, ""),
                (".", "plot(x)", None, ""),
            ]))
        };
        let merge = merged(
            &with("x = 1"),
            &with("x = 2"),
            &with("x = 3"),
            Outputs::Ours,
        );
        assert_eq!(merge.cells, 2);
        assert_eq!(merge.conflicts.len(), 1);
        assert_eq!(merge.conflicts[0].cell, 1);
        assert_eq!(merge.settled.kept_both, 0);
        // One side alone rewrote it: its text, once.
        let merge = merged(
            &with("x = 1"),
            &with("x = 2"),
            &with("x = 1"),
            Outputs::Ours,
        );
        assert_eq!(
            sources(&merge.text),
            [pair("", "x = 2"), pair("", "plot(x)")]
        );
        // With ids, a cell replaced by a new one is deleted and added.
        let ids =
            |id: &str, first: &str| notebook(&[(id, first, None, ""), ("p", "plot(x)", None, "")]);
        let merge = merged(
            &ids("a", "x = 1"),
            &ids("n", "x = 2"),
            &ids("a", "x = 3"),
            Outputs::Ours,
        );
        assert!(merge.conflicts.is_empty());
        assert_eq!(
            sources(&merge.text),
            [pair("a", "x = 3"), pair("n", "x = 2"), pair("p", "plot(x)")]
        );
    }

    /// A cell one side moved and the other edited is there once, where
    /// it was moved to, with the edit.
    #[test]
    fn a_cell_moved_by_one_side_and_edited_by_the_other_is_not_doubled() {
        let a = "load()\nclean()\nshow()";
        let base = notebook(&[
            ("a", a, None, ""),
            ("b", "b = 1", None, ""),
            ("c", "c = 1", None, ""),
        ]);
        let moved = notebook(&[
            ("b", "b = 1", None, ""),
            ("c", "c = 1", None, ""),
            ("a", a, None, ""),
        ]);
        let edited = notebook(&[
            ("a", "load()\nclean()\nshow(5)", Some(2), "5"),
            ("b", "b = 1", None, ""),
            ("c", "c = 1", None, ""),
        ]);
        let expected = [
            pair("b", "b = 1"),
            pair("c", "c = 1"),
            pair("a", "load()\nclean()\nshow(5)"),
        ];
        let merge = merged(&base, &moved, &edited, Outputs::Ours);
        assert!(merge.conflicts.is_empty());
        assert_eq!(sources(&merge.text), expected);
        assert_eq!(cells(&merge.text)[2]["execution_count"], 2);
        let merge = merged(&base, &edited, &moved, Outputs::Ours);
        assert_eq!(sources(&merge.text), expected);

        // Moved by both to other places: once, where ours has it.
        let theirs = notebook(&[
            ("b", "b = 1", None, ""),
            ("a", a, None, ""),
            ("c", "c = 1", None, ""),
        ]);
        let merge = merged(&base, &moved, &theirs, Outputs::Ours);
        assert_eq!(
            sources(&merge.text),
            [pair("b", "b = 1"), pair("c", "c = 1"), pair("a", a)]
        );
        // Moved by one, deleted by the other: kept, and counted.
        let deleted = notebook(&[("b", "b = 1", None, ""), ("c", "c = 1", None, "")]);
        for (ours, theirs) in [(&moved, &deleted), (&deleted, &moved)] {
            let merge = merged(&base, ours, theirs, Outputs::Ours);
            assert_eq!(sources(&merge.text), sources(&moved));
            assert_eq!(merge.settled.kept_changed, 1);
        }
    }

    /// A conflicted cell resolved with another source than a side's has
    /// neither side's outputs, whatever the file held for it.
    #[test]
    fn a_cell_resolved_as_both_sides_has_no_outputs() {
        let ours = notebook(&[("a", "MARK\nprint(x)", Some(7), "theirs ran")]);
        let text = ours.replace(
            "    \"MARK\\n\",\n",
            "<<<<<<< ours\n    \"x = 2\\n\",\n||||||| base\n    \"x = 1\\n\",\n=======\n    \"x = 3\\n\",\n>>>>>>> theirs\n",
        );
        assert_ne!(text, ours);
        let view = View::of(&text, &conflict::parse(&text).unwrap(), 7).unwrap();
        // Not as `merge` writes a conflicted source, which `viewed` has.
        assert!(!view.in_cells());
        assert!(viewed().1.in_cells());
        let cell = cells(&view.file(&["x = 2\nx = 3\n"]).unwrap())[0].clone();
        assert_eq!(cell["source"], json!(["x = 2\n", "x = 3\n", "print(x)"]));
        assert_eq!(cell["outputs"], json!([]));
        assert_eq!(cell["execution_count"], Value::Null);
    }

    /// Lines each side changed in one cell are merged by `git merge-file`,
    /// and the cell is to run again.
    #[test]
    fn a_source_both_sides_changed_on_other_lines_is_merged() {
        let source = |first: &str, last: &str| format!("{first}\nb = 2\nc = 3\nd = 4\n{last}");
        let base = notebook(&[("a", &source("a = 1", "e = 5"), Some(1), "1")]);
        let ours = notebook(&[("a", &source("a = 10", "e = 5"), Some(2), "2")]);
        let theirs = notebook(&[("a", &source("a = 1", "e = 50"), Some(3), "3")]);
        let merge = merge(&base, &ours, &theirs, Outputs::Ours, 7, &mut by_lines).unwrap();
        assert!(merge.conflicts.is_empty());
        assert_eq!(merge.settled.sources, 1);
        assert_eq!(merge.settled.cleared, 1);
        let cell = cells(&merge.text)[0].clone();
        assert_eq!(text_of(cell.get("source")), source("a = 10", "e = 50"));
        assert_eq!(cell["outputs"], json!([]));
        assert_eq!(cell["execution_count"], Value::Null);
        // The same line: left to the editor, with the lines around it.
        let theirs = notebook(&[("a", &source("a = 100", "e = 5"), Some(3), "3")]);
        let merge = super::merge(&base, &ours, &theirs, Outputs::Ours, 7, &mut by_lines).unwrap();
        assert_eq!(merge.conflicts.len(), 1);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert_eq!(view.side(0, false), Some("a = 100\n"));
    }

    /// What the format allows besides Jupyter's usual file: no ids, a
    /// source in one string, raw cells, attachments.
    #[test]
    fn older_and_rarer_forms_of_a_notebook_are_merged() {
        let with = |title: &str, code: &str, image: &str| {
            format!(
                "{{\n \"cells\": [\n  {{\n   \"attachments\": {{\n    \"a.png\": {{\n     \"image/png\": \"{image}\"\n    }}\n   }},\n   \"cell_type\": \"markdown\",\n   \"metadata\": {{}},\n   \"source\": \"{title}\"\n  }},\n  {{\n   \"cell_type\": \"raw\",\n   \"metadata\": {{}},\n   \"source\": [\n    \"---\\n\",\n    \"title: x\"\n   ]\n  }},\n  {{\n   \"cell_type\": \"code\",\n   \"execution_count\": null,\n   \"metadata\": {{}},\n   \"outputs\": [],\n   \"source\": \"{code}\"\n  }}\n ],\n \"metadata\": {{}},\n \"nbformat\": 4,\n \"nbformat_minor\": 2\n}}\n"
            )
        };
        let base = with("# Title\\nText", "x = 1", "AAAA");
        let ours = with("# Title\\nText", "x = 1", "BBBB");
        let theirs = with("# Title\\nText", "x = 2\\ny = 3", "AAAA");
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert!(merge.conflicts.is_empty());
        // Ours' image, theirs' code, in the forms they were written in.
        assert_eq!(merge.text, with("# Title\\nText", "x = 2\\ny = 3", "BBBB"));
        assert!(!merge.text.contains("\"id\""));
        // A source in one string left in conflict is resolved like another.
        let ours = with("# Title\\nText", "x = 5", "AAAA");
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        assert_eq!(merge.conflicts.len(), 1);
        assert_eq!(merge.conflicts[0].kind, "code");
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert!(
            view.text()
                .contains("# %% Cell 2 [raw]\n# ---\n# title: x\n")
        );
        let file = view.file(&["x = 5\n"]).unwrap();
        assert_eq!(cells(&file)[2]["source"], json!(["x = 5"]));
        assert_eq!(cells(&file)[0]["source"], json!("# Title\nText"));
        assert!(
            view.text()
                .starts_with("# %% Cell 1 [markdown]\n# # Title\n# Text\n")
        );
    }

    /// The file is written as ours is: its line ends, and its characters
    /// outside ASCII escaped when ours escapes them.
    #[test]
    fn line_ends_and_escapes_are_kept_as_ours_has_them() {
        let with = |second: &str| {
            notebook(&[("a", "print('é😀')", Some(1), "é"), ("b", second, None, "")])
        };
        let (base, ours, theirs) = (with("x = 1"), with("x = 2"), with("y = 'è'"));
        assert!(ours.contains("\"print('é😀')\""));
        let crlf = |text: &str| text.replace('\n', "\r\n");
        let merge = merged(&crlf(&base), &crlf(&ours), &crlf(&base), Outputs::Ours);
        assert_eq!(merge.text, crlf(&ours));
        let merge = merged(&crlf(&base), &crlf(&ours), &crlf(&theirs), Outputs::Ours);
        assert_eq!(merge.conflicts.len(), 1);
        assert!(!merge.text.replace("\r\n", "").contains('\n'));
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert_eq!(view.file(&["x = 2\n"]).unwrap(), crlf(&ours));
        assert_eq!(
            finish(&crlf(&ours.replace("\"x = 2\"", "\"x = 2\\n\",\n    \"\""))),
            Some(crlf(&ours))
        );

        let escaped = |text: &str| {
            text.replace('é', "\\u00e9")
                .replace('è', "\\u00e8")
                .replace('😀', "\\ud83d\\ude00")
        };
        assert!(escaped(&ours).contains("\"print('\\u00e9\\ud83d\\ude00')\""));
        let merge = merged(
            &escaped(&base),
            &escaped(&ours),
            &escaped(&base),
            Outputs::Ours,
        );
        assert_eq!(merge.text, escaped(&ours));
        // Theirs' new text is escaped as ours escapes its own.
        let merge = merged(&escaped(&base), &escaped(&base), &theirs, Outputs::Ours);
        assert_eq!(merge.text, escaped(&theirs));
        // A backslash before a `u` is not an escape.
        let plain = with("'\\\\u00e9'");
        assert_eq!(
            merged(&plain, &plain, &theirs, Outputs::Ours).text,
            theirs.replace("x = 1", "y = 'è'")
        );
    }

    /// A version the index does not have is told as such, not as bad JSON.
    #[test]
    fn a_notebook_one_side_deleted_is_refused_with_its_reason() {
        let good = notebook(&[]);
        assert_eq!(
            merge(&good, "", &good, Outputs::Ours, 7, &mut whole).unwrap_err(),
            "ours has no notebook: that side deleted the file"
        );
        assert_eq!(
            merge(&good, &good, " \n", Outputs::Ours, 7, &mut whole).unwrap_err(),
            "theirs has no notebook: that side deleted the file"
        );
    }

    /// A markdown line typed without the view's comment sign is kept
    /// whole, a heading too.
    #[test]
    fn a_heading_typed_without_the_comment_sign_keeps_its_signs() {
        let (_, view) = viewed();
        let file = view
            .file(&["## Section\n#\n# Kept\n#Tag\n", "x = 2\nprint(x)\n"])
            .unwrap();
        assert_eq!(
            cells(&file)[0]["source"],
            json!(["## Section\n", "\n", "Kept\n", "#Tag"])
        );
    }

    /// A cell resolved by hand in the file, its markers taken off, ends
    /// as Jupyter writes it when the others are saved.
    #[test]
    fn a_cell_resolved_by_hand_loses_the_empty_string_left_at_its_end() {
        let (merge, _) = viewed();
        // The first conflict as ours, in the file itself.
        let (mut text, mut part, mut done) = (String::new(), 0, false);
        for line in merge.text.split_inclusive('\n') {
            match part {
                0 if !done && line.starts_with("<<<<<<<") => part = 1,
                1 if line.starts_with("|||||||") => part = 2,
                2 if line.starts_with(">>>>>>>") => (part, done) = (0, true),
                2 => {}
                _ => text.push_str(line),
            }
        }
        let view = View::of(&text, &conflict::parse(&text).unwrap(), 7).unwrap();
        let file = view.file(&["x = 2\nprint(x)\n"]).unwrap();
        assert_eq!(
            cells(&file)[0]["source"],
            json!(["# Our study\n", "\n", "Notes"])
        );
    }

    /// Found by fuzzing: an id used twice, in a cell whose type is its
    /// last key, was given again at a place past the cell's end.
    #[test]
    fn an_id_used_twice_is_given_again_wherever_the_cell_s_type_is() {
        let text = "{\n \"cells\": [\n  {\n   \"id\": \"a\",\n   \"source\": [],\n   \"cell_type\": \"markdown\"\n  },\n  {\n   \"id\": \"a\",\n   \"source\": [],\n   \"cell_type\": \"markdown\"\n  }\n ],\n \"nbformat\": 4,\n \"nbformat_minor\": 5\n}\n";
        let merge = merged(text, text, text, Outputs::Ours);
        let cells = cells(&merge.text);
        assert_eq!(cells[0]["id"], "a");
        assert_ne!(cells[1]["id"], "a");
        // The key stays where the cell has it.
        assert!(merge.text.contains(&format!(
            "  {{\n   \"id\": {},\n   \"source\": [],\n   \"cell_type\": \"markdown\"\n  }}\n ]",
            cells[1]["id"]
        )));
    }

    /// Cells rewritten where they were are paired by their place, further
    /// down the notebook too, and when one version alone has ids.
    #[test]
    fn cells_rewritten_in_place_are_paired_wherever_they_are() {
        let with = |second: &str, third: &str| {
            notebook(&[
                ("k", "keep = 1", None, ""),
                (".", second, None, ""),
                (".", third, None, ""),
                ("z", "end = 1", None, ""),
            ])
        };
        let base = without_ids(&with("a = 1", "b = 1"));
        // Ours has ids, as a newer Jupyter gives them; theirs has none.
        let ours = with("first()", "second()")
            .replacen("\".\"", "\"x\"", 1)
            .replacen("\".\"", "\"y\"", 1);
        let theirs = without_ids(&with("a = 1", "b = 2"));
        let merge = merged(&base, &ours, &theirs, Outputs::Ours);
        // The second is ours' rewrite; the third both changed.
        assert_eq!(merge.cells, 4);
        assert_eq!(merge.conflicts.len(), 1);
        assert_eq!(merge.conflicts[0].cell, 3);
        assert_eq!(merge.conflicts[0].preview, "second()");
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert_eq!(
            sources(&view.file(&["b = 2\n"]).unwrap()),
            [
                pair("k", "keep = 1"),
                pair("x", "first()"),
                pair("y", "b = 2"),
                pair("z", "end = 1")
            ]
        );
        // Another count of cells on each side: deleted and added.
        let fewer = without_ids(&notebook(&[
            ("k", "keep = 1", None, ""),
            (".", "other()", None, ""),
            ("z", "end = 1", None, ""),
        ]));
        let merge = merged(&base, &fewer, &base, Outputs::Ours);
        assert_eq!(
            sources(&merge.text),
            [
                pair("", "keep = 1"),
                pair("", "other()"),
                pair("", "end = 1")
            ]
        );
    }

    /// The longest run of pairs, the common start and end taken first
    /// without comparing the rest with them.
    #[test]
    fn pairs_are_found_from_both_ends() {
        let same = |a: &u32, b: &u32| a == b;
        assert_eq!(align_by(&[1], &[1, 1], same), [(0, 0)]);
        assert_eq!(align_by(&[1, 1], &[1], same), [(0, 0)]);
        assert_eq!(align_by(&[1, 2, 3], &[1, 9, 3], same), [(0, 0), (2, 2)]);
        assert_eq!(
            align_by(&[1, 2, 3, 4], &[2, 9, 3, 4], same),
            [(1, 0), (2, 2), (3, 3)]
        );
        assert_eq!(align_by::<u32>(&[], &[1], same), []);

        let long: Vec<u32> = (0..1000).collect();
        let mut changed = long.clone();
        changed[500] = 5000;
        let compared = std::cell::Cell::new(0);
        let pairs = align_by(&long, &changed, |a, b| {
            compared.set(compared.get() + 1);
            a == b
        });
        assert_eq!(pairs.len(), 999);
        // Each cell once from its end, and the one in the middle.
        assert!(compared.get() <= 1003, "{}", compared.get());
    }

    /// The file's own indentation is kept, spaces or tabs.
    #[test]
    fn the_indentation_is_ours() {
        let one = notebook(&[("a", "x = 1", None, "")]);
        for indent in ["  ", "\t"] {
            let text: String = one
                .lines()
                .map(|line| {
                    let depth = line.len() - line.trim_start().len();
                    format!("{}{}\n", indent.repeat(depth), line.trim_start())
                })
                .collect();
            assert_ne!(text, one);
            assert_eq!(merged(&text, &text, &text, Outputs::Ours).text, text);
        }
    }

    /// Many cells are aligned without comparing each with each.
    #[test]
    fn a_long_notebook_with_one_cell_changed_is_merged_quickly() {
        let sources: Vec<String> = (0..3000)
            .map(|index| format!("x{index} = {index}"))
            .collect();
        let with = |changed: &str| {
            let cells: Vec<(&str, &str, Option<u32>, &str)> = sources
                .iter()
                .enumerate()
                .map(|(index, source)| {
                    (
                        ".",
                        if index == 1500 {
                            changed
                        } else {
                            source.as_str()
                        },
                        None,
                        "",
                    )
                })
                .collect();
            without_ids(&notebook(&cells))
        };
        let started = std::time::Instant::now();
        let merge = merged(&with("a"), &with("b"), &with("a"), Outputs::Ours);
        assert_eq!(merge.cells, 3000);
        assert!(started.elapsed() < std::time::Duration::from_secs(5));
    }

    /// `text` with the type of its first cell changed to `kind`, without
    /// what only a code cell has.
    fn with_first_kind(text: &str, kind: &str) -> String {
        let mut root: Value = serde_json::from_str(text).unwrap();
        let cell = root["cells"][0].as_object_mut().unwrap();
        cell.insert(String::from("cell_type"), Value::from(kind));
        if kind != "code" {
            cell.shift_remove("outputs");
            cell.shift_remove("execution_count");
        }
        write(&root, &Style::of(text), &Numbers::default())
    }

    /// A cell whose type one side changed has that type, whichever side
    /// changed it.
    #[test]
    fn a_cell_s_type_changed_by_one_side_is_kept() {
        let base = notebook(&[("a", "Title", None, "")]);
        let markdown = with_first_kind(&base, "markdown");
        for (ours, theirs) in [(&markdown, &base), (&base, &markdown)] {
            let merge = merged(&base, ours, theirs, Outputs::Ours);
            let cell = &cells(&merge.text)[0];
            assert_eq!(cell["cell_type"], "markdown");
            assert_eq!(cell.get("outputs"), None);
        }
    }

    /// A code cell's resolution is its source as typed: a comment line
    /// keeps its sign, unlike a markdown line shown with it.
    #[test]
    fn a_code_cell_s_comment_lines_are_kept_as_typed() {
        let (_, view) = viewed();
        let file = view
            .file(&["# # Their study\n", "# load\nx = 4\n"])
            .unwrap();
        assert_eq!(cells(&file)[0]["source"], json!(["# Their study"]));
        assert_eq!(cells(&file)[2]["source"], json!(["# load\n", "x = 4"]));
    }

    /// Without ids, each conflicted cell resolved as one side has it gets
    /// that side's run back, the second one too.
    #[test]
    fn cells_without_ids_each_get_their_own_side_s_run_back() {
        let with = |x: &str, y: &str, counts: (u32, u32)| {
            without_ids(&notebook(&[
                (".", &format!("x = {x}\nprint(x)"), Some(counts.0), x),
                (".", &format!("y = {y}\nprint(y)"), Some(counts.1), y),
            ]))
        };
        let merge = merged(
            &with("1", "1", (1, 2)),
            &with("2", "2", (5, 6)),
            &with("3", "3", (9, 10)),
            Outputs::Ours,
        );
        assert_eq!(merge.conflicts.len(), 2);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7)
            .unwrap()
            .with_ran(merge.ran.clone());
        let file = view
            .file(&["x = 2\nprint(x)\n", "y = 3\nprint(y)\n"])
            .unwrap();
        assert_eq!(cells(&file)[0]["execution_count"], 5);
        assert_eq!(cells(&file)[1]["execution_count"], 10);
    }

    /// A notebook in a language whose comments start with `//` is shown
    /// with that sign.
    #[test]
    fn a_notebook_is_shown_with_its_language_s_comment_sign() {
        let with = |x: &str| {
            notebook(&[("a", &format!("x = {x}"), None, "")])
                .replace("\"python\"", "\"javascript\"")
        };
        let merge = merged(&with("1"), &with("2"), &with("3"), Outputs::Ours);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7).unwrap();
        assert_eq!(view.language(), Some("javascript"));
        assert!(view.text().starts_with("// %% Cell 1\n"), "{}", view.text());
    }

    /// A code cell merged line by line without a conflict leaves the run
    /// of a cell in conflict before it as it was.
    #[test]
    fn a_cell_merged_by_lines_keeps_the_run_of_the_conflict_before_it() {
        let lines = |first: &str, last: &str| format!("{first}\nb = 2\nc = 3\nd = 4\n{last}");
        let with = |x: &str, first: &str, last: &str, count: u32| {
            notebook(&[
                ("a", &format!("x = {x}\nprint(x)"), Some(count), x),
                ("b", &lines(first, last), Some(count), x),
            ])
        };
        let base = with("1", "a = 1", "e = 5", 1);
        let ours = with("2", "a = 10", "e = 5", 5);
        let theirs = with("3", "a = 1", "e = 50", 9);
        let merge = merge(&base, &ours, &theirs, Outputs::Ours, 7, &mut by_lines).unwrap();
        assert_eq!(merge.conflicts.len(), 1);
        assert_eq!(merge.settled.sources, 1);
        let view = View::of(&merge.text, &conflict::parse(&merge.text).unwrap(), 7)
            .unwrap()
            .with_ran(merge.ran.clone());
        // Only the line both changed is left: resolved as theirs has it.
        let file = view.file(&["x = 3\n"]).unwrap();
        assert_eq!(cells(&file)[0]["execution_count"], 9);
        assert_eq!(cells(&file)[1]["execution_count"], Value::Null);
    }

    /// A cell both sides ran to the same result is no choice to make: its
    /// outputs are kept, even when the merge clears the others.
    #[test]
    fn a_cell_both_sides_ran_alike_keeps_its_outputs() {
        let base = notebook(&[("a", "x = 1", Some(1), "1")]);
        let ran = notebook(&[("a", "x = 1", Some(2), "1")]);
        let merge = merged(&base, &ran, &ran, Outputs::Clear);
        assert_eq!(merge.settled, Settled::default());
        assert_eq!(cells(&merge.text)[0]["execution_count"], 2);
    }

    /// A cell whose source is merged from both sides counts as cleared
    /// when a side had run it, with outputs or only a count, and not when
    /// neither had.
    #[test]
    fn a_merged_cell_counts_as_cleared_only_when_a_side_ran_it() {
        let source = |first: &str, last: &str| format!("{first}\nb = 2\nc = 3\nd = 4\n{last}");
        let base = notebook(&[("a", &source("a = 1", "e = 5"), None, "")]);
        let ours = |run: Option<u32>| notebook(&[("a", &source("a = 10", "e = 5"), run, "")]);
        let theirs = |run: Option<u32>, output: &str| {
            notebook(&[("a", &source("a = 1", "e = 50"), run, output)])
        };
        let cleared = |ours: &str, theirs: &str| {
            merge(&base, ours, theirs, Outputs::Ours, 7, &mut by_lines)
                .unwrap()
                .settled
                .cleared
        };
        assert_eq!(cleared(&ours(Some(2)), &theirs(None, "")), 1);
        assert_eq!(cleared(&ours(None), &theirs(Some(3), "3")), 1);
        assert_eq!(cleared(&ours(None), &theirs(None, "")), 0);
    }

    /// Without ids, a cell one side edited and added a cell after is
    /// still that cell, by its similar source: the other side's edit
    /// meets it there.
    #[test]
    fn a_cell_edited_with_another_added_after_it_is_paired_by_its_source() {
        let with = |cells: &[&str]| {
            let cells: Vec<(&str, &str, Option<u32>, &str)> = cells
                .iter()
                .map(|source| (".", *source, None, ""))
                .collect();
            without_ids(&notebook(&cells))
        };
        let merge = merged(
            &with(&["import x", "a = 1\nb = 2\nc = 3"]),
            &with(&["import x", "a = 1\nb = 2\nc = 30", "new()"]),
            &with(&["import x", "a = 10\nb = 2\nc = 3"]),
            Outputs::Ours,
        );
        assert_eq!(merge.cells, 3);
        assert_eq!(merge.conflicts.len(), 1);
        assert_eq!(merge.conflicts[0].cell, 2);
        assert_eq!(merge.settled.kept_changed, 0);
    }

    /// A metadata value one side changed, or both alike, is taken without
    /// counting a conflict.
    #[test]
    fn a_value_one_side_or_both_alike_changed_is_no_conflict() {
        let with = |version: &str| notebook(&[("a", "x = 1", None, "")]).replace("3.11.4", version);
        let (base, new) = (with("3.11.4"), with("3.12.1"));
        for (ours, theirs) in [(&new, &new), (&new, &base), (&base, &new)] {
            let merge = merged(&base, ours, theirs, Outputs::Ours);
            assert_eq!(merge.settled.metadata, 0);
            assert!(merge.text.contains("3.12.1"));
        }
    }

    /// A cell without an id in a notebook of the format 4.5 is given one,
    /// right after its type, where Jupyter writes it.
    #[test]
    fn a_cell_without_an_id_is_given_one_after_its_type() {
        let mut root: Value = serde_json::from_str(&notebook(&[("a", "x = 1", None, "")])).unwrap();
        root["cells"][0].as_object_mut().unwrap().shift_remove("id");
        let text = write(&root, &jupyter(), &Numbers::default());
        let merge = merged(&text, &text, &text, Outputs::Ours);
        let id = cells(&merge.text)[0]["id"].as_str().unwrap().to_string();
        assert!(!id.is_empty());
        assert!(
            merge.text.contains(&format!(
                "   \"cell_type\": \"code\",\n   \"id\": \"{id}\",\n"
            )),
            "{}",
            merge.text
        );
    }

    /// A markdown cell with git's own conflict in its source, a line after
    /// it, shows that line as the others, with one comment sign.
    #[test]
    fn a_markdown_line_after_git_s_conflict_is_shown_once_commented() {
        let text = with_first_kind(&notebook(&[("a", "MARK\nEnd", None, "")]), "markdown").replace(
            "    \"MARK\\n\",\n",
            "<<<<<<< ours\n    \"Ours\\n\",\n=======\n    \"Theirs\\n\",\n>>>>>>> theirs\n",
        );
        let view = View::of(&text, &conflict::parse(&text).unwrap(), 7).unwrap();
        assert!(!view.in_cells());
        assert_eq!(
            view.text(),
            "# %% Cell 1 [markdown]\n<<<<<<< ours\n# Ours\n=======\n# Theirs\n>>>>>>> theirs\n# End\n\n"
        );
    }

    mod aligned {
        use super::*;
        use proptest::prelude::*;

        /// The length of the longest common subsequence, the plain way.
        fn longest(a: &[u8], b: &[u8]) -> usize {
            let mut lengths = vec![vec![0; b.len() + 1]; a.len() + 1];
            for i in 0..a.len() {
                for j in 0..b.len() {
                    lengths[i + 1][j + 1] = if a[i] == b[j] {
                        lengths[i][j] + 1
                    } else {
                        lengths[i][j + 1].max(lengths[i + 1][j])
                    };
                }
            }
            lengths[a.len()][b.len()]
        }

        proptest! {
            /// The pairs are in order on both sides, of equal items, and as
            /// many as the longest run of them there is.
            #[test]
            fn the_pairs_are_a_longest_run_in_order(
                a in proptest::collection::vec(0u8..3, 0..10),
                b in proptest::collection::vec(0u8..3, 0..10),
            ) {
                let pairs = align_by(&a, &b, |x, y| x == y);
                for (i, j) in &pairs {
                    prop_assert_eq!(a[*i], b[*j]);
                }
                for window in pairs.windows(2) {
                    prop_assert!(window[0].0 < window[1].0 && window[0].1 < window[1].1);
                }
                prop_assert_eq!(pairs.len(), longest(&a, &b));
            }
        }
    }
}
