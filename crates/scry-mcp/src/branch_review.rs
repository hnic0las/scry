//! The tools of a review the user asked for in Scry ("Review with
//! Claude" on a range of a branch's review): `review` reads the ask,
//! `review_file` one file's change, and `findings` answers. Nothing is
//! written but the answer, under the git folder.

use std::path::PathBuf;

use scry_core::agent_review::{
    self, Finding, MAX_FINDINGS, MAX_MESSAGE_LINES, ReviewAnswer, ReviewAsk, ReviewStore, Severity,
};
use scry_core::asks;
use scry_core::comments::Side;
use scry_core::diff::{self, ChangedFile, Comparison, FileDiff, FileState, Marks};
use scry_core::git::{Git, GitCli};
use scry_core::noise;
use scry_core::overview;

use crate::tools::{Tools, fenced, now_millis, plural};

/// A finding's text, in characters.
pub const FINDING_LENGTH: std::ops::RangeInclusive<usize> = 10..=1_500;
/// The most lines one finding is on.
pub const MAX_FINDING_LINES: usize = 80;
/// What the agent says of the whole change, in characters.
pub const MAX_SUMMARY: usize = 1_200;

/// A finding as the agent gives it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposed {
    pub path: String,
    pub line: usize,
    pub end_line: Option<usize>,
    pub severity: String,
    pub text: String,
}

/// A review the user asked for, as one call sees it.
struct Asked {
    git: GitCli,
    root: PathBuf,
    git_dir: PathBuf,
    store: ReviewStore,
    review: String,
    ask: ReviewAsk,
    comparison: Comparison,
    files: Vec<ChangedFile>,
}

impl Asked {
    fn file(&self, path: &str) -> Result<&ChangedFile, String> {
        let path = path.strip_prefix("./").unwrap_or(path);
        self.files
            .iter()
            .find(|file| file.path == path)
            .ok_or_else(|| {
                format!(
                    "{path} is not a file this review changes: review({:?}) lists them.",
                    self.ask.id
                )
            })
    }

    /// The lines findings are written on, and their side: the file after
    /// the change, or before it for a deleted file.
    fn lines(&self, file: &ChangedFile) -> Result<(diff::TextDiff, Side), String> {
        match diff::file_diff(&self.git, &self.root, &self.comparison, file, Marks::Auto) {
            Ok(FileDiff::Text(text)) => {
                let side = match file.state {
                    FileState::Deleted => Side::Old,
                    _ => Side::New,
                };
                Ok((text, side))
            }
            Ok(_) => Err(format!(
                "{} is not a text file: it has no lines.",
                file.path
            )),
            Err(error) => Err(format!("{} could not be read: {error}", file.path)),
        }
    }
}

fn nobody_asked(id: &str) -> String {
    format!(
        "Nobody asked in Scry for the review {id}, or the ask was taken back or already answered: review only what git scry wait printed."
    )
}

impl Tools {
    fn asked_review(&self, id: &str) -> Result<Asked, String> {
        let not_a_repository = |_| {
            String::from(
                "Not in a git repository: the server runs git from the folder it was started in. Start the agent in the repository.",
            )
        };
        let root = overview::root(&self.git).map_err(not_a_repository)?;
        let git = self.git.in_dir(root.clone());
        let git_dir = asks::git_dir(&git).map_err(not_a_repository)?;
        let store = ReviewStore::new(&git_dir);
        let (review, ask) = store.open_ask(id).ok_or_else(|| nobody_asked(id))?;
        let comparison = Comparison::Commits {
            old: ask.old.clone(),
            new: ask.new.clone(),
        };
        let files = diff::changed_files(&git, &root, &comparison, &[])
            .map_err(|error| format!("The change could not be read: {error}"))?;
        Ok(Asked {
            git,
            root,
            git_dir,
            store,
            review,
            ask,
            comparison,
            files,
        })
    }

