//! "Review with Claude" on a range of a branch's review: the ask the app
//! makes, the findings it reads, and what the user does with each
//! (`scry_core::agent_review` keeps them).

use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use scry_core::agent_review::{self as core, ReviewAsk, ReviewStore};
use scry_core::branch_review::{Range, Review};
use scry_core::comments::{self, Place};
use scry_core::diff::{self, Comparison, Marks};
use scry_core::git::{Git, GitCli};
use scry_core::{asks, records};

use crate::changes::{ChangeSet, millis};
use crate::{ScryError, failed};

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FindingSeverity {
    High,
    Medium,
    Low,
}

/// Where a finding stands for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum FindingState {
    /// A proposal: neither kept nor dismissed.
    Pending,
    Dismissed,
    /// Kept: it is now a comment of the user's.
    Kept,
}

/// One thing the agent found.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReviewFinding {
    pub id: String,
    pub path: String,
    /// On the old side of the change: a deleted file.
    pub old_side: bool,
    /// The lines it was made on, from 1.
    pub first: u32,
    pub last: u32,
    /// Their text then.
    pub on: Vec<String>,
    pub severity: FindingSeverity,
    /// Markdown.
    pub text: String,
    pub state: FindingState,
    /// From an answer before the last one: the user had not decided on
    /// it when the last answer came, so it stays.
    pub earlier: bool,
}

/// A finding where it shows in the file as a range has it.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PlacedFinding {
    pub finding: ReviewFinding,
    /// The lines it shows under, from 1, on its side.
    pub first: u32,
    pub last: u32,
    /// Its lines are not found again: it shows where they were.
    pub outdated: bool,
}

/// The agent's answer to a review.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentReviewAnswer {
    /// The agent's name and version, as it gave them ("claude-code
    /// 2.1.330").
    pub by: String,
    /// Its name alone ("Claude Code").
    pub by_name: String,
    /// Milliseconds since 1970.
    pub at: u64,
    /// The range it read, in the window's words.
    pub range: String,
    /// With `failed`, why there is no review; else what the agent says of
    /// the whole change, which may be empty.
    pub text: String,
    pub failed: bool,
    /// The branch or its base moved since.
    pub stale: bool,
}

/// Where the agent's review of a branch stands.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct AgentReview {
    /// A review can be asked for: this is a range of a branch's review.
    pub available: bool,
    /// A Claude Code session watches the repository (`git scry wait`).
    pub watching: bool,
    /// When the user asked, in milliseconds since 1970, while the ask
    /// waits for its answer.
    pub asked_at: Option<u64>,
    /// The range asked about, while the ask waits.
    pub asked_range: Option<String>,
    /// The last answer, kept while a new ask waits.
    pub answer: Option<AgentReviewAnswer>,
    /// The last answer's findings, in reading order, whatever the user
    /// did with them, then those of earlier answers the user has not
    /// decided on.
    pub findings: Vec<ReviewFinding>,
}

/// How long the app waits for a review before it says no answer came,
/// in seconds: as long as the ask is told to a session.
#[uniffi::export]
pub fn review_patience_seconds() -> u64 {
    core::PATIENCE.as_secs()
}

/// What the agent's review needs of the change.
pub(crate) struct Reviewed {
    pub git: GitCli,
    pub git_dir: PathBuf,
    pub review: Arc<Review>,
    pub comparison: Comparison,
}

impl Reviewed {
    pub(crate) fn store(&self) -> ReviewStore {
        ReviewStore::new(&self.git_dir)
    }

    pub(crate) fn key(&self) -> String {
        self.review.key(Range::All)
    }

    /// The branch's last commit, or its merge base when it has none.
    fn tip(&self) -> &str {
        self.review
            .commits
            .last()
            .map_or(&self.review.merge_base, |commit| &commit.id)
    }
}

fn refused() -> ScryError {
    ScryError::Refused {
        message: String::from("The agent reviews a range of a branch's review."),
    }
}

