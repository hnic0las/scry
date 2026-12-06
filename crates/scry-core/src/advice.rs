//! The agent on a comment of a review: what the user asked about one
//! thread of a pull request or one of their private comments, and what
//! the agent answered.
//!
//! Two asks, made one after the other. An **opinion**: does the remark
//! hold, is the fix it asks for the right one? It stays private and is
//! posted nowhere. Then a **plan** to fix what the comment asks, which
//! the user approves or not in the Claude Code session that watches the
//! repository; here are kept its text and where it stands (proposed,
//! approved, done, dropped).
//!
//! They are kept per branch review (`main...topic`), in
//! `<git dir>/scry/advice/`: a file of asks the app writes and a file of
//! answers the MCP server writes. Nothing appears in `git status`.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::comments::Side;
use crate::diff::fnv;
use crate::records::{decoded, encoded};
use crate::store::{self, Entries};

/// The most comments of a thread the agent is shown: the first, then
/// the last ones.
pub const MAX_SAID: usize = 30;
/// The most characters of one comment the agent is shown.
pub const MAX_SAID_LENGTH: usize = 6_000;

/// What is asked of the agent about a comment.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Kind {
    Opinion,
    Plan,
}

impl Kind {
    pub fn word(self) -> &'static str {
        match self {
            Kind::Opinion => "opinion",
            Kind::Plan => "plan",
        }
    }

    /// `O` for an opinion, `P` for a plan: the first letter of the ask's
    /// id, which no conflict, lines or review have.
    fn letter(self) -> char {
        match self {
            Kind::Opinion => 'O',
            Kind::Plan => 'P',
        }
    }

    /// The kind the ask `id` is of, by its first letter. The id comes
    /// from the agent: any text.
    pub fn of(id: &str) -> Option<Kind> {
        let mut characters = id.chars();
        let kind = match characters.next()? {
            'O' => Kind::Opinion,
            'P' => Kind::Plan,
            _ => return None,
        };
        let digits = characters.as_str();
        (digits.len() == 8 && digits.bytes().all(|byte| byte.is_ascii_hexdigit())).then_some(kind)
    }

    /// How long an ask of this kind is printed to a watching session: as
    /// long as the app waits for its answer. A plan waits longer, since
    /// the session writes it when what it was doing can be paused.
    pub fn patience(self) -> Duration {
        match self {
            Kind::Opinion => Duration::from_secs(10 * 60),
            Kind::Plan => Duration::from_secs(30 * 60),
        }
    }
}

/// One comment of what is asked about, as it was when asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Said {
    /// Who wrote it; "you" is said by `mine`.
    pub author: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mine: bool,
    /// Markdown.
    pub text: String,
}

/// The pull request the comment is in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InPull {
    pub number: u64,
    pub title: String,
    pub author: String,
    /// The user opened it: the comment asks something of them.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub mine: bool,
}

/// What the user asked the agent about one comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AdviceAsk {
    /// `O` or `P` and eight hexadecimal digits.
    pub id: String,
    pub kind: Kind,
    /// What it is about: a thread's id at GitHub, or a private
    /// comment's.
    pub subject: String,
    pub path: String,
    pub side: Side,
    /// The lines the comment is on, from 1, where they are in the whole
    /// change; where they were when it no longer holds them. 0 for a
    /// comment on the whole file.
    pub first: usize,
    pub last: usize,
    /// Their text when the comment was written.
    #[serde(default)]
    pub on: Vec<String>,
    /// The whole change no longer holds those lines.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub outdated: bool,
    /// The comment, then its replies.
    pub said: Vec<Said>,
    /// The change around the lines, as [`crate::line_asks::excerpt`]
    /// lists it; empty when outdated or on the whole file.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub excerpt: String,
    pub branch: String,
    pub base: String,
    /// The two commits the whole change compares.
    pub old: String,
    pub new: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pull: Option<InPull>,
    /// Milliseconds since 1970.
    pub at: u64,
}

impl AdviceAsk {
    /// The id of the ask of `kind` about `subject` made now.
    pub fn id(kind: Kind, review: &str, subject: &str, now: u64) -> String {
        let seed = format!("{}\n{review}\n{subject}\n{now}", kind.word());
        format!("{}{:08x}", kind.letter(), fnv(seed.as_bytes()) as u32)
    }