    /// The review the user asked for as ask `id`: the branch, the range,
    /// its commits and the files it changes.
    pub fn review(&mut self, id: &str) -> Result<String, String> {
        let asked = self.asked_review(id)?;
        let ask = &asked.ask;
        let mut text = format!(
            "The user asked in Scry for a review of {} against {}: {}.\n",
            ask.branch, ask.base, ask.range
        );
        let range = format!("{}..{}", ask.old, ask.new);
        // Each commit with its whole message: why it was made is what a
        // review reads the change against.
        let log = asked
            .git
            .run(&[
                "log",
                "--first-parent",
                "--reverse",
                "--format=%x1e%h %an: %s%x1f%b",
                &range,
            ])
            .map_err(|error| {
                format!("The commits of the range could not be read ({error}): the branch may have moved since the review was asked. Answer with findings(failed: true) saying so.")
            })?;
        let commits: Vec<&str> = log
            .split('\u{1e}')
            .filter(|commit| !commit.trim().is_empty())
            .collect();
        text += &format!("\n{}, oldest first:\n", plural(commits.len(), "commit"));
        for commit in &commits {
            let (subject, body) = commit.split_once('\u{1f}').unwrap_or((commit, ""));
            text += &format!("  {}\n", subject.trim());
            let lines: Vec<&str> = body.trim().lines().collect();
            for line in lines.iter().take(MAX_MESSAGE_LINES) {
                text += &format!("      {line}\n");
            }
            if lines.len() > MAX_MESSAGE_LINES {
                text += &format!(
                    "      ({} more of this message)\n",
                    plural(lines.len() - MAX_MESSAGE_LINES, "line")
                );
            }
        }
        let rules = noise::Rules::load(&asked.git_dir);
        let noise = noise::classify(
            &asked.git,
            &asked.root,
            &asked.comparison,
            &asked.files,
            rules.patterns(),
        );
        text += &format!("\n{} changed:\n", plural(asked.files.len(), "file"));
        for (file, noise) in asked.files.iter().zip(&noise) {
            let state = match file.state {
                FileState::Added | FileState::Untracked => "added",
                FileState::Deleted => "deleted",
                FileState::Renamed => "renamed",
                _ => "modified",
            };
            let mut line = format!("  {} ({state}", file.path);
            if let Some(old) = &file.old_path {
                line += &format!(" from {old}");
            }
            match (file.added, file.removed) {
                (Some(added), Some(removed)) => line += &format!(", +{added} -{removed}"),
                _ if file.binary => line += ", binary",
                _ => {}
            }
            line += ")";
            if let Some(noise) = noise {
                // What a file says of itself, or a path gives it, may be
                // the change's own doing: the agent checks before it
                // leaves the file out.
                line += &match noise.category {
                    noise::Category::Generated | noise::Category::Vendored => format!(
                        " · noise ({}): check that this holds and was not made so by this change (a header, a .gitattributes line, a folder it adds), then leave it out; read it otherwise",
                        noise.reason
                    ),
                    _ => format!(" · noise ({}): no need to read it", noise.reason),
                };
            }
            text += &line;
            text.push('\n');
        }
        let changed: Vec<String> = asked.files.iter().map(|file| file.path.clone()).collect();
        let instructions = agent_review::instructions(&asked.root, &changed);
        if !instructions.is_empty() {
            text += "\nThe project's instructions that bear on these files. Read each one before the code: a change that breaks one is a finding.\n";
            for one in &instructions {
                match one.about.as_slice() {
                    [] => text += &format!("  {}\n", one.path),
                    [file] => text += &format!("  {} (about {file})\n", one.path),
                    [file, rest @ ..] => {
                        text += &format!("  {} (about {file} and {} more)\n", one.path, rest.len())
                    }
                }
            }
        }
        // What the user dismissed before is not raised again: the ids
        // cannot tell, since no two reviews use the same words.
        let declined = asked.store.asked(&asked.review).declined;
        let declined: Vec<&agent_review::Finding> = declined
            .values()
            .filter(|finding| changed.contains(&finding.path))
            .take(MAX_FINDINGS)
            .collect();
        if !declined.is_empty() {
            text += "\nThe user dismissed these findings of an earlier review. Do not raise them again, in any words, unless the code they are about changed since in a way that makes them newly true:\n";
            for finding in declined {
                let said: String = finding.text.chars().take(300).collect();
                let said = said.replace('\n', " ");
                let more = if finding.text.chars().count() > 300 {
                    "…"
                } else {
                    ""
                };
                text += &format!(
                    "  {}:{}-{} {said}{more}\n",
                    finding.path, finding.first, finding.last
                );
            }
        }
        text += &format!(
            "\nRead each file with review_file(id: {id:?}, path): the change, numbered as findings name its lines; with whole: true, every line of the file as the range leaves it, which is how you read what the change sits in. Read and Grep see the working folder, which may hold another branch or changes not committed: use them for the rest of the repository (callers, tests, what a changed name is used by), and trust review_file for the files of the change.\n\
             Then answer once with findings(id: {id:?}, findings): what a careful reviewer would raise before this is merged — bugs, data loss, security, behaviour that changes without the code saying so, a case the change introduces and does not handle, a project instruction it breaks, a design that goes against how this project is built (code in the wrong layer, a dependency across a boundary, a parallel way beside the existing pattern), a test that does not test what it says. Not formatting or naming taste, not praise, not what the change does. At most {MAX_FINDINGS}; an empty list when nothing is worth raising. In summary, give your view of the design as a whole, and say which files you read whole, which you only skimmed or left out, and what you could not check. Each finding is a proposal the user keeps or dismisses in Scry: nothing is posted anywhere."
        );
        Ok(text)
    }

