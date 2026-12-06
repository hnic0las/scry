//! The private comments of a branch's review: drafts the reviewer writes
//! on lines of the change, kept on this machine and sent nowhere.
//!
//! A comment remembers the lines it was written on, by their text. When
//! the code moves under it (a new commit, another range of the review),
//! it follows those lines where they are found again; otherwise it is
//! outdated and stays where they were. Comments are kept per review
//! (`main...topic`), in one file under the git folder, so nothing is
//! written to the working folder.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::advice::{AdviceStore, Kind};
use crate::agent_review::ReviewStore;
use crate::store;

/// The side of the change a comment is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Side {
    Old,
    New,
}

/// One comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Comment {
    pub id: String,
    /// The file's path on the side the comment is on.
    pub path: String,
    pub side: Side,
    /// The lines it was written on, from 1.
    pub first: usize,
    pub last: usize,
    /// Their text then: what the comment follows.
    pub on: Vec<String>,
    /// Markdown.
    pub text: String,
    /// When it was written, in milliseconds since 1970.
    pub created: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub edited: Option<u64>,
    #[serde(default)]
    pub done: bool,
    /// The agent whose finding it was kept from; `None` when the user
    /// wrote it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
}

/// Where a comment shows in a version of its file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// On its lines, here or where they moved to.
    At { first: usize, last: usize },
    /// Its lines are not found again: where they were, as far as the
    /// file goes.
    Outdated { first: usize, last: usize },
}

impl Comment {
    /// Where the comment shows among `lines`, one side of its file.
    ///
    /// Its lines where they were win; moved, the place nearest to where
    /// they were.
    pub fn place(&self, lines: &[String]) -> Place {
        place(self.first, self.last, &self.on, lines)
    }

    /// Whether it is on the file at `path`, which was at `old_path`
    /// before a rename.
    pub fn is_on(&self, path: &str, old_path: Option<&str>) -> bool {
        self.path == path || old_path == Some(self.path.as_str())
    }
}

/// Where what was written on lines `first..=last`, whose text was `on`,
/// shows among `lines`: a comment, or an agent's finding.
pub fn place(first: usize, last: usize, on: &[String], lines: &[String]) -> Place {
    let count = on.len();
    let found = |start: usize| {
        count > 0 && start + count <= lines.len() && lines[start..start + count] == on[..]
    };
    let was = first.saturating_sub(1);
    if found(was) {
        return Place::At { first, last };
    }
    // Moved: found again once, it is there. Found in several places,
    // nothing tells which: it is not moved to any. Lines that say
    // nothing of their own (`}`, a blank line) are never taken for the
    // same lines elsewhere: the file holds others like them.
    if !on
        .iter()
        .any(|line| line.chars().any(char::is_alphanumeric))
    {
        return outdated(first, last, lines);
    }
    let mut elsewhere = (0..lines.len()).filter(|start| found(*start));
    match (elsewhere.next(), elsewhere.next()) {
        (Some(start), None) => Place::At {
            first: start + 1,
            last: start + count,
        },
        _ => outdated(first, last, lines),
    }
}

/// Where lines no longer found were, as far as the file goes.
fn outdated(first: usize, last: usize, lines: &[String]) -> Place {
    let end = lines.len().max(1);
    Place::Outdated {
        first: first.clamp(1, end),
        last: last.clamp(1, end),
    }
}

/// The file's content: `{"reviews": {"main...topic": [{…}]}}`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    reviews: BTreeMap<String, Vec<Comment>>,
}

/// One review's comments in one repository.
pub struct Comments {
    file: PathBuf,
    review: String,
    comments: Vec<Comment>,
}

impl Comments {
    /// The comments of `review` (`main...topic`) in the repository whose
    /// git folder is `git_dir`, kept in its common git folder: every
    /// worktree sees them. A file missing or not understood means no
    /// comment.
    pub fn load(git_dir: &Path, review: &str) -> Comments {
        let file = store::shared(git_dir).join("scry").join("comments.json");
        let comments = store::read::<Stored>(&file)
            .unwrap_or_default()
            .reviews
            .remove(review)
            .unwrap_or_default();
        Comments {
            file,
            review: review.to_string(),
            comments,
        }
    }

