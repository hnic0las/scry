//! The agent's review of a branch: what the user asked an agent to read
//! ("Review with Claude" on a range of the review), and the findings it
//! proposed.
//!
//! A finding is a proposal: a file, lines, a severity and a text. Nothing
//! of it is the user's until they keep it, which makes it a private
//! comment ([`crate::comments`]); dismissed, it is remembered so the next
//! review is told to leave it out.
//!
//! One review of the agent is kept per branch review (`main...topic`),
//! in `<git dir>/scry/agent-review/`: a file the app writes (the ask,
//! what was kept and dismissed) and one the MCP server writes (the
//! answer). Nothing appears in `git status`.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::comments::Side;
use crate::diff::{LineKind, TextDiff, fnv};
use crate::records::{decoded, encoded};
use crate::store;

/// The most findings one review proposes: more is not read.
pub const MAX_FINDINGS: usize = 40;
/// Unchanged lines shown around each change of a file, each way.
pub const CONTEXT: usize = 8;
/// The most lines of one file's change the agent is shown.
pub const MAX_LISTED: usize = 1500;
/// The most lines of a file shown whole in one call: the rest is asked
/// for from the row the listing names.
pub const MAX_WHOLE: usize = 4000;
/// The most one listing holds, in bytes: what an agent's client takes in
/// one answer.
pub const MAX_LISTED_LENGTH: usize = 60_000;
/// The most characters of one line the agent is shown.
pub const MAX_LINE: usize = 500;
/// How long an ask for a review is printed to a watching session: as
/// long as the app waits for its answer. A session opened later does not
/// start the review of a range asked about long ago.
pub const PATIENCE: Duration = Duration::from_secs(30 * 60);
/// The most lines of one commit's message the agent is shown.
pub const MAX_MESSAGE_LINES: usize = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Severity {
    High,
    Medium,
    Low,
}

impl Severity {
    pub fn word(self) -> &'static str {
        match self {
            Severity::High => "high",
            Severity::Medium => "medium",
            Severity::Low => "low",
        }
    }

    pub fn named(word: &str) -> Option<Severity> {
        match word.trim().to_ascii_lowercase().as_str() {
            "high" => Some(Severity::High),
            "medium" => Some(Severity::Medium),
            "low" => Some(Severity::Low),
            _ => None,
        }
    }
}

/// What the user asked the agent to review.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewAsk {
    /// `R` and eight hexadecimal digits: never a conflict's id, nor an
    /// ask about lines.
    pub id: String,
    pub branch: String,
    pub base: String,
    /// The range in the window's words: "All changes", "Commit 2 of 7".
    pub range: String,
    /// The two commits the range compares.
    pub old: String,
    pub new: String,
    /// The branch's last commit and its merge base with the base, when
    /// asked: the review is about an earlier branch once one moved.
    pub tip: String,
    pub merge_base: String,
    /// Milliseconds since 1970.
    pub at: u64,
}

impl ReviewAsk {
    /// The ask `R1a2b3c4d` made now.
    pub fn id(review: &str, old: &str, new: &str, now: u64) -> String {
        let seed = format!("{review}\n{old}\n{new}\n{now}");
        format!("R{:08x}", fnv(seed.as_bytes()) as u32)
    }

    /// Asked [`PATIENCE`] before `now` (milliseconds since 1970) or
    /// earlier: no session is told of it any more.
    pub fn expired(&self, now: u64) -> bool {
        now.saturating_sub(self.at) >= PATIENCE.as_millis() as u64
    }
}

/// One thing the agent found.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// `F` and eight hexadecimal digits, from the file, the text of its
    /// lines and its own text: the same finding made again has the same
    /// id.
    pub id: String,
    pub path: String,
    pub side: Side,
    /// The lines it is about, from 1, in the range's last commit.
    pub first: usize,
    pub last: usize,
    /// Their text: what the finding follows.
    pub on: Vec<String>,
    pub severity: Severity,
    /// Markdown.
    pub text: String,
}

impl Finding {
    pub fn new(
        path: &str,
        side: Side,
        first: usize,
        on: Vec<String>,
        severity: Severity,
        text: &str,
    ) -> Finding {
        let text = text.trim().to_string();
        let seed = format!("{path}\n{}\n\n{text}", on.join("\n"));
        Finding {
            id: format!("F{:08x}", fnv(seed.as_bytes()) as u32),
            path: path.to_string(),
            side,
            first,
            last: first + on.len().max(1) - 1,
            on,
            severity,
            text,
        }
    }
}