fn finding(found: &core::Finding, asked: &core::Asked, earlier: bool) -> ReviewFinding {
    ReviewFinding {
        id: found.id.clone(),
        path: found.path.clone(),
        old_side: found.side == comments::Side::Old,
        first: found.first as u32,
        last: found.last as u32,
        on: found.on.clone(),
        severity: match found.severity {
            core::Severity::High => FindingSeverity::High,
            core::Severity::Medium => FindingSeverity::Medium,
            core::Severity::Low => FindingSeverity::Low,
        },
        text: found.text.clone(),
        state: match asked.state(&found.id) {
            core::State::Pending => FindingState::Pending,
            core::State::Dismissed => FindingState::Dismissed,
            core::State::Kept => FindingState::Kept,
        },
        earlier,
    }
}

/// Each finding of `answer`, with whether it is from an earlier answer.
fn each(answer: &core::ReviewAnswer) -> impl Iterator<Item = (&core::Finding, bool)> {
    let last = answer.findings.iter().map(|found| (found, false));
    last.chain(answer.earlier.iter().map(|found| (found, true)))
}

#[uniffi::export]
impl ChangeSet {
    /// Where the agent's review of the branch stands: read from the
    /// repository each time, since the agent answers from outside.
    pub fn agent_review(&self) -> AgentReview {
        let Some(reviewed) = self.reviewed() else {
            return AgentReview {
                available: false,
                watching: false,
                asked_at: None,
                asked_range: None,
                answer: None,
                findings: Vec::new(),
            };
        };
        let store = reviewed.store();
        let asked = store.asked(&reviewed.key());
        let answer = store.answer(&reviewed.key());
        let waiting = asked.waiting(answer.as_ref());
        AgentReview {
            available: true,
            watching: asks::watching(&reviewed.git_dir, SystemTime::now()),
            asked_at: waiting.map(|ask| ask.at),
            asked_range: waiting.map(|ask| ask.range.clone()),
            findings: answer
                .iter()
                .flat_map(each)
                .map(|(found, earlier)| finding(found, &asked, earlier))
                .collect(),
            answer: answer.map(|answer| AgentReviewAnswer {
                by_name: records::agent_name(&answer.by),
                stale: answer.tip != reviewed.tip()
                    || answer.merge_base != reviewed.review.merge_base,
                by: answer.by,
                at: answer.at,
                range: answer.range,
                text: answer.text,
                failed: answer.failed,
            }),
        }
    }

    /// The findings on the file at `index` of the last list, each where
    /// it shows in the file as this range has it.
    pub fn file_findings(&self, index: u32) -> Vec<PlacedFinding> {
        let Some(reviewed) = self.reviewed() else {
            return Vec::new();
        };
        let Some(file) = self.listed_file(index) else {
            return Vec::new();
        };
        let store = reviewed.store();
        let Some(answer) = store.answer(&reviewed.key()) else {
            return Vec::new();
        };
        let on_file: Vec<(&core::Finding, bool)> = each(&answer)
            .filter(|(found, _)| found.path == file.path)
            .collect();
        if on_file.is_empty() {
            return Vec::new();
        }
        let Ok(diff::FileDiff::Text(text)) = self.read_file(&file, Marks::Auto) else {
            return Vec::new();
        };
        let asked = store.asked(&reviewed.key());
        on_file
            .into_iter()
            .map(|(found, earlier)| {
                let lines = match found.side {
                    comments::Side::Old => &text.old_lines,
                    comments::Side::New => &text.new_lines,
                };
                let (first, last, outdated) =
                    match comments::place(found.first, found.last, &found.on, lines) {
                        Place::At { first, last } => (first, last, false),
                        Place::Outdated { first, last } => (first, last, true),
                    };
                PlacedFinding {
                    finding: finding(found, &asked, earlier),
                    first: first as u32,
                    last: last as u32,
                    outdated,
                }
            })
            .collect()
    }