    /// In the order they were written.
    pub fn all(&self) -> &[Comment] {
        &self.comments
    }

    /// Those on the file at `path`.
    pub fn on<'a>(&'a self, path: &'a str) -> impl Iterator<Item = &'a Comment> {
        self.on_file(path, None)
    }

    /// Those on the file at `path`, which was at `old_path` before: a
    /// comment written before the file was renamed follows it.
    pub fn on_file<'a>(
        &'a self,
        path: &'a str,
        old_path: Option<&'a str>,
    ) -> impl Iterator<Item = &'a Comment> {
        self.comments
            .iter()
            .filter(move |comment| comment.is_on(path, old_path))
    }

    /// Writes a comment on lines `first...last` of `path`, whose text is
    /// `on`, and gives its id.
    pub fn add(
        &mut self,
        path: &str,
        side: Side,
        first: usize,
        on: Vec<String>,
        text: &str,
        now: u64,
    ) -> io::Result<String> {
        self.add_from(path, side, first, on, text, now, None)
    }

    /// The same, for a comment kept from a finding of the agent `from`.
    #[allow(clippy::too_many_arguments)]
    pub fn add_from(
        &mut self,
        path: &str,
        side: Side,
        first: usize,
        on: Vec<String>,
        text: &str,
        now: u64,
        from: Option<String>,
    ) -> io::Result<String> {
        let mut made = String::new();
        self.change(|comments| {
            // The time, and a place among those of the same instant.
            let mut id = format!("c{now:x}");
            let mut again = 1;
            while comments.iter().any(|comment| comment.id == id) {
                again += 1;
                id = format!("c{now:x}-{again}");
            }
            made = id.clone();
            comments.push(Comment {
                id,
                path: path.to_string(),
                side,
                first,
                last: first + on.len().max(1) - 1,
                on,
                text: text.trim().to_string(),
                created: now,
                edited: None,
                done: false,
                from,
            });
        })?;
        Ok(made)
    }

    pub fn edit(&mut self, id: &str, text: &str, now: u64) -> io::Result<()> {
        self.change(|comments| {
            if let Some(comment) = comments.iter_mut().find(|comment| comment.id == id) {
                comment.text = text.trim().to_string();
                comment.edited = Some(now);
            }
        })
    }

    pub fn delete(&mut self, id: &str) -> io::Result<()> {
        self.change(|comments| comments.retain(|comment| comment.id != id))
    }

    pub fn set_done(&mut self, id: &str, done: bool) -> io::Result<()> {
        self.change(|comments| {
            if let Some(comment) = comments.iter_mut().find(|comment| comment.id == id) {
                comment.done = done;
            }
        })
    }

    /// The file is read again first: another window may have written
    /// other comments since.
    /// A file that cannot be read is not written over: these drafts are
    /// kept nowhere else. What is in memory changes once written.
    fn change(&mut self, change: impl FnOnce(&mut Vec<Comment>)) -> io::Result<()> {
        let review = self.review.clone();
        self.comments = store::update(&self.file, |stored: &mut Stored| {
            let mut comments = stored.reviews.remove(&review).unwrap_or_default();
            change(&mut comments);
            if !comments.is_empty() {
                stored.reviews.insert(review, comments.clone());
            }
            comments
        })?;
        Ok(())
    }
}

/// Why a comment was not deleted, or not wholly.
#[derive(Debug)]
pub enum DeleteError {
    /// The comment is still there.
    NotDeleted(io::Error),
    /// The comment is gone, but what hung on it may be left: the
    /// finding it was kept from, still marked as kept, or what was asked
    /// of the agent about it.
    LeftBehind(io::Error),
}

impl std::fmt::Display for DeleteError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            DeleteError::NotDeleted(error) => {
                write!(f, "The comment could not be deleted: {error}")
            }
            DeleteError::LeftBehind(error) => write!(
                f,
                "The comment was deleted, but what the agent was told of it could not be undone: {error}"
            ),
        }
    }
}