/// The agent's answer, written by the MCP server. It says what it is
/// about, since the ask may be gone or made again when it is read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewAnswer {
    /// The ask it answers.
    pub id: String,
    /// The agent's name and version, as its MCP client gave them.
    pub by: String,
    /// Milliseconds since 1970.
    pub at: u64,
    pub range: String,
    pub tip: String,
    pub merge_base: String,
    /// With `failed`, why there is no review; else what the agent says
    /// of the whole change, which may be empty.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// In reading order: file, then line. One Scry does not understand
    /// is left out, and no other.
    #[serde(default, deserialize_with = "store::each")]
    pub findings: Vec<Finding>,
    /// The findings of earlier answers the user had neither kept nor
    /// dismissed when this one came: a new answer does not take them
    /// away. Filled by [`ReviewStore::give`].
    #[serde(
        default,
        skip_serializing_if = "Vec::is_empty",
        deserialize_with = "store::each"
    )]
    pub earlier: Vec<Finding>,
}

impl ReviewAnswer {
    /// Its findings, then those of earlier answers still shown.
    pub fn all(&self) -> impl Iterator<Item = &Finding> {
        self.findings.iter().chain(&self.earlier)
    }
}

/// What the app keeps of one branch review: the ask, and what the user
/// did with findings.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ask: Option<ReviewAsk>,
    /// The findings dismissed, by id: one found again in the same
    /// words stays dismissed.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub dismissed: BTreeSet<String>,
    /// What the dismissed findings said, for those the answer held when
    /// they were dismissed: the next review is told to leave them out,
    /// since the agent does not write the same words twice.
    #[serde(
        default,
        skip_serializing_if = "BTreeMap::is_empty",
        deserialize_with = "store::each_entry"
    )]
    pub declined: BTreeMap<String, Finding>,
    /// The findings kept, with the comment each became.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub kept: BTreeMap<String, String>,
}

/// Where a finding stands for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Pending,
    Dismissed,
    Kept,
}

impl Asked {
    pub fn state(&self, finding: &str) -> State {
        if self.kept.contains_key(finding) {
            State::Kept
        } else if self.dismissed.contains(finding) {
            State::Dismissed
        } else {
            State::Pending
        }
    }

    /// The ask waits: no answer to it came.
    pub fn waiting(&self, answer: Option<&ReviewAnswer>) -> Option<&ReviewAsk> {
        self.ask
            .as_ref()
            .filter(|ask| answer.is_none_or(|answer| answer.id != ask.id))
    }
}

/// The agent's reviews of one repository.
pub struct ReviewStore {
    folder: PathBuf,
}

impl ReviewStore {
    /// The store of the repository whose git folder is `git_dir`, kept
    /// in its common git folder: a review is the same from every
    /// worktree.
    pub fn new(git_dir: &Path) -> ReviewStore {
        ReviewStore {
            folder: store::shared(git_dir).join("scry").join("agent-review"),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// What the app keeps of `review` (`main...topic`).
    pub fn asked(&self, review: &str) -> Asked {
        read(&self.file("asks", review)).unwrap_or_default()
    }

    pub fn answer(&self, review: &str) -> Option<ReviewAnswer> {
        read(&self.file("answers", review))
    }

    /// Asks, in place of an earlier ask.
    pub fn ask(&self, review: &str, ask: ReviewAsk) -> io::Result<()> {
        self.change(review, |asked| asked.ask = Some(ask))
    }

    /// Takes the waiting ask back; an earlier answer stays.
    pub fn cancel(&self, review: &str) -> io::Result<()> {
        let answer = self.answer(review);
        self.change(review, |asked| {
            if asked.waiting(answer.as_ref()).is_some() {
                asked.ask = None;
            }
        })
    }

    pub fn dismiss(&self, review: &str, findings: &[String]) -> io::Result<()> {
        let answer = self.answer(review);
        self.change(review, |asked| {
            for id in findings {
                asked.dismissed.insert(id.clone());
                let said = answer
                    .iter()
                    .flat_map(ReviewAnswer::all)
                    .find(|finding| &finding.id == id);
                if let Some(said) = said {
                    asked.declined.insert(id.clone(), said.clone());
                }
            }
        })
    }

    pub fn restore(&self, review: &str, finding: &str) -> io::Result<()> {
        self.change(review, |asked| {
            asked.dismissed.remove(finding);
            asked.declined.remove(finding);
        })
    }

    /// The comment a finding was kept as is deleted: the finding is a
    /// proposal again.
    pub fn unkeep(&self, review: &str, comment: &str) -> io::Result<()> {
        if !self.asked(review).kept.values().any(|kept| kept == comment) {
            return Ok(());
        }
        self.change(review, |asked| asked.kept.retain(|_, kept| kept != comment))
    }

    /// The finding became the comment `comment`.
    pub fn keep(&self, review: &str, finding: &str, comment: &str) -> io::Result<()> {
        self.change(review, |asked| {
            asked.dismissed.remove(finding);
            asked.declined.remove(finding);
            asked.kept.insert(finding.to_string(), comment.to_string());
        })
    }

    /// Keeps the agent's answer in place of an earlier one, whose
    /// findings the user has neither kept nor dismissed stay with it:
    /// a new answer, or one saying the review failed, loses nothing the
    /// user has not read.
    pub fn give(&self, review: &str, answer: &ReviewAnswer) -> io::Result<()> {
        let asked = self.asked(review);
        store::update(
            &self.file("answers", review),
            |stored: &mut Option<ReviewAnswer>| {
                let mut answer = answer.clone();
                answer.earlier = stored
                    .iter()
                    .flat_map(ReviewAnswer::all)
                    .filter(|finding| asked.state(&finding.id) == State::Pending)
                    .filter(|earlier| answer.findings.iter().all(|new| new.id != earlier.id))
                    .cloned()
                    .collect();
                *stored = Some(answer);
            },
        )
    }

    /// The findings of the last answer, and of those before it, that the
    /// user has neither kept nor dismissed.
    pub fn pending(&self, review: &str) -> Vec<Finding> {
        let asked = self.asked(review);
        self.answer(review)
            .iter()
            .flat_map(ReviewAnswer::all)
            .filter(|finding| asked.state(&finding.id) == State::Pending)
            .cloned()
            .collect()
    }

    /// Every ask still waiting for its answer, with its review, oldest
    /// first.
    pub fn open_asks(&self) -> Vec<(String, ReviewAsk)> {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        let mut open: Vec<(String, ReviewAsk)> = entries
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                let review = decoded(name.strip_prefix("asks-")?.strip_suffix(".json")?)?;
                let answer = self.answer(&review);
                let ask = self.asked(&review).waiting(answer.as_ref())?.clone();
                Some((review, ask))
            })
            .collect();
        open.sort_by(|a, b| (a.1.at, &a.0).cmp(&(b.1.at, &b.0)));
        open
    }