    /// The change of `path` in the review `id`, numbered.
    pub fn review_file(&mut self, id: &str, path: &str, whole: bool) -> Result<String, String> {
        let asked = self.asked_review(id)?;
        let file = asked.file(path)?;
        let (diff, side) = asked.lines(file)?;
        let (listing, cut) = agent_review::listing(&diff, whole);
        let mut text = match whole {
            true => format!("{} in {}, every line.\n", file.path, asked.ask.range),
            false => format!("{} in {}.\n", file.path, asked.ask.range),
        };
        text += match (side, whole) {
            (Side::New, false) => {
                "\"+\" is a line the change adds, \"-\" one it removes (numbered as before the change); unchanged lines left out are shown as three dots. Findings name lines by the numbers of the lines kept or added.\n\n"
            }
            (Side::New, true) => {
                "\"+\" is a line the change adds, \"-\" one it removes (numbered as before the change). Findings name lines by the numbers of the lines kept or added.\n\n"
            }
            (Side::Old, _) => {
                "The file is deleted: every line is removed, and findings name them by these numbers.\n\n"
            }
        };
        text += &fenced(&listing);
        if cut > 0 {
            text += &format!(
                "\n{} more are not shown: the file is too long to list. {}\n",
                plural(cut, "line"),
                if whole {
                    "Read the rest with Read, knowing the working folder may hold another branch."
                } else {
                    "Call review_file again with whole: true, which lists more of the file."
                }
            );
        }
        Ok(text)
    }

    /// Keeps the agent's answer to the review `id`: its findings, or with
    /// `failed` why there is no review.
    pub fn findings(
        &mut self,
        id: &str,
        proposed: Vec<Proposed>,
        summary: &str,
        failed: bool,
        by: &str,
    ) -> Result<String, String> {
        let asked = self.asked_review(id)?;
        let mut findings: Vec<(usize, Finding)> = Vec::new();
        let mut refused = Vec::new();
        if failed && !proposed.is_empty() {
            return Err(String::from(
                "With failed, give only summary, the reason: no findings.",
            ));
        }
        if failed && summary.trim().is_empty() {
            return Err(String::from(
                "With failed, summary says why you could not review.",
            ));
        }
        if proposed.len() > MAX_FINDINGS {
            return Err(format!(
                "{} findings: give the {MAX_FINDINGS} that matter most.",
                proposed.len()
            ));
        }
        for (at, one) in proposed.iter().enumerate() {
            match finding(&asked, one) {
                Ok(found) => {
                    if !findings.iter().any(|(_, other)| other.id == found.1.id) {
                        findings.push(found);
                    }
                }
                Err(why) => refused.push(format!("  finding {}: {why}", at + 1)),
            }
        }
        if !refused.is_empty() {
            return Err(format!(
                "Nothing was kept. Correct these and call findings again with all of them:\n{}",
                refused.join("\n")
            ));
        }
        findings.sort_by_key(|(file, finding)| (*file, finding.first, finding.last));
        let findings: Vec<Finding> = findings.into_iter().map(|(_, finding)| finding).collect();
        let count = findings.len();
        let answer = ReviewAnswer {
            id: asked.ask.id.clone(),
            by: by.to_string(),
            at: now_millis(),
            range: asked.ask.range.clone(),
            tip: asked.ask.tip.clone(),
            merge_base: asked.ask.merge_base.clone(),
            text: summary.trim().to_string(),
            failed,
            findings,
        };
        asked
            .store
            .give(&asked.review, &answer)
            .map_err(|error| format!("The review could not be kept: {error}"))?;
        Ok(match (failed, count) {
            (true, _) => String::from("Kept why you could not review: Scry shows it to the user."),
            (false, 0) => String::from("Kept: no finding. Scry tells the user."),
            (false, _) => format!(
                "Kept {}: Scry shows them to the user, who keeps or dismisses each.",
                plural(count, "finding")
            ),
        })
    }
}

/// `one` checked against the change, with its file's place in the list.
fn finding(asked: &Asked, one: &Proposed) -> Result<(usize, Finding), String> {
    let file = asked.file(&one.path)?;
    let place = asked
        .files
        .iter()
        .position(|other| other.path == file.path)
        .unwrap_or_default();
    let severity = Severity::named(&one.severity)
        .ok_or_else(|| format!("severity {:?} is not high, medium or low.", one.severity))?;
    let length = one.text.trim().chars().count();
    if !FINDING_LENGTH.contains(&length) {
        return Err(format!(
            "its text has {length} characters: give {} to {}.",
            FINDING_LENGTH.start(),
            FINDING_LENGTH.end()
        ));
    }
    let (diff, side) = asked.lines(file)?;
    let lines = match side {
        Side::Old => &diff.old_lines,
        Side::New => &diff.new_lines,
    };
    let (first, last) = (one.line, one.end_line.unwrap_or(one.line));
    if first == 0 || last < first || last > lines.len() {
        return Err(format!(
            "{} has no lines {first} to {last}: it has {}. Name lines by review_file's numbers.",
            file.path,
            plural(lines.len(), "line")
        ));
    }
    if last - first + 1 > MAX_FINDING_LINES {
        return Err(format!(
            "it is on {} lines: name the {MAX_FINDING_LINES} at most that show the problem.",
            last - first + 1
        ));
    }
    Ok((
        place,
        Finding::new(
            &file.path,
            side,
            first,
            lines[first - 1..last].to_vec(),
            severity,
            &one.text,
        ),
    ))
}
