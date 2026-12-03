//! The agent on a comment of a review: the opinion and the plan the app
//! asks for about a thread of a pull request or a private comment, and
//! what it reads back (`scry_core::advice` keeps them).

use std::collections::BTreeMap;
use std::time::SystemTime;

use scry_core::advice::{self as core, AdviceAsk, AdviceStore, InPull, Kind, Said};
use scry_core::branch_review::Range;
use scry_core::comments::{self, Place, Side};
use scry_core::diff::{self, Marks};
use scry_core::{asks, line_asks, records};

use crate::changes::{ChangeSet, millis};
use crate::{ScryError, failed};

/// What the agent thinks of a remark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum AdviceVerdict {
    Agree,
    Partly,
    Disagree,
    CannotTell,
}

/// Where a plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PlanStanding {
    /// Shown in the session, where the user has not decided.
    Proposed,
    Approved,
    Done,
    Dropped,
}

/// The agent's answer to an opinion or a plan asked about a comment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct AdviceAnswer {
    /// The agent's name alone ("Claude Code").
    pub by_name: String,
    /// Milliseconds since 1970: when it was given, or last changed.
    pub at: u64,
    /// Markdown; with `failed`, why there is none.
    pub text: String,
    pub failed: bool,
    /// For an opinion.
    pub verdict: Option<AdviceVerdict>,
    /// For a plan.
    pub standing: Option<PlanStanding>,
}

/// Where an opinion or a plan about one comment stands.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct AdviceState {
    /// When the user asked, in milliseconds since 1970, while the ask
    /// waits for its answer.
    pub asked_at: Option<u64>,
    /// The last answer, kept while a newer ask waits.
    pub answer: Option<AdviceAnswer>,
}

/// What was asked of the agent about one comment.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct CommentAdvice {
    /// The thread's id at GitHub, or the private comment's.
    pub subject: String,
    pub opinion: Option<AdviceState>,
    pub plan: Option<AdviceState>,
}

/// The opinions and plans of a review.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ReviewAdvice {
    /// The agent can be asked: this is a range of a branch's review.
    pub available: bool,
    /// A Claude Code session watches the repository (`git scry wait`).
    pub watching: bool,
    /// One per comment something was asked about.
    pub items: Vec<CommentAdvice>,
}

fn refused() -> ScryError {
    ScryError::Refused {
        message: String::from("The agent is asked about a comment of a branch's review."),
    }
}

fn kind(plan: bool) -> Kind {
    if plan { Kind::Plan } else { Kind::Opinion }
}

fn answer(advice: core::Advice) -> AdviceAnswer {
    AdviceAnswer {
        by_name: records::agent_name(&advice.by),
        at: advice.at,
        text: advice.text,
        failed: advice.failed,
        verdict: advice.verdict.map(|verdict| match verdict {
            core::Verdict::Agree => AdviceVerdict::Agree,
            core::Verdict::Partly => AdviceVerdict::Partly,
            core::Verdict::Disagree => AdviceVerdict::Disagree,
            core::Verdict::CannotTell => AdviceVerdict::CannotTell,
        }),
        standing: advice.state.map(|state| match state {
            core::PlanState::Proposed => PlanStanding::Proposed,
            core::PlanState::Approved => PlanStanding::Approved,
            core::PlanState::Done => PlanStanding::Done,
            core::PlanState::Dropped => PlanStanding::Dropped,
        }),
    }
}

/// What an ask is about: a thread or a private comment, as the review
/// has it.
struct Subject {
    path: String,
    side: Side,
    first: usize,
    last: usize,
    on: Vec<String>,
    /// GitHub says its lines changed since.
    outdated: bool,
    said: Vec<Said>,
}

/// How long the app waits for an opinion, or with `plan` for a plan,
/// before it says no answer came, in seconds: as long as the ask is told
/// to a session.
#[uniffi::export]
pub fn advice_patience_seconds(plan: bool) -> u64 {
    let kind = match plan {
        true => scry_core::advice::Kind::Plan,
        false => scry_core::advice::Kind::Opinion,
    };
    kind.patience().as_secs()
}

#[uniffi::export]
impl ChangeSet {
    /// Where the opinions and plans of the review stand: read from the
    /// repository each time, since the agent answers from outside.
    pub fn advice(&self) -> ReviewAdvice {
        let Some(reviewed) = self.reviewed() else {
            return ReviewAdvice {
                available: false,
                watching: false,
                items: Vec::new(),
            };
        };
        let store = AdviceStore::new(&reviewed.git_dir);
        let key = reviewed.key();
        let mut answers: BTreeMap<(Kind, String), core::Advice> = store
            .answers(&key)
            .into_iter()
            .map(|(kind, subject, advice)| ((kind, subject), advice))
            .collect();
        let mut items: BTreeMap<String, CommentAdvice> = BTreeMap::new();
        let mut place = |subject: &str, kind: Kind, state: AdviceState| {
            let item = items
                .entry(subject.to_string())
                .or_insert_with(|| CommentAdvice {
                    subject: subject.to_string(),
                    opinion: None,
                    plan: None,
                });
            match kind {
                Kind::Opinion => item.opinion = Some(state),
                Kind::Plan => item.plan = Some(state),
            }
        };
        for ask in store.asks(&key) {
            let given = answers.remove(&(ask.kind, ask.subject.clone()));
            let waiting = core::waiting(&ask, given.as_ref());
            place(
                &ask.subject,
                ask.kind,
                AdviceState {
                    asked_at: waiting.then_some(ask.at),
                    answer: given.map(answer),
                },
            );
        }
        // An answer whose ask was taken back since stays.
        for ((kind, subject), given) in answers {
            place(
                &subject,
                kind,
                AdviceState {
                    asked_at: None,
                    answer: Some(answer(given)),
                },
            );
        }
        ReviewAdvice {
            available: true,
            watching: asks::watching(&reviewed.git_dir, SystemTime::now()),
            items: items.into_values().collect(),
        }
    }