    /// The waiting ask `id`, with its review.
    pub fn open_ask(&self, id: &str) -> Option<(String, ReviewAsk)> {
        self.open_asks().into_iter().find(|(_, ask)| ask.id == id)
    }

    /// A file that is there and cannot be read is left as it is: what
    /// the user dismissed and kept is not written over.
    fn change(&self, review: &str, change: impl FnOnce(&mut Asked)) -> io::Result<()> {
        store::update(&self.file("asks", review), change)
    }

    fn file(&self, kind: &str, review: &str) -> PathBuf {
        self.folder.join(format!("{kind}-{}.json", encoded(review)))
    }
}

fn read<T: for<'de> Deserialize<'de>>(file: &Path) -> Option<T> {
    store::read(file)
}

/// What of a file's change a listing shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shown {
    /// Every line of the file, not only the changes with [`CONTEXT`]
    /// lines around each.
    pub whole: bool,
    /// The side whose line numbers are shown: the one findings and
    /// comments name lines on.
    pub side: Side,
    /// The first row listed, from 1, as an earlier listing named it; 0
    /// is the start.
    pub from: usize,
}

/// One file's change, listed for the agent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listing {
    pub text: String,
    /// The rows not listed after the last one.
    pub left: usize,
    /// The row to ask for to read on, when some are left.
    pub next: Option<usize>,
}

/// The change of one file for the agent, one line per row: the line's
/// number on `shown.side`, then `+` for an added line, `-` for a removed
/// one, and the text. A line the side does not have (a removed line of
/// the new side) has no number: it cannot be named in its place by the
/// number of another line. `...` stands for unchanged lines left out.
///
/// One listing holds at most [`MAX_LISTED`] rows ([`MAX_WHOLE`] with
/// `whole`) and [`MAX_LISTED_LENGTH`] bytes, and each line at most
/// [`MAX_LINE`] characters; the rows after that are read with `from`.
pub fn listing(diff: &TextDiff, shown: Shown) -> Listing {
    let unified = diff.unified();
    let most = if shown.whole { MAX_WHOLE } else { MAX_LISTED };
    let mut listed = vec![shown.whole; unified.len()];
    for (at, line) in unified.iter().enumerate() {
        if line.kind != LineKind::Unchanged {
            let from = at.saturating_sub(CONTEXT);
            let to = (at + CONTEXT).min(unified.len() - 1);
            listed[from..=to].fill(true);
        }
    }
    let text = |lines: &[String], number: Option<usize>| -> String {
        let line = number
            .and_then(|number| lines.get(number.checked_sub(1)?))
            .map(String::as_str)
            .unwrap_or_default();
        match line.char_indices().nth(MAX_LINE) {
            None => line.to_string(),
            Some((cut, _)) => format!(
                "{}… ({} more characters)",
                &line[..cut],
                line[cut..].chars().count()
            ),
        }
    };
    let mut listing = Listing {
        text: String::new(),
        left: 0,
        next: None,
    };
    let (mut row, mut rows, mut gap) = (0, 0, false);
    for (at, line) in unified.iter().enumerate() {
        if !listed[at] {
            gap = true;
            continue;
        }
        row += 1;
        if row < shown.from {
            gap = false;
            continue;
        }
        if rows >= most || listing.text.len() >= MAX_LISTED_LENGTH {
            listing.left += 1;
            listing.next.get_or_insert(row);
            continue;
        }
        if gap && rows > 0 {
            listing.text.push_str("   ...\n");
        }
        gap = false;
        let (sign, text) = match line.kind {
            LineKind::Added => ('+', text(&diff.new_lines, line.new)),
            LineKind::Removed => ('-', text(&diff.old_lines, line.old)),
            LineKind::Unchanged => (' ', text(&diff.new_lines, line.new)),
        };
        let number = match shown.side {
            Side::Old => line.old,
            Side::New => line.new,
        };
        let number = number.map(|number| number.to_string()).unwrap_or_default();
        listing
            .text
            .push_str(&format!("{number:>6} {sign} {text}\n"));
        rows += 1;
    }
    listing
}