    /// Asked its kind's [`Kind::patience`] before `now` (milliseconds
    /// since 1970) or earlier: no session is told of it any more.
    pub fn expired(&self, now: u64) -> bool {
        now.saturating_sub(self.at) >= self.kind.patience().as_millis() as u64
    }
}

/// What the agent thinks of the remark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Verdict {
    /// The remark holds and what it asks for is right.
    Agree,
    /// Part of it holds, or the problem is real and the fix asked for is
    /// not the right one.
    Partly,
    /// It does not hold.
    Disagree,
    /// The code does not tell.
    CannotTell,
}

impl Verdict {
    pub const WORDS: [&'static str; 4] = ["agree", "partly", "disagree", "cannot-tell"];

    pub fn named(word: &str) -> Option<Verdict> {
        match word.trim().to_ascii_lowercase().as_str() {
            "agree" => Some(Verdict::Agree),
            "partly" => Some(Verdict::Partly),
            "disagree" => Some(Verdict::Disagree),
            "cannot-tell" => Some(Verdict::CannotTell),
            _ => None,
        }
    }
}

/// Where a plan stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum PlanState {
    /// Shown to the user in the session, who has not decided.
    Proposed,
    /// The user approved it: the session carries it out.
    Approved,
    /// Carried out.
    Done,
    /// The user refused it, or it was given up.
    Dropped,
}

impl PlanState {
    pub const WORDS: [&'static str; 4] = ["proposed", "approved", "done", "dropped"];

    pub fn named(word: &str) -> Option<PlanState> {
        match word.trim().to_ascii_lowercase().as_str() {
            "proposed" => Some(PlanState::Proposed),
            "approved" => Some(PlanState::Approved),
            "done" => Some(PlanState::Done),
            "dropped" => Some(PlanState::Dropped),
            _ => None,
        }
    }

    pub fn word(self) -> &'static str {
        match self {
            PlanState::Proposed => "proposed",
            PlanState::Approved => "approved",
            PlanState::Done => "done",
            PlanState::Dropped => "dropped",
        }
    }

    /// Whether a plan standing at `earlier` (`None`: no plan is kept
    /// yet) may be said to stand here next. A plan starts proposed; the
    /// user approves or drops what was proposed; only an approved plan
    /// is done, and a plan done stays so. Proposed again, an approved or
    /// dropped plan waits for the user once more. The same state twice
    /// changes nothing.
    pub fn follows(self, earlier: Option<PlanState>) -> bool {
        use PlanState::{Approved, Done, Dropped, Proposed};
        match (earlier, self) {
            (None, next) => next == Proposed,
            (Some(earlier), next) if earlier == next => true,
            (Some(Proposed), Approved | Dropped) => true,
            (Some(Approved), Done | Dropped | Proposed) => true,
            (Some(Dropped), Proposed) => true,
            _ => false,
        }
    }
}

/// The agent's answer to an [`AdviceAsk`], written by the MCP server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Advice {
    /// The ask it answers.
    pub id: String,
    /// The agent's name and version, as its MCP client gave them.
    pub by: String,
    /// Milliseconds since 1970: when it was given, or last changed.
    pub at: u64,
    /// Markdown: the opinion, the plan, or with `failed` why there is
    /// none.
    pub text: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// For an opinion. One Scry does not know reads as none.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "store::or_none"
    )]
    pub verdict: Option<Verdict>,
    /// For a plan.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "store::or_none"
    )]
    pub state: Option<PlanState>,
}

/// An ask waits until an answer to it comes: asked again, it has
/// another id, and the earlier answer stays until the new one.
pub fn waiting(ask: &AdviceAsk, answer: Option<&Advice>) -> bool {
    answer.is_none_or(|answer| answer.id != ask.id)
}

/// Where a comment's ask of one kind and its answer are kept in their
/// files.
fn key(kind: Kind, subject: &str) -> String {
    format!("{}:{subject}", kind.word())
}

/// The asks about comments and their answers, for one repository.
pub struct AdviceStore {
    folder: PathBuf,
}

impl AdviceStore {
    /// The store of the repository whose git folder is `git_dir`, kept
    /// in its common git folder.
    pub fn new(git_dir: &Path) -> AdviceStore {
        AdviceStore {
            folder: store::shared(git_dir).join("scry").join("advice"),
        }
    }

    pub fn folder(&self) -> &Path {
        &self.folder
    }