impl std::error::Error for DeleteError {}

/// Deletes the comment `id` of `review` in the repository whose git
/// folder is `git_dir`, with what hangs on it: a finding it was kept
/// from is a proposal again, to keep or dismiss, and what was asked of
/// the agent about it goes, since an ask still waiting would be answered
/// for nobody. Each of those is tried even when another fails.
pub fn delete(git_dir: &Path, review: &str, id: &str) -> Result<(), DeleteError> {
    Comments::load(git_dir, review)
        .delete(id)
        .map_err(DeleteError::NotDeleted)?;
    let advice = AdviceStore::new(git_dir);
    let undone = [
        ReviewStore::new(git_dir).unkeep(review, id),
        advice.forget(review, Kind::Opinion, id),
        advice.forget(review, Kind::Plan, id),
    ];
    match undone.into_iter().find_map(Result::err) {
        Some(error) => Err(DeleteError::LeftBehind(error)),
        None => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn lines(text: &[&str]) -> Vec<String> {
        text.iter().map(|line| line.to_string()).collect()
    }

    fn comment(first: usize, on: &[&str]) -> Comment {
        Comment {
            id: String::from("c1"),
            path: String::from("a.rs"),
            side: Side::New,
            first,
            last: first + on.len() - 1,
            on: lines(on),
            text: String::from("Why?"),
            created: 1,
            edited: None,
            done: false,
            from: None,
        }
    }

    /// A comment stays on its lines, follows them when lines come or go
    /// above, and is outdated once they changed.
    #[test]
    fn a_comment_follows_its_lines() {
        let written = comment(2, &["let a = 1;", "let b = 2;"]);
        let same = lines(&["fn main() {", "let a = 1;", "let b = 2;", "}"]);
        assert_eq!(written.place(&same), Place::At { first: 2, last: 3 });

        let pushed = lines(&["// new", "", "fn main() {", "let a = 1;", "let b = 2;", "}"]);
        assert_eq!(written.place(&pushed), Place::At { first: 4, last: 5 });

        let changed = lines(&["fn main() {", "let a = 1;", "let b = 3;", "}"]);
        assert_eq!(
            written.place(&changed),
            Place::Outdated { first: 2, last: 3 }
        );
    }

    /// Lines found twice: the comment stays on its own place when that
    /// is one of them; moved, nothing tells which it is, and it is
    /// outdated where it was rather than on lines it was not written on.
    #[test]
    fn lines_found_twice_elsewhere_are_not_the_comment_s() {
        let written = comment(6, &["}"]);
        let twice = lines(&["a {", "}", "b {", "x", "y", "}", "z"]);
        assert_eq!(written.place(&twice), Place::At { first: 6, last: 6 });

        let moved = lines(&["a {", "}", "b {", "x", "y", "more", "more", "}", "z"]);
        assert_eq!(written.place(&moved), Place::Outdated { first: 6, last: 6 });
        // The review's case: `}` on line 6 became `} else {`.
        let changed = lines(&["a {", "}", "b {", "x", "y", "} else {", "z"]);
        assert_eq!(
            written.place(&changed),
            Place::Outdated { first: 6, last: 6 }
        );
        // Found once elsewhere, a line that says something moved there;
        // found twice, it is outdated.
        let said = comment(3, &["let total = 0;"]);
        let once = lines(&["a {", "x", "y", "let total = 0;", "z"]);
        assert_eq!(said.place(&once), Place::At { first: 4, last: 4 });
        let twice = lines(&["let total = 0;", "x", "y", "let total = 0;"]);
        assert_eq!(said.place(&twice), Place::Outdated { first: 3, last: 3 });
        // A brace and a blank line say nothing: never moved.
        let brace = comment(2, &["}", ""]);
        let shifted = lines(&["a", "b", "}", ""]);
        assert_eq!(brace.place(&shifted), Place::Outdated { first: 2, last: 3 });
        assert_eq!(
            brace.place(&lines(&["a", "}", ""])),
            Place::At { first: 2, last: 3 }
        );
    }

    /// A comment written before its file was renamed is on it after.
    #[test]
    fn a_comment_follows_its_file_across_a_rename() {
        let mut written = comment(1, &["x"]);
        written.path = String::from("a.txt");
        assert!(written.is_on("a.txt", None));
        assert!(written.is_on("b.txt", Some("a.txt")));
        assert!(!written.is_on("b.txt", None));
        assert!(!written.is_on("b.txt", Some("c.txt")));
    }

    /// Lines moved down to the end of the file are found there.
    #[test]
    fn a_comment_follows_its_lines_to_the_end_of_the_file() {
        let written = comment(1, &["let a = 1;", "let b = 2;"]);
        let moved = lines(&[
            "// one",
            "// two",
            "// three",
            "// four",
            "let a = 1;",
            "let b = 2;",
        ]);
        assert_eq!(written.place(&moved), Place::At { first: 5, last: 6 });
    }

    /// Comments written in the same instant each have their own id.
    #[test]
    fn comments_of_one_instant_have_ids_of_their_own() {
        let folder = tempfile::tempdir().unwrap();
        let mut comments = Comments::load(folder.path(), "main...topic");
        let ids: Vec<String> = (0..3)
            .map(|_| {
                comments
                    .add("a.rs", Side::New, 1, lines(&["a"]), "Why?", 100)
                    .unwrap()
            })
            .collect();
        assert!(
            ids[0] != ids[1] && ids[1] != ids[2] && ids[0] != ids[2],
            "{ids:?}"
        );
    }

    /// In a file that got shorter, or empty, an outdated comment stays
    /// within the file.
    #[test]
    fn an_outdated_comment_stays_within_the_file() {
        let written = comment(9, &["gone", "too"]);
        assert_eq!(
            written.place(&lines(&["a", "b", "c"])),
            Place::Outdated { first: 3, last: 3 }
        );
        assert_eq!(written.place(&[]), Place::Outdated { first: 1, last: 1 });
    }

    /// Comments are kept per review under the git folder; they are
    /// edited, marked done and deleted by id, and another window's
    /// comments are kept.
    #[test]
    fn comments_are_kept_per_review() {
        let folder = tempfile::tempdir().unwrap();
        let mut comments = Comments::load(folder.path(), "main...topic");
        let first = comments
            .add("a.rs", Side::New, 2, lines(&["let a = 1;"]), " Why? ", 100)
            .unwrap();
        let second = comments
            .add("a.rs", Side::Old, 5, lines(&["x", "y"]), "And this?", 100)
            .unwrap();
        assert_ne!(first, second);
        assert_eq!(comments.all()[0].text, "Why?");
        assert_eq!((comments.all()[1].first, comments.all()[1].last), (5, 6));

        // Another window writes one, in this review and in another.
        let mut other = Comments::load(folder.path(), "main...topic");
        other
            .add("b.rs", Side::New, 1, lines(&["b"]), "Third", 200)
            .unwrap();
        Comments::load(folder.path(), "main...other")
            .add("a.rs", Side::New, 1, lines(&["a"]), "Elsewhere", 300)
            .unwrap();

        comments.edit(&first, "Why not?", 400).unwrap();
        comments.set_done(&second, true).unwrap();
        let read = Comments::load(folder.path(), "main...topic");
        assert_eq!(read.all().len(), 3);
        assert_eq!(read.all()[0].text, "Why not?");
        assert_eq!(read.all()[0].edited, Some(400));
        assert!(read.all()[1].done);
        assert_eq!(read.on("a.rs").count(), 2);

        comments.delete(&first).unwrap();
        assert_eq!(Comments::load(folder.path(), "main...topic").all().len(), 2);
        assert_eq!(Comments::load(folder.path(), "main...other").all().len(), 1);
        assert!(folder.path().join("scry/comments.json").exists());
    }

    /// A file that cannot be understood is left as it is: writing a
    /// comment then would lose every other one.
    #[test]
    fn a_file_not_understood_is_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let mut comments = Comments::load(folder.path(), "main...topic");
        comments
            .add("a.rs", Side::New, 2, lines(&["let a = 1;"]), "Why?", 100)
            .unwrap();
        let file = folder.path().join("scry/comments.json");
        let cut = &fs::read(&file).unwrap()[..40];
        fs::write(&file, cut).unwrap();
        assert!(
            comments
                .add("a.rs", Side::New, 3, lines(&["x"]), "More", 200)
                .is_err()
        );
        assert_eq!(fs::read(&file).unwrap(), cut);
    }

    /// Deleted, a comment takes what hangs on it along: the finding it
    /// was kept from is a proposal again, what was asked of the agent
    /// about it goes. Another comment's keeps its own.
    #[test]
    #[cfg(unix)]
    fn a_deleted_comment_takes_what_hangs_on_it_along() {
        use crate::advice::{Advice, Verdict};
        use crate::agent_review::State;
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let review = "main...topic";
        let mut comments = Comments::load(dir.path(), review);
        let first = comments
            .add("a.rs", Side::New, 1, lines(&["one"]), "Why?", 1)
            .unwrap();
        let second = comments
            .add("a.rs", Side::New, 2, lines(&["two"]), "And this?", 2)
            .unwrap();
        let findings = ReviewStore::new(dir.path());
        findings.keep(review, "F1", &first).unwrap();
        findings.keep(review, "F2", &second).unwrap();
        let advice = AdviceStore::new(dir.path());
        let answer = |text: &str| Advice {
            id: String::from("O1"),
            by: String::from("claude-code"),
            at: 3,
            text: text.to_string(),
            failed: false,
            verdict: Some(Verdict::Agree),
            state: None,
        };
        for (kind, subject) in [
            (Kind::Opinion, &first),
            (Kind::Plan, &first),
            (Kind::Opinion, &second),
        ] {
            advice.give(review, kind, subject, answer("Yes")).unwrap();
        }

        delete(dir.path(), review, &first).unwrap();
        let left = Comments::load(dir.path(), review);
        assert_eq!(left.all().len(), 1);
        assert_eq!(left.all()[0].id, second);
        assert_eq!(findings.asked(review).state("F1"), State::Pending);
        assert_eq!(findings.asked(review).state("F2"), State::Kept);
        assert!(advice.answer(review, Kind::Opinion, &first).is_none());
        assert!(advice.answer(review, Kind::Plan, &first).is_none());
        assert!(advice.answer(review, Kind::Opinion, &second).is_some());

        // The findings cannot be written: the comment goes all the same,
        // with what was asked about it, and that is said.
        let locked = |folder: &Path, mode: u32| {
            fs::set_permissions(folder, fs::Permissions::from_mode(mode)).unwrap();
        };
        locked(findings.folder(), 0o555);
        let failed = delete(dir.path(), review, &second);
        locked(findings.folder(), 0o755);
        assert!(
            matches!(failed, Err(DeleteError::LeftBehind(_))),
            "{failed:?}"
        );
        assert!(failed.unwrap_err().to_string().starts_with(
            "The comment was deleted, but what the agent was told of it could not be undone: "
        ));
        assert!(Comments::load(dir.path(), review).all().is_empty());
        assert!(advice.answer(review, Kind::Opinion, &second).is_none());
        assert_eq!(findings.asked(review).state("F2"), State::Kept);

        // The comments cannot be written: nothing is undone.
        let third = Comments::load(dir.path(), review)
            .add("a.rs", Side::New, 3, lines(&["three"]), "Here?", 4)
            .unwrap();
        findings.keep(review, "F3", &third).unwrap();
        let folder = store::shared(dir.path()).join("scry");
        locked(&folder, 0o555);
        let refused = delete(dir.path(), review, &third);
        locked(&folder, 0o755);
        assert!(
            matches!(refused, Err(DeleteError::NotDeleted(_))),
            "{refused:?}"
        );
        assert!(
            refused
                .unwrap_err()
                .to_string()
                .starts_with("The comment could not be deleted: ")
        );
        assert_eq!(Comments::load(dir.path(), review).all().len(), 1);
        assert_eq!(findings.asked(review).state("F3"), State::Kept);
    }
}