/// A file of instructions the project gives its agents.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instructions {
    /// From the repository's root.
    pub path: String,
    /// The files of the change a rule names, when it names some.
    pub about: Vec<String>,
}

/// The project's instructions that bear on a change of `changed` (paths
/// from the root), as the working folder has them: `CLAUDE.md` and
/// `AGENTS.md` at the root and in the folders above each changed file,
/// and the rules of `.claude/rules/` — all of those with no `paths`, and
/// those whose `paths` name a changed file.
pub fn instructions(root: &Path, changed: &[String]) -> Vec<Instructions> {
    let mut folders: BTreeSet<String> = BTreeSet::from([String::new()]);
    for path in changed {
        let mut folder = Path::new(path).parent();
        while let Some(above) = folder {
            let above_text = above.to_string_lossy();
            if above_text.is_empty() {
                break;
            }
            folders.insert(format!("{above_text}/"));
            folder = above.parent();
        }
    }
    let mut found = Vec::new();
    for folder in &folders {
        for name in ["CLAUDE.md", "AGENTS.md"] {
            let path = format!("{folder}{name}");
            if root.join(&path).is_file() {
                found.push(Instructions {
                    path,
                    about: Vec::new(),
                });
            }
        }
    }
    let rules = root.join(".claude").join("rules");
    let mut names: Vec<String> = fs::read_dir(&rules)
        .into_iter()
        .flatten()
        .filter_map(|entry| entry.ok()?.file_name().into_string().ok())
        .filter(|name| name.ends_with(".md"))
        .collect();
    names.sort();
    for name in names {
        let Ok(text) = fs::read_to_string(rules.join(&name)) else {
            continue;
        };
        let patterns = rule_paths(&text);
        let about: Vec<String> = changed
            .iter()
            .filter(|path| {
                patterns
                    .iter()
                    .any(|pattern| crate::noise::matches(pattern, path))
            })
            .cloned()
            .collect();
        if patterns.is_empty() || !about.is_empty() {
            found.push(Instructions {
                path: format!(".claude/rules/{name}"),
                about,
            });
        }
    }
    found
}

/// The `paths` of a rule's front matter: a list under `paths:`, or one
/// value on its line.
fn rule_paths(text: &str) -> Vec<String> {
    let mut lines = text.lines();
    if lines.next().map(str::trim) != Some("---") {
        return Vec::new();
    }
    let unquoted = |value: &str| value.trim().trim_matches(['"', '\'']).to_string();
    let mut paths = Vec::new();
    let mut inside = false;
    for line in lines {
        if line.trim() == "---" {
            break;
        }
        if let Some(value) = line.strip_prefix("paths:") {
            inside = true;
            let value = value.trim().trim_start_matches('[').trim_end_matches(']');
            paths.extend(
                outside_braces(value)
                    .into_iter()
                    .map(|path| unquoted(&path))
                    .filter(|path| !path.is_empty()),
            );
        } else if inside {
            match line.trim().strip_prefix("- ") {
                Some(value) => paths.push(unquoted(value)),
                None if line.trim().is_empty() => {}
                None => inside = false,
            }
        }
    }
    paths.iter().flat_map(|path| braces(path)).collect()
}

/// `value` cut at its commas, except those between braces:
/// `src/*.{ts,tsx}, docs` is two patterns.
fn outside_braces(value: &str) -> Vec<String> {
    let mut parts = vec![String::new()];
    let mut depth = 0usize;
    for character in value.chars() {
        match character {
            '{' => depth += 1,
            '}' => depth = depth.saturating_sub(1),
            ',' if depth == 0 => {
                parts.push(String::new());
                continue;
            }
            _ => {}
        }
        if let Some(part) = parts.last_mut() {
            part.push(character);
        }
    }
    parts
}