    /// The asks of `review` (`main...topic`), one per comment and kind.
    pub fn asks(&self, review: &str) -> Vec<AdviceAsk> {
        self.read_asks(review).into_values().collect()
    }

    /// The answers of `review`, one per comment and kind.
    pub fn answers(&self, review: &str) -> Vec<(Kind, String, Advice)> {
        self.read_answers(review)
            .into_iter()
            .filter_map(|(key, advice)| {
                let (kind, subject) = key.split_once(':')?;
                let kind = match kind {
                    "opinion" => Kind::Opinion,
                    "plan" => Kind::Plan,
                    _ => return None,
                };
                Some((kind, subject.to_string(), advice))
            })
            .collect()
    }

    pub fn answer(&self, review: &str, kind: Kind, subject: &str) -> Option<Advice> {
        self.read_answers(review).remove(&key(kind, subject))
    }

    /// Asks, in place of an earlier ask of the same kind about the same
    /// comment.
    pub fn ask(&self, review: &str, ask: AdviceAsk) -> io::Result<()> {
        self.change_asks(review, |asks| {
            asks.insert(key(ask.kind, &ask.subject), ask);
        })
    }

    /// Takes the waiting ask back: an earlier answer stays, and its ask
    /// is gone.
    pub fn cancel(&self, review: &str, kind: Kind, subject: &str) -> io::Result<()> {
        let key = key(kind, subject);
        let answer = self.read_answers(review).remove(&key);
        self.change_asks(review, |asks| {
            if asks
                .get(&key)
                .is_some_and(|ask| waiting(ask, answer.as_ref()))
            {
                asks.remove(&key);
            }
        })
    }

    /// Removes what was asked of `kind` about `subject`, and its answer.
    pub fn forget(&self, review: &str, kind: Kind, subject: &str) -> io::Result<()> {
        let key = key(kind, subject);
        self.change_asks(review, |asks| {
            asks.remove(&key);
        })?;
        store::update(
            &self.file("answers", review),
            |answers: &mut Entries<Advice>| {
                answers.0.remove(&key);
            },
        )
    }

    /// Keeps the agent's answer, in place of an earlier one of the same
    /// kind about the same comment.
    pub fn give(&self, review: &str, kind: Kind, subject: &str, advice: Advice) -> io::Result<()> {
        store::update(
            &self.file("answers", review),
            |answers: &mut Entries<Advice>| {
                answers.0.insert(key(kind, subject), advice);
            },
        )
    }

    /// Every ask still waiting for its answer, with its review, oldest
    /// first.
    pub fn open_asks(&self) -> Vec<(String, AdviceAsk)> {
        let mut open: Vec<(String, AdviceAsk)> = self
            .reviews()
            .into_iter()
            .flat_map(|review| {
                let answers = self.read_answers(&review);
                self.read_asks(&review)
                    .into_iter()
                    .filter(|(key, ask)| waiting(ask, answers.get(key)))
                    .map(|(_, ask)| (review.clone(), ask))
                    .collect::<Vec<_>>()
            })
            .collect();
        open.sort_by(|a, b| (a.1.at, &a.0, &a.1.id).cmp(&(b.1.at, &b.0, &b.1.id)));
        open
    }

    /// The ask `id`, waiting or answered, with its review and its
    /// answer: a plan's answer changes after it is given.
    pub fn find(&self, id: &str) -> Option<(String, AdviceAsk, Option<Advice>)> {
        self.reviews().into_iter().find_map(|review| {
            let (key, ask) = self
                .read_asks(&review)
                .into_iter()
                .find(|(_, ask)| ask.id == id)?;
            let answer = self
                .read_answers(&review)
                .remove(&key)
                .filter(|answer| answer.id == id);
            Some((review, ask, answer))
        })
    }

    /// The reviews something was asked in.
    fn reviews(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(&self.folder) else {
            return Vec::new();
        };
        let mut reviews: Vec<String> = entries
            .filter_map(|entry| {
                let name = entry.ok()?.file_name().into_string().ok()?;
                decoded(name.strip_prefix("asks-")?.strip_suffix(".json")?)
            })
            .collect();
        reviews.sort();
        reviews
    }

    /// One ask, or one answer, Scry does not understand hides no other.
    fn read_asks(&self, review: &str) -> BTreeMap<String, AdviceAsk> {
        store::read::<Entries<AdviceAsk>>(&self.file("asks", review))
            .unwrap_or_default()
            .0
    }