    /// Asks the agent watching the repository to review the range this
    /// change is, `range` in the window's words, in place of an earlier
    /// ask. Gives the ask's id.
    pub fn ask_review(&self, range: String) -> Result<String, ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        let Comparison::Commits { old, new } = &reviewed.comparison else {
            return Err(refused());
        };
        let commit = |name: &str| -> Result<String, ScryError> {
            let commit = format!("{name}^{{commit}}");
            let id = reviewed.git.run(&[
                "rev-parse",
                "--verify",
                "--quiet",
                "--end-of-options",
                &commit,
            ])?;
            Ok(id.trim().to_string())
        };
        let (old, new) = (commit(old)?, commit(new)?);
        let now = millis();
        let key = reviewed.key();
        let ask = ReviewAsk {
            id: ReviewAsk::id(&key, &old, &new, now),
            branch: reviewed.review.branch.clone(),
            base: reviewed.review.base.clone(),
            range,
            old,
            new,
            tip: reviewed.tip().to_string(),
            merge_base: reviewed.review.merge_base.clone(),
            at: now,
        };
        let id = ask.id.clone();
        reviewed
            .store()
            .ask(&key, ask)
            .map_err(|error| failed(format!("The ask could not be kept: {error}")))?;
        Ok(id)
    }

    /// Takes the waiting ask back; the last answer stays.
    pub fn cancel_review(&self) -> Result<(), ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        reviewed
            .store()
            .cancel(&reviewed.key())
            .map_err(|error| failed(format!("The ask could not be taken back: {error}")))
    }

    /// Keeps the finding `id` as a comment of the user's, and gives the
    /// comment's id.
    pub fn keep_finding(&self, id: String) -> Result<String, ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        let store = reviewed.store();
        let key = reviewed.key();
        let answer = store.answer(&key);
        let found = answer
            .iter()
            .flat_map(core::ReviewAnswer::all)
            .find(|found| found.id == id)
            .ok_or_else(|| ScryError::Refused {
                message: String::from("This finding is no longer in the review."),
            })?;
        // Kept already, unless its comment was deleted since by an
        // earlier version, which left the finding kept.
        if let Some(comment) = store.asked(&key).kept.get(&id)
            && self
                .changed_comments()?
                .all()
                .iter()
                .any(|kept| &kept.id == comment)
        {
            return Ok(comment.clone());
        }
        let by = answer.as_ref().map(|answer| answer.by.clone());
        // The comment is written, then the finding marked as kept. When
        // the second failed, the call made again finds the comment and
        // does not write it twice.
        let kept = store.asked(&key).kept;
        let written = self
            .changed_comments()?
            .all()
            .iter()
            .find(|comment| {
                comment.from.is_some()
                    && comment.path == found.path
                    && comment.side == found.side
                    && comment.first == found.first
                    && comment.on == found.on
                    && comment.text == found.text
                    && !kept.values().any(|kept| kept == &comment.id)
            })
            .map(|comment| comment.id.clone());
        if let Some(comment) = written {
            store
                .keep(&key, &id, &comment)
                .map_err(|error| failed(format!("The finding could not be kept: {error}")))?;
            return Ok(comment);
        }
        let comment = self
            .changed_comments()?
            .add_from(
                &found.path,
                found.side,
                found.first,
                found.on.clone(),
                &found.text,
                millis(),
                by,
            )
            .map_err(|error| failed(format!("The comment could not be kept: {error}")))?;
        store
            .keep(&key, &id, &comment)
            .map_err(|error| failed(format!("The finding could not be kept: {error}")))?;
        Ok(comment)
    }

    /// Dismisses the findings `ids`: they leave the code and the list,
    /// and a later review is told to leave them out.
    pub fn dismiss_findings(&self, ids: Vec<String>) -> Result<(), ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        reviewed
            .store()
            .dismiss(&reviewed.key(), &ids)
            .map_err(|error| failed(format!("The finding could not be dismissed: {error}")))
    }

    /// Makes the dismissed finding `id` a proposal again.
    pub fn restore_finding(&self, id: String) -> Result<(), ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        reviewed
            .store()
            .restore(&reviewed.key(), &id)
            .map_err(|error| failed(format!("The finding could not be restored: {error}")))
    }
}