/// The patterns `pattern` stands for, one for each choice between its
/// braces: `*.{ts,tsx}` is `*.ts` and `*.tsx`. Braces that do not close
/// are kept as they are.
fn braces(pattern: &str) -> Vec<String> {
    let Some(open) = pattern.find('{') else {
        return vec![pattern.to_string()];
    };
    let mut depth = 0usize;
    let mut close = None;
    for (at, character) in pattern[open..].char_indices() {
        match character {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(open + at);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(close) = close else {
        return vec![pattern.to_string()];
    };
    let (before, after) = (&pattern[..open], &pattern[close + 1..]);
    outside_braces(&pattern[open + 1..close])
        .iter()
        .flat_map(|choice| braces(&format!("{before}{choice}{after}")))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::{Marks, parse_patch};

    /// The instructions of the root and of the folders above a changed
    /// file are found, with the rules that name a changed file or none.
    #[test]
    fn the_project_s_instructions_for_a_change_are_found() {
        let folder = tempfile::tempdir().unwrap();
        let root = folder.path();
        let write = |path: &str, text: &str| {
            let file = root.join(path);
            fs::create_dir_all(file.parent().unwrap()).unwrap();
            fs::write(file, text).unwrap();
        };
        write("CLAUDE.md", "root");
        write("html/forms/AGENTS.md", "forms");
        write("ios/CLAUDE.md", "not touched");
        write(".claude/rules/always.md", "# Always\n");
        write(
            ".claude/rules/forms.md",
            "---\npaths:\n  - \"html/forms/**\"\n  - '*.json'\n---\n# Forms\n",
        );
        write(
            ".claude/rules/objc.md",
            "---\npaths: [\"**/*.m\", \"*.h\"]\n---\n",
        );
        write(".claude/rules/notes.txt", "not a rule");
        let changed = [
            String::from("html/forms/src/export.ts"),
            String::from("README.md"),
        ];
        let found = instructions(root, &changed);
        let paths: Vec<&str> = found.iter().map(|one| one.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "CLAUDE.md",
                "html/forms/AGENTS.md",
                ".claude/rules/always.md",
                ".claude/rules/forms.md"
            ]
        );
        assert_eq!(found[3].about, ["html/forms/src/export.ts"]);
        assert!(found[2].about.is_empty());
        assert!(
            instructions(root, &[String::from("ios/App.m")])
                .iter()
                .any(|one| one.path == ".claude/rules/objc.md")
        );
    }

    fn ask(id: &str, at: u64) -> ReviewAsk {
        ReviewAsk {
            id: id.to_string(),
            branch: String::from("topic"),
            base: String::from("main"),
            range: String::from("All changes"),
            old: String::from("aaa"),
            new: String::from("bbb"),
            tip: String::from("bbb"),
            merge_base: String::from("aaa"),
            at,
        }
    }

    fn answer(id: &str, findings: Vec<Finding>) -> ReviewAnswer {
        ReviewAnswer {
            id: id.to_string(),
            by: String::from("claude-code 2.1.330"),
            at: 50,
            range: String::from("All changes"),
            tip: String::from("bbb"),
            merge_base: String::from("aaa"),
            text: String::new(),
            failed: false,
            findings,
            earlier: Vec::new(),
        }
    }

    /// A finding of a severity Scry does not know is left out, and the
    /// others are read.
    #[test]
    fn a_finding_scry_does_not_understand_hides_no_other() {
        let folder = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(folder.path());
        store
            .give(
                "main...topic",
                &answer(
                    "R1",
                    vec![finding("One."), finding("Two."), finding("Three.")],
                ),
            )
            .unwrap();
        let file = store.file("answers", "main...topic");
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replacen("\"medium\"", "\"dire\"", 1);
        std::fs::write(&file, text).unwrap();
        let read = store.answer("main...topic").unwrap();
        let texts: Vec<&str> = read
            .findings
            .iter()
            .map(|finding| finding.text.as_str())
            .collect();
        assert_eq!(texts, ["Two.", "Three."]);
    }

    fn finding(text: &str) -> Finding {
        Finding::new(
            "a.rs",
            Side::New,
            3,
            vec![String::from("let a = 1;"), String::from("let b = 2;")],
            Severity::Medium,
            text,
        )
    }

    /// The same finding made again has the same id; another text, or
    /// other lines, another id. Its place does not count.
    #[test]
    fn a_finding_is_named_by_what_it_says() {
        let one = finding(" Why two? ");
        assert!(one.id.starts_with('F') && one.id.len() == 9, "{}", one.id);
        assert_eq!((one.first, one.last, one.text.as_str()), (3, 4, "Why two?"));
        assert_eq!(one.id, finding("Why two?").id);
        assert_ne!(one.id, finding("Why?").id);
        let mut moved = finding("Why two?");
        moved.first = 9;
        assert_eq!(
            Finding::new(
                "a.rs",
                Side::New,
                9,
                moved.on.clone(),
                Severity::Low,
                "Why two?"
            )
            .id,
            one.id
        );
    }

    /// An ask waits until its own answer comes; taken back, an earlier
    /// answer stays; made again, it waits again with the old answer
    /// still there.
    #[test]
    fn an_ask_waits_for_its_own_answer() {
        let folder = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(folder.path());
        let review = "main...feature/topic";
        assert!(store.open_asks().is_empty());

        store.ask(review, ask("R00000001", 10)).unwrap();
        let open = store.open_asks();
        assert_eq!(open.len(), 1);
        assert_eq!(
            (open[0].0.as_str(), open[0].1.id.as_str()),
            (review, "R00000001")
        );
        assert!(store.open_ask("R00000001").is_some());
        assert!(store.open_ask("R00000002").is_none());

        store
            .give(review, &answer("R00000001", vec![finding("Why?")]))
            .unwrap();
        assert!(store.open_asks().is_empty());
        assert_eq!(store.answer(review).unwrap().findings.len(), 1);

        store.ask(review, ask("R00000002", 60)).unwrap();
        assert_eq!(store.open_asks()[0].1.id, "R00000002");
        assert_eq!(store.answer(review).unwrap().id, "R00000001");
        store.cancel(review).unwrap();
        assert!(store.open_asks().is_empty());
        assert!(store.asked(review).ask.is_none());
        assert!(store.answer(review).is_some());

        // An ask answered is not taken back.
        store.ask(review, ask("R00000001", 70)).unwrap();
        store.cancel(review).unwrap();
        assert!(store.asked(review).ask.is_some());
    }

    /// Dismissed and kept findings are remembered by id, through the
    /// next ask.
    #[test]
    fn what_the_user_did_with_a_finding_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(folder.path());
        let review = "main...topic";
        let (one, two) = (finding("Why?"), finding("And this?"));
        store.ask(review, ask("R00000001", 10)).unwrap();
        store
            .dismiss(review, std::slice::from_ref(&one.id))
            .unwrap();
        store.keep(review, &two.id, "c1").unwrap();
        store.ask(review, ask("R00000002", 20)).unwrap();

        let asked = store.asked(review);
        assert_eq!(asked.state(&one.id), State::Dismissed);
        assert_eq!(asked.state(&two.id), State::Kept);
        assert_eq!(asked.state("F00000000"), State::Pending);
        assert_eq!(asked.kept[&two.id], "c1");

        store.restore(review, &one.id).unwrap();
        assert_eq!(store.asked(review).state(&one.id), State::Pending);
        // Kept after being dismissed: kept.
        store
            .dismiss(review, std::slice::from_ref(&one.id))
            .unwrap();
        store.keep(review, &one.id, "c2").unwrap();
        assert_eq!(store.asked(review).state(&one.id), State::Kept);
        assert!(store.asked("main...other").dismissed.is_empty());

        // Its comment deleted, a kept finding is a proposal again.
        store.unkeep(review, "c2").unwrap();
        assert_eq!(store.asked(review).state(&one.id), State::Pending);
        assert_eq!(store.asked(review).state(&two.id), State::Kept);
    }

    /// What a dismissed finding said is kept, for the next review to be
    /// told, until the finding is restored or kept.
    #[test]
    fn what_a_dismissed_finding_said_is_kept() {
        let folder = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(folder.path());
        let review = "main...topic";
        let (one, two) = (finding("Why?"), finding("And this?"));
        store.ask(review, ask("R00000001", 10)).unwrap();
        let answer = ReviewAnswer {
            id: String::from("R00000001"),
            by: String::from("agent 1"),
            at: 20,
            range: String::from("All changes"),
            tip: String::from("t"),
            merge_base: String::from("m"),
            text: String::new(),
            failed: false,
            findings: vec![one.clone(), two.clone()],
            earlier: Vec::new(),
        };
        store.give(review, &answer).unwrap();
        store
            .dismiss(review, &[one.id.clone(), two.id.clone()])
            .unwrap();
        assert_eq!(store.asked(review).declined[&one.id].text, "Why?");

        store.restore(review, &one.id).unwrap();
        store.keep(review, &two.id, "c1").unwrap();
        assert!(store.asked(review).declined.is_empty());
    }

    /// A file of asks that cannot be understood is left as it is.
    #[test]
    fn a_file_not_understood_is_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(folder.path());
        let review = "main...topic";
        store.ask(review, ask("R00000001", 10)).unwrap();
        let file = store.file("asks", review);
        fs::write(&file, "{\"dismissed\": [\"F1\"").unwrap();
        assert!(store.dismiss(review, &[String::from("F2")]).is_err());
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "{\"dismissed\": [\"F1\""
        );
    }

    /// A rule's paths may hold choices between braces, as Claude Code
    /// reads them.
    #[test]
    fn a_rule_s_paths_may_hold_braces() {
        assert_eq!(
            rule_paths("---\npaths: \"src/**/*.{ts,tsx}\", docs\n---\n"),
            ["src/**/*.ts", "src/**/*.tsx", "docs"]
        );
        assert_eq!(
            rule_paths("---\npaths:\n  - \"{a,b}/*.{c,h}\"\n  - \"x{y\"\n---\n"),
            ["a/*.c", "a/*.h", "b/*.c", "b/*.h", "x{y"]
        );
    }

    /// A blank line within a rule's list of paths does not end it; the
    /// next key does, and its own list is not the rule's paths.
    #[test]
    fn a_rule_s_paths_end_at_the_next_key() {
        assert_eq!(
            rule_paths("---\npaths:\n  - src/a.rs\n\n  - src/b.rs\nglobs:\n  - docs\n---\n"),
            ["src/a.rs", "src/b.rs"]
        );
    }

    /// The agent is shown each change with lines around it, numbered on
    /// the new side, and gaps as `...`.
    #[test]
    fn a_file_s_change_is_listed_with_lines_around() {
        let mut patch = String::from(
            "diff --git a/f.txt b/f.txt\n--- a/f.txt\n+++ b/f.txt\n@@ -1,40 +1,40 @@\n",
        );
        for number in 1..=40 {
            match number {
                2 => patch += "-two\n+TWO\n",
                30 => patch += "-thirty\n+THIRTY\n",
                _ => patch += &format!(" line {number}\n"),
            }
        }
        let diff = TextDiff::from_patch(parse_patch(&patch), Marks::Auto);
        let changes = Shown {
            whole: false,
            side: Side::New,
            from: 0,
        };
        let listed = listing(&diff, changes);
        let text = &listed.text;
        assert_eq!((listed.left, listed.next), (0, None));
        // A removed line has no number on the new side: it cannot be
        // named by the number of the line that replaces it.
        assert!(
            text.starts_with("     1   line 1\n       - two\n     2 + TWO\n"),
            "{text}"
        );
        assert!(
            text.contains("    10   line 10\n   ...\n    22   line 22\n"),
            "{text}"
        );
        assert!(
            text.contains("       - thirty\n    30 + THIRTY\n"),
            "{text}"
        );
        assert!(text.ends_with("    38   line 38\n"), "{text}");
        // Whole: every line, no gap.
        let whole = listing(
            &diff,
            Shown {
                whole: true,
                ..changes
            },
        );
        assert_eq!((whole.left, whole.next), (0, None));
        assert!(!whole.text.contains("..."), "{}", whole.text);
        assert!(
            whole.text.contains("    15   line 15\n") && whole.text.ends_with("    40   line 40\n")
        );
        // On the old side, the lines the change adds have no number.
        let old = listing(
            &diff,
            Shown {
                side: Side::Old,
                ..changes
            },
        );
        assert!(
            old.text
                .starts_with("     1   line 1\n     2 - two\n       + TWO\n"),
            "{}",
            old.text
        );

        // From a row: the rows before it are left out, and a gap is not
        // shown before the first row listed.
        let later = listing(
            &diff,
            Shown {
                from: 11,
                ..changes
            },
        );
        assert!(
            later
                .text
                .starts_with("    10   line 10\n   ...\n    22   line 22\n"),
            "{}",
            later.text
        );
        let after_gap = listing(
            &diff,
            Shown {
                from: 12,
                ..changes
            },
        );
        assert!(
            after_gap.text.starts_with("    22   line 22\n"),
            "{}",
            after_gap.text
        );
    }

    /// A listing stops at its most rows and says where to read on; read
    /// from there, the rest follows with nothing lost or twice.
    #[test]
    fn a_long_listing_is_read_in_several_calls() {
        let count = MAX_WHOLE + 3;
        let mut patch = format!(
            "diff --git a/f.txt b/f.txt\n--- a/f.txt\n+++ b/f.txt\n@@ -1,{count} +1,{count} @@\n"
        );
        for number in 1..=count {
            match number {
                2 => patch += "-two\n+TWO\n",
                // Short lines: the most rows come before the most bytes.
                _ => patch += " x\n",
            }
        }
        let diff = TextDiff::from_patch(parse_patch(&patch), Marks::Auto);
        let whole = Shown {
            whole: true,
            side: Side::New,
            from: 0,
        };
        // One row more than lines: the removed one.
        let first = listing(&diff, whole);
        assert_eq!(first.text.lines().count(), MAX_WHOLE);
        assert_eq!((first.left, first.next), (4, Some(MAX_WHOLE + 1)));
        assert!(
            first.text.ends_with(&format!("  {}   x\n", MAX_WHOLE - 1)),
            "{}",
            &first.text[first.text.len() - 60..]
        );
        let rest = listing(
            &diff,
            Shown {
                from: MAX_WHOLE + 1,
                ..whole
            },
        );
        assert_eq!((rest.left, rest.next), (0, None));
        assert_eq!(
            rest.text,
            format!(
                "  {}   x\n  {}   x\n  {}   x\n  {}   x\n",
                MAX_WHOLE,
                MAX_WHOLE + 1,
                MAX_WHOLE + 2,
                MAX_WHOLE + 3
            )
        );
        // The changes alone stop at their own, smaller, most.
        let mut patch = format!(
            "diff --git a/f.txt b/f.txt\n--- /dev/null\n+++ b/f.txt\n@@ -0,0 +1,{} @@\n",
            MAX_LISTED + 1
        );
        for number in 1..=MAX_LISTED + 1 {
            patch += &format!("+line {number}\n");
        }
        let added = TextDiff::from_patch(parse_patch(&patch), Marks::Auto);
        let changes = listing(
            &added,
            Shown {
                whole: false,
                ..whole
            },
        );
        assert_eq!(changes.text.lines().count(), MAX_LISTED);
        assert_eq!((changes.left, changes.next), (1, Some(MAX_LISTED + 1)));
    }

    /// Lines are cut at their most characters, and a listing at its most
    /// bytes: one call never answers more than a client takes.
    #[test]
    fn a_listing_is_bounded_in_characters() {
        let long = "é".repeat(MAX_LINE + 7);
        let exact = "é".repeat(MAX_LINE);
        let rows = 400;
        let mut patch = format!(
            "diff --git a/f.txt b/f.txt\n--- /dev/null\n+++ b/f.txt\n@@ -0,0 +1,{} @@\n",
            rows + 1
        );
        patch += &format!("+{exact}\n");
        for _ in 0..rows {
            patch += &format!("+{long}\n");
        }
        let diff = TextDiff::from_patch(parse_patch(&patch), Marks::Auto);
        let listed = listing(
            &diff,
            Shown {
                whole: false,
                side: Side::New,
                from: 0,
            },
        );
        let lines: Vec<&str> = listed.text.lines().collect();
        assert_eq!(lines[0], format!("     1 + {exact}"));
        assert_eq!(lines[1], format!("     2 + {exact}… (7 more characters)"));
        // It stops with the row that passes the most, not before.
        let before_last = listed.text.len() - lines[lines.len() - 1].len() - 1;
        assert!(before_last < MAX_LISTED_LENGTH && listed.text.len() >= MAX_LISTED_LENGTH);
        assert_eq!(listed.left, rows + 1 - lines.len());
        assert_eq!(listed.next, Some(lines.len() + 1));
    }

    /// A new answer, or one saying the review failed, keeps the findings
    /// of the answer before it that the user has neither kept nor
    /// dismissed; a finding made again is there once.
    #[test]
    fn a_new_answer_keeps_what_the_user_has_not_decided() {
        let folder = tempfile::tempdir().unwrap();
        let store = ReviewStore::new(folder.path());
        let review = "main...topic";
        let finding = |text: &str| finding(text);
        let (kept, dismissed, waiting, again) = (
            finding("Kept."),
            finding("Dismissed."),
            finding("Waiting."),
            finding("Again."),
        );
        store.ask(review, ask("R00000001", 10)).unwrap();
        let first = answer(
            "R00000001",
            vec![
                kept.clone(),
                dismissed.clone(),
                waiting.clone(),
                again.clone(),
            ],
        );
        store.give(review, &first).unwrap();
        assert!(store.answer(review).unwrap().earlier.is_empty());
        store.keep(review, &kept.id, "c1").unwrap();
        store
            .dismiss(review, std::slice::from_ref(&dismissed.id))
            .unwrap();
        let ids = |findings: &[Finding]| -> Vec<String> {
            findings.iter().map(|one| one.id.clone()).collect()
        };
        assert_eq!(
            ids(&store.pending(review)),
            [waiting.id.clone(), again.id.clone()]
        );

        let new = finding("New.");
        store
            .give(
                review,
                &answer("R00000002", vec![new.clone(), again.clone()]),
            )
            .unwrap();
        let second = store.answer(review).unwrap();
        assert_eq!(ids(&second.findings), [new.id.clone(), again.id.clone()]);
        assert_eq!(ids(&second.earlier), [waiting.id.as_str()]);
        assert_eq!(second.all().count(), 3);

        // A failed answer has no finding of its own, and loses none.
        let mut failed = answer("R00000003", Vec::new());
        failed.failed = true;
        // What the answer says it carries is not taken from it.
        failed.earlier = vec![kept.clone()];
        store.give(review, &failed).unwrap();
        let third = store.answer(review).unwrap();
        assert!(third.failed && third.findings.is_empty());
        assert_eq!(
            ids(&third.earlier),
            [new.id.clone(), again.id.clone(), waiting.id.clone()]
        );
        // Dismissed from there, it is remembered with what it said.
        store
            .dismiss(review, std::slice::from_ref(&waiting.id))
            .unwrap();
        assert_eq!(store.asked(review).declined[&waiting.id].text, "Waiting.");
        assert_eq!(ids(&store.pending(review)), [new.id, again.id]);
    }

    /// A review is waited for half an hour.
    #[test]
    fn a_review_s_ask_expires_when_the_app_stops_waiting() {
        let asked = ask("R00000001", 5_000);
        let patience = 30 * 60 * 1000;
        assert!(!asked.expired(0));
        assert!(!asked.expired(5_000 + patience - 1));
        assert!(asked.expired(5_000 + patience));
    }
}