    /// Asks the agent watching the repository about the comment
    /// `subject`, a thread's id or a private comment's: its opinion, or
    /// with `plan` a plan to fix what it asks, in place of an earlier ask
    /// of the same kind. Gives the ask's id.
    pub fn ask_advice(&self, subject: String, plan: bool) -> Result<String, ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        let found = self.subject(&subject)?;
        let review = &reviewed.review;
        let tip = review
            .commits
            .last()
            .map_or(&review.merge_base, |commit| &commit.id)
            .clone();
        let mut ask = AdviceAsk {
            id: String::new(),
            kind: kind(plan),
            subject,
            path: found.path,
            side: found.side,
            first: found.first,
            last: found.last,
            on: found.on,
            outdated: found.outdated,
            said: core::said(found.said),
            excerpt: String::new(),
            branch: review.branch_name().to_string(),
            base: review.base_name().to_string(),
            old: review.merge_base.clone(),
            new: tip,
            pull: review.pull.as_ref().map(|pull| InPull {
                number: u64::from(pull.number),
                title: pull.title.clone(),
                author: pull.author.clone(),
                mine: pull.mine,
            }),
            at: millis(),
        };
        self.locate(&mut ask);
        let key = review.key(Range::All);
        ask.id = AdviceAsk::id(ask.kind, &key, &ask.subject, ask.at);
        let id = ask.id.clone();
        AdviceStore::new(&reviewed.git_dir)
            .ask(&key, ask)
            .map_err(|error| failed(format!("The ask could not be kept: {error}")))?;
        Ok(id)
    }

    /// Takes the waiting ask back; the last answer stays.
    pub fn cancel_advice(&self, subject: String, plan: bool) -> Result<(), ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        AdviceStore::new(&reviewed.git_dir)
            .cancel(&reviewed.key(), kind(plan), &subject)
            .map_err(|error| failed(format!("The ask could not be taken back: {error}")))
    }

    /// Removes the opinion, or the plan, of the comment `subject`.
    pub fn forget_advice(&self, subject: String, plan: bool) -> Result<(), ScryError> {
        let reviewed = self.reviewed().ok_or_else(refused)?;
        AdviceStore::new(&reviewed.git_dir)
            .forget(&reviewed.key(), kind(plan), &subject)
            .map_err(|error| failed(format!("It could not be removed: {error}")))
    }
}

impl ChangeSet {
    /// The thread or the private comment `subject` names.
    fn subject(&self, subject: &str) -> Result<Subject, ScryError> {
        if let Some(pull) = self.pull()
            && let Some(thread) = pull
                .github
                .read()
                .threads
                .iter()
                .find(|thread| thread.id == subject)
                .cloned()
        {
            return Ok(Subject {
                path: thread.path.clone(),
                side: match thread.side {
                    scry_core::pull_request::Side::Old => Side::Old,
                    scry_core::pull_request::Side::New => Side::New,
                },
                first: thread.first,
                last: thread.last,
                on: thread.on.clone(),
                outdated: thread.outdated,
                said: thread
                    .comments
                    .iter()
                    .map(|comment| Said {
                        author: comment.author.clone(),
                        mine: comment.mine,
                        text: comment.text.clone(),
                    })
                    .collect(),
            });
        }
        let kept = self.changed_comments().map_err(|_| refused())?;
        let comment = kept
            .all()
            .iter()
            .find(|comment| comment.id == subject)
            .ok_or_else(|| ScryError::Refused {
                message: String::from("This comment is no longer in the review."),
            })?;
        Ok(Subject {
            path: comment.path.clone(),
            side: comment.side,
            first: comment.first,
            last: comment.last,
            on: comment.on.clone(),
            outdated: false,
            said: vec![Said {
                author: String::new(),
                mine: true,
                text: comment.text.clone(),
            }],
        })
    }

    /// Puts the ask's lines where the whole change has them, with the
    /// change around them; outdated when it no longer holds them.
    fn locate(&self, ask: &mut AdviceAsk) {
        if ask.last == 0 {
            return;
        }
        let old = ask.side == Side::Old;
        let text = self.all_changes().and_then(|all| {
            let files = all.files().ok()?;
            let file = files.iter().find(|file| match old {
                true => file.old_path.as_deref().unwrap_or(&file.path) == ask.path,
                false => file.path == ask.path,
            })?;
            match all.read_file(&all.listed_file(file.index)?, Marks::Auto) {
                Ok(diff::FileDiff::Text(text)) => Some(text),
                _ => None,
            }
        });
        let Some(text) = text else {
            // Its file is no longer in the change.
            ask.outdated = true;
            return;
        };
        let lines = if old {
            &text.old_lines
        } else {
            &text.new_lines
        };
        match comments::place(ask.first, ask.last, &ask.on, lines) {
            Place::At { first, last } => {
                (ask.first, ask.last) = (first, last);
                ask.excerpt = line_asks::excerpt(&text, old, first, last);
            }
            Place::Outdated { first, last } => {
                (ask.first, ask.last) = (first, last);
                ask.outdated = true;
            }
        }
    }
}