    fn read_answers(&self, review: &str) -> BTreeMap<String, Advice> {
        store::read::<Entries<Advice>>(&self.file("answers", review))
            .unwrap_or_default()
            .0
    }

    /// A file that is there and cannot be read is left as it is.
    fn change_asks(
        &self,
        review: &str,
        change: impl FnOnce(&mut BTreeMap<String, AdviceAsk>),
    ) -> io::Result<()> {
        store::update(
            &self.file("asks", review),
            |asks: &mut Entries<AdviceAsk>| change(&mut asks.0),
        )
    }

    fn file(&self, kind: &str, review: &str) -> PathBuf {
        self.folder.join(format!("{kind}-{}.json", encoded(review)))
    }
}

/// The comments of a thread the agent is shown: all of them up to
/// [`MAX_SAID`], else the first and the last ones, each cut at
/// [`MAX_SAID_LENGTH`] characters.
pub fn said(all: Vec<Said>) -> Vec<Said> {
    let cut = |mut one: Said| {
        if one.text.chars().count() > MAX_SAID_LENGTH {
            one.text = one.text.chars().take(MAX_SAID_LENGTH).collect();
            one.text.push('…');
        }
        one
    };
    if all.len() <= MAX_SAID {
        return all.into_iter().map(cut).collect();
    }
    let skipped = all.len() - MAX_SAID;
    let mut kept = Vec::with_capacity(MAX_SAID + 1);
    for (at, one) in all.into_iter().enumerate() {
        if at == 0 || at > skipped {
            kept.push(cut(one));
        } else if at == 1 {
            kept.push(Said {
                author: String::new(),
                mine: false,
                text: format!("({} more replies are left out here)", skipped),
            });
        }
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ask(kind: Kind, subject: &str, now: u64) -> AdviceAsk {
        AdviceAsk {
            id: AdviceAsk::id(kind, "main...topic", subject, now),
            kind,
            subject: subject.to_string(),
            path: String::from("src/a.rs"),
            side: Side::New,
            first: 3,
            last: 4,
            on: vec![String::from("let a = 1;"), String::from("let b = 2;")],
            outdated: false,
            said: vec![Said {
                author: String::from("alex"),
                mine: false,
                text: String::from("I would not do this here."),
            }],
            excerpt: String::new(),
            branch: String::from("topic"),
            base: String::from("main"),
            old: String::from("1111111"),
            new: String::from("2222222"),
            pull: None,
            at: now,
        }
    }

    fn advice(ask: &AdviceAsk, text: &str) -> Advice {
        Advice {
            id: ask.id.clone(),
            by: String::from("claude-code 2.1.332"),
            at: ask.at + 1,
            text: text.to_string(),
            failed: false,
            verdict: (ask.kind == Kind::Opinion).then_some(Verdict::Partly),
            state: (ask.kind == Kind::Plan).then_some(PlanState::Proposed),
        }
    }

    /// An answer Scry does not understand, or a verdict it does not
    /// know, hides no other answer.
    #[test]
    fn what_scry_does_not_know_hides_nothing_else() {
        let folder = tempfile::tempdir().unwrap();
        let store = AdviceStore::new(folder.path());
        let opinion = ask(Kind::Opinion, "T1", 10);
        let plan = ask(Kind::Plan, "c1", 10);
        store
            .give(
                "main...topic",
                Kind::Opinion,
                "T1",
                advice(&opinion, "Yes."),
            )
            .unwrap();
        store
            .give("main...topic", Kind::Plan, "c1", advice(&plan, "Do it."))
            .unwrap();
        let file = store.file("answers", "main...topic");
        let text = std::fs::read_to_string(&file)
            .unwrap()
            .replace("\"partly\"", "\"mostly\"")
            .replacen('{', "{\"broken:x\": {\"id\": 3},", 1);
        std::fs::write(&file, text).unwrap();

        let answers = store.answers("main...topic");
        let read: Vec<(Kind, &str, Option<Verdict>)> = answers
            .iter()
            .map(|(kind, subject, advice)| (*kind, subject.as_str(), advice.verdict))
            .collect();
        assert_eq!(
            read,
            [(Kind::Opinion, "T1", None), (Kind::Plan, "c1", None)]
        );
        assert_eq!(
            store
                .answer("main...topic", Kind::Plan, "c1")
                .unwrap()
                .state,
            Some(PlanState::Proposed)
        );
        // Written again, what is not understood goes; the rest stays.
        store.forget("main...topic", Kind::Plan, "c1").unwrap();
        assert_eq!(store.answers("main...topic").len(), 1);
        assert!(!std::fs::read_to_string(&file).unwrap().contains("broken"));
    }

    #[test]
    fn an_id_says_its_kind() {
        let opinion = AdviceAsk::id(Kind::Opinion, "main...topic", "T1", 1);
        let plan = AdviceAsk::id(Kind::Plan, "main...topic", "T1", 1);
        assert_eq!(Kind::of(&opinion), Some(Kind::Opinion));
        assert_eq!(Kind::of(&plan), Some(Kind::Plan));
        assert_ne!(opinion[1..], plan[1..]);
        // Not a conflict's, lines' or a review's id.
        for other in [
            "c12",
            "L0000abcd",
            "R1a2b3c4d",
            "Pzzzzzzzz",
            "P1234",
            "",
            "P1a2b3c4d5",
            // Nine bytes that do not start on a letter of one byte: the
            // id is the agent's, any text.
            "é1234567",
            "P123456é",
            "Pé123456",
        ] {
            assert_eq!(Kind::of(other), None, "{other}");
        }
    }

    /// An opinion is waited for ten minutes and a plan thirty: after
    /// that the ask is no longer told to a session.
    #[test]
    fn an_ask_expires_when_the_app_stops_waiting() {
        let minutes = |count: u64| count * 60 * 1000;
        let opinion = ask(Kind::Opinion, "T1", 5_000);
        assert!(!opinion.expired(0));
        assert!(!opinion.expired(5_000 + minutes(10) - 1));
        assert!(opinion.expired(5_000 + minutes(10)));
        let plan = ask(Kind::Plan, "T1", 5_000);
        assert!(!plan.expired(5_000 + minutes(30) - 1));
        assert!(plan.expired(5_000 + minutes(30)));
    }

    /// A plan starts proposed, is approved or dropped by the user, and
    /// is done only once approved.
    #[test]
    fn a_plan_moves_from_one_state_to_those_that_follow_it() {
        use PlanState::{Approved, Done, Dropped, Proposed};
        let all = [Proposed, Approved, Done, Dropped];
        let allowed = |earlier: Option<PlanState>| -> Vec<PlanState> {
            all.into_iter()
                .filter(|next| next.follows(earlier))
                .collect()
        };
        assert_eq!(allowed(None), [Proposed]);
        assert_eq!(allowed(Some(Proposed)), [Proposed, Approved, Dropped]);
        assert_eq!(allowed(Some(Approved)), [Proposed, Approved, Done, Dropped]);
        assert_eq!(allowed(Some(Done)), [Done]);
        assert_eq!(allowed(Some(Dropped)), [Proposed, Dropped]);
    }

    #[test]
    fn an_opinion_and_a_plan_of_one_comment_are_kept_apart() {
        let folder = tempfile::tempdir().unwrap();
        let store = AdviceStore::new(folder.path());
        let opinion = ask(Kind::Opinion, "T1", 10);
        let plan = ask(Kind::Plan, "T1", 20);
        store.ask("main...topic", opinion.clone()).unwrap();
        store.ask("main...topic", plan.clone()).unwrap();
        let open: Vec<String> = store
            .open_asks()
            .into_iter()
            .map(|(_, ask)| ask.id)
            .collect();
        assert_eq!(open, [opinion.id.clone(), plan.id.clone()]);

        store
            .give(
                "main...topic",
                Kind::Opinion,
                "T1",
                advice(&opinion, "It holds in part."),
            )
            .unwrap();
        let open: Vec<String> = store
            .open_asks()
            .into_iter()
            .map(|(_, ask)| ask.id)
            .collect();
        assert_eq!(open, std::slice::from_ref(&plan.id));
        assert_eq!(
            store
                .answer("main...topic", Kind::Opinion, "T1")
                .unwrap()
                .text,
            "It holds in part."
        );
        assert_eq!(store.answer("main...topic", Kind::Plan, "T1"), None);
        assert_eq!(store.answers("main...topic").len(), 1);
    }

    #[test]
    fn asked_again_the_last_answer_stays_until_the_new_one() {
        let folder = tempfile::tempdir().unwrap();
        let store = AdviceStore::new(folder.path());
        let first = ask(Kind::Opinion, "c1", 10);
        store.ask("main...topic", first.clone()).unwrap();
        store
            .give("main...topic", Kind::Opinion, "c1", advice(&first, "One."))
            .unwrap();
        assert!(store.open_asks().is_empty());

        let again = ask(Kind::Opinion, "c1", 30);
        assert_ne!(again.id, first.id);
        store.ask("main...topic", again.clone()).unwrap();
        assert_eq!(store.open_asks().len(), 1);
        // The earlier ask is gone, its answer is still read.
        assert_eq!(store.find(&first.id), None);
        assert_eq!(
            store
                .answer("main...topic", Kind::Opinion, "c1")
                .unwrap()
                .text,
            "One."
        );
        // Taken back: the answer stays, nothing waits.
        store.cancel("main...topic", Kind::Opinion, "c1").unwrap();
        assert!(store.open_asks().is_empty());
        assert_eq!(
            store
                .answer("main...topic", Kind::Opinion, "c1")
                .unwrap()
                .text,
            "One."
        );
        // An answered ask is not taken back.
        store.ask("main...topic", again.clone()).unwrap();
        store
            .give("main...topic", Kind::Opinion, "c1", advice(&again, "Two."))
            .unwrap();
        store.cancel("main...topic", Kind::Opinion, "c1").unwrap();
        assert!(store.find(&again.id).is_some());
    }

    #[test]
    fn a_plan_is_found_after_its_answer_to_change_where_it_stands() {
        let folder = tempfile::tempdir().unwrap();
        let store = AdviceStore::new(folder.path());
        let plan = ask(Kind::Plan, "T1", 10);
        store.ask("main...topic", plan.clone()).unwrap();
        let (review, found, answer) = store.find(&plan.id).unwrap();
        assert_eq!(
            (review.as_str(), &found, &answer),
            ("main...topic", &plan, &None)
        );

        let mut given = advice(&plan, "1. Move it.");
        store
            .give("main...topic", Kind::Plan, "T1", given.clone())
            .unwrap();
        given.state = Some(PlanState::Approved);
        store
            .give("main...topic", Kind::Plan, "T1", given.clone())
            .unwrap();
        let (_, _, answer) = store.find(&plan.id).unwrap();
        assert_eq!(answer.unwrap().state, Some(PlanState::Approved));

        store.forget("main...topic", Kind::Plan, "T1").unwrap();
        assert_eq!(store.find(&plan.id), None);
        assert_eq!(store.answer("main...topic", Kind::Plan, "T1"), None);
    }

    #[test]
    fn a_long_thread_keeps_its_first_comment_and_its_last_ones() {
        let all: Vec<Said> = (0..MAX_SAID + 5)
            .map(|at| Said {
                author: format!("u{at}"),
                mine: false,
                text: format!("comment {at}"),
            })
            .collect();
        let kept = said(all);
        assert_eq!(kept.len(), MAX_SAID + 1);
        assert_eq!(kept[0].text, "comment 0");
        assert_eq!(kept[1].text, "(5 more replies are left out here)");
        assert_eq!(kept[2].text, "comment 6");
        assert_eq!(
            kept.last().unwrap().text,
            format!("comment {}", MAX_SAID + 4)
        );

        let long = said(vec![Said {
            author: String::from("a"),
            mine: false,
            text: "é".repeat(MAX_SAID_LENGTH + 10),
        }]);
        assert_eq!(long[0].text.chars().count(), MAX_SAID_LENGTH + 1);
        // One that fits is shown whole, with no mark of a cut.
        let fits = "é".repeat(MAX_SAID_LENGTH);
        let whole = said(vec![Said {
            author: String::from("a"),
            mine: false,
            text: fits.clone(),
        }]);
        assert_eq!(whole[0].text, fits);
    }

    /// Each verdict the agent is offered is understood, as the word it
    /// is kept under.
    #[test]
    fn each_verdict_offered_is_understood() {
        for word in Verdict::WORDS {
            let verdict = Verdict::named(word).unwrap();
            assert_eq!(serde_json::to_value(verdict).unwrap(), word);
        }
        assert_eq!(Verdict::named(" Cannot-Tell "), Some(Verdict::CannotTell));
        assert_eq!(Verdict::named("maybe"), None);
    }
}
