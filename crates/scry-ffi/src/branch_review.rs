//! The review of a local branch, for the app: what the sheet proposes,
//! the branch's commits, each range as a `ChangeSet`, and what was read.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use scry_core::branch_review::{self, CommitFiles, Range, Review, Ring};
use scry_core::file_blame;
use scry_core::git::{GitCli, GitError};
use scry_core::last_review;
use scry_core::overview;

use crate::ScryError;
use crate::changes::ChangeSet;

/// A branch the sheet offers.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchChoice {
    pub name: String,
    /// The branch checked out.
    pub current: bool,
    pub remote: bool,
}

/// What the sheet starts from.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchOptions {
    /// The repository folder's name.
    pub repository: String,
    pub root: String,
    /// The current branch first.
    pub branches: Vec<BranchChoice>,
    /// The branch to review: the current one, or the first listed on a
    /// detached HEAD; `None` in a repository with no branch.
    pub branch: Option<String>,
}

/// What the sheet says of one branch against one base.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchSummary {
    /// The merge base's short id.
    pub merge_base: String,
    /// "3 d", as the blame gutter says ages.
    pub merge_base_age: String,
    /// Commits the base has that the branch has not.
    pub base_ahead: u32,
    pub commits: u32,
    /// Who wrote the commits, the one with the most first.
    pub authors: Vec<String>,
    pub files: u32,
    pub added: u32,
    pub removed: u32,
}

/// One commit of the reviewed branch.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchCommit {
    pub id: String,
    pub short_id: String,
    pub subject: String,
    pub author: String,
    /// "6 d".
    pub age: String,
    pub files: u32,
    /// A merge: listed, and never read alone.
    pub merge: bool,
}

/// The review's two ends and its commits, oldest first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchReviewInfo {
    pub repository: String,
    pub root: String,
    pub branch: String,
    pub base: String,
    pub merge_base: String,
    pub commits: Vec<BranchCommit>,
    /// The pull request the review reads; `None` for a local branch.
    #[uniffi(default = None)]
    pub pull: Option<ReviewedPull>,
}

/// A review the user started on GitHub and has not submitted.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PendingReview {
    /// Its page on GitHub, where it is submitted or discarded.
    pub url: String,
    /// How many comments wait in it.
    pub comments: u32,
}

/// The pull request a review reads.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReviewedPull {
    pub number: u32,
    pub title: String,
    /// Its page on GitHub.
    pub url: String,
    /// Threads on lines of the code, and those not resolved.
    pub threads: u32,
    pub open_threads: u32,
    /// The user's login on GitHub: who a review is posted as.
    #[uniffi(default = "")]
    pub viewer: String,
    /// The user opened it: they comment on it, and neither approve it
    /// nor request changes.
    #[uniffi(default = false)]
    pub mine: bool,
    /// The review the user started on GitHub and has not submitted:
    /// while it waits, nothing is posted from Scry.
    #[uniffi(default = None)]
    pub pending: Option<PendingReview>,
}

/// Which commits are read, by place among the review's, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum BranchRange {
    All,
    Commit {
        at: u32,
    },
    /// From `first` to `end`, both included.
    Commits {
        first: u32,
        end: u32,
    },
}

impl From<BranchRange> for Range {
    fn from(range: BranchRange) -> Range {
        match range {
            BranchRange::All => Range::All,
            BranchRange::Commit { at } => Range::Commit(at as usize),
            BranchRange::Commits { first, end } => Range::Commits(first as usize, end as usize),
        }
    }
}

impl From<Range> for BranchRange {
    fn from(range: Range) -> BranchRange {
        match range {
            Range::All => BranchRange::All,
            Range::Commit(at) => BranchRange::Commit { at: at as u32 },
            Range::Commits(first, end) => BranchRange::Commits {
                first: first as u32,
                end: end as u32,
            },
        }
    }
}

/// How much of a commit was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum BranchRing {
    Empty,
    Part,
    Full,
}

/// What was read of the review, commit by commit.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct BranchProgress {
    /// One ring per commit, in the review's order.
    pub commits: Vec<BranchRing>,
    /// The files of all changes, by path, viewed in every commit that
    /// touched them: they count as viewed in all changes.
    pub viewed_by_commits: Vec<String>,
}

/// What is new since the user's last review.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum SinceReview {
    /// No review is remembered.
    Never,
    /// Every commit was read.
    Nothing,
    /// The commits from `LastReview::first` on are new.
    New,
    /// The branch was rewritten and the commits read then are gone.
    Unknown,
}

/// The user's last review of the branch, against what it holds now.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct LastReview {
    pub state: SinceReview,
    /// With `New`: the place of the first commit not read, from 0.
    pub first: u32,
    /// How many commits were not read.
    pub new_commits: u32,
    /// The branch was rebased or force-pushed since: its commits were
    /// matched to those read by what they change.
    pub rebased: bool,
    /// "2 d"; empty with `Never`.
    pub age: String,
    /// It is a review given on GitHub, not one marked in Scry.
    pub on_github: bool,
    /// For each commit, whether it was read then.
    pub read: Vec<bool>,
}

pub(crate) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// The repository holding `path`, with a git that runs at its root.
pub(crate) fn repository(path: &str) -> Result<(GitCli, PathBuf), ScryError> {
    let probe = GitCli::discover(PathBuf::from(path));
    let root = overview::root(&probe).map_err(|error| match error {
        GitError::Spawn(_) => ScryError::from(error),
        _ => ScryError::NotARepository {
            message: format!("{path} is not in a git repository."),
        },
    })?;
    Ok((GitCli::discover(root.clone()), root))
}

fn folder_name(root: &std::path::Path) -> String {
    root.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The branches of the repository holding `path`, and the one a review
/// would read.
#[uniffi::export]
pub fn branch_options(path: String) -> Result<BranchOptions, ScryError> {
    let (git, root) = repository(&path)?;
    let branches = branch_review::branches(&git)?;
    let branch = branches
        .iter()
        .find(|branch| branch.current)
        .or(branches.first())
        .map(|branch| branch.name.clone());
    Ok(BranchOptions {
        repository: folder_name(&root),
        root: root.display().to_string(),
        branches: branches
            .into_iter()
            .map(|branch| BranchChoice {
                name: branch.name,
                current: branch.current,
                remote: branch.remote,
            })
            .collect(),
        branch,
    })
}

/// The branch checked out in a repository, with commits of its own.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ReviewableBranch {
    pub branch: String,
    pub base: String,
    pub commits: u32,
}

/// What a review would read in the repository holding `path` as it is
/// now: the branch checked out against the base git suggests, when it
/// has commits of its own.
#[uniffi::export]
pub fn reviewable_branch(path: String) -> Option<ReviewableBranch> {
    let (git, _) = repository(&path).ok()?;
    let waiting = branch_review::waiting(&git)?;
    Some(ReviewableBranch {
        branch: waiting.branch,
        base: waiting.base,
        commits: waiting.commits as u32,
    })
}

/// The base git suggests for `branch` in the repository holding `path`.
#[uniffi::export]
pub fn suggested_base(path: String, branch: String) -> Option<String> {
    let (git, _) = repository(&path).ok()?;
    branch_review::suggested_base(&git, &branch)
}

/// What a review of `branch` against `base` would read.
#[uniffi::export]
pub fn branch_summary(
    path: String,
    branch: String,
    base: String,
) -> Result<BranchSummary, ScryError> {
    let (git, root) = repository(&path)?;
    let review = Review::open(&git, &branch, &base)?;
    let summary = review.summary(&git, &root)?;
    Ok(BranchSummary {
        merge_base: summary.merge_base,
        merge_base_age: file_blame::short_age(summary.merge_base_time, now()),
        base_ahead: summary.base_ahead as u32,
        commits: summary.commits as u32,
        authors: summary.authors,
        files: summary.files as u32,
        added: summary.added as u32,
        removed: summary.removed as u32,
    })
}

/// A branch being reviewed against a base.
#[derive(uniffi::Object)]
pub struct BranchReview {
    git: GitCli,
    root: PathBuf,
    /// Empty when git could not tell: nothing is then marked viewed.
    git_dir: PathBuf,
    review: Arc<Review>,
    /// The files of the commits read so far: a commit does not change.
    files: Mutex<CommitFiles>,
}

impl BranchReview {
    /// `review`, read in the repository at `root`.
    pub(crate) fn of(git: GitCli, root: PathBuf, review: Review) -> Arc<BranchReview> {
        Arc::new(BranchReview {
            git_dir: scry_core::asks::git_dir(&git).unwrap_or_default(),
            git,
            root,
            review: Arc::new(review),
            files: Mutex::new(CommitFiles::default()),
        })
    }
}

#[uniffi::export]
impl BranchReview {
    /// Reads `branch` against `base` in the repository holding `path`.
    #[uniffi::constructor]
    pub fn open(
        path: String,
        branch: String,
        base: String,
    ) -> Result<Arc<BranchReview>, ScryError> {
        let (git, root) = repository(&path)?;
        let review = Review::open(&git, &branch, &base)?;
        Ok(BranchReview::of(git, root, review))
    }

    pub fn info(&self) -> BranchReviewInfo {
        let now = now();
        BranchReviewInfo {
            repository: folder_name(&self.root),
            root: self.root.display().to_string(),
            branch: self.review.branch_name().to_string(),
            base: self.review.base_name().to_string(),
            merge_base: self.review.merge_base_short.clone(),
            pull: self.review.pull.as_ref().map(|pull| ReviewedPull {
                number: pull.number,
                title: pull.title.clone(),
                url: pull.url.clone(),
                threads: pull.threads.len() as u32,
                open_threads: pull
                    .threads
                    .iter()
                    .filter(|thread| !thread.resolved)
                    .count() as u32,
                viewer: pull.viewer.clone(),
                mine: pull.mine,
                pending: pull.pending.as_ref().map(|pending| PendingReview {
                    url: pending.url.clone(),
                    comments: pending.comments as u32,
                }),
            }),
            commits: self
                .review
                .commits
                .iter()
                .map(|commit| BranchCommit {
                    id: commit.id.clone(),
                    short_id: commit.short_id.clone(),
                    subject: commit.subject.clone(),
                    author: commit.author.clone(),
                    age: file_blame::short_age(commit.time, now),
                    files: commit.files as u32,
                    merge: commit.merge,
                })
                .collect(),
        }
    }

    /// `range` with its ends in order and inside the review's commits.
    pub fn normalized(&self, range: BranchRange) -> BranchRange {
        Range::from(range).within(self.review.commits.len()).into()
    }

    /// What `range` changes: the Changes window reads it.
    pub fn changes(&self, range: BranchRange) -> Arc<ChangeSet> {
        ChangeSet::of_review(
            self.git.clone(),
            self.root.clone(),
            self.git_dir.clone(),
            self.review.clone(),
            range.into(),
        )
    }

    /// The commit to read after `range`, or before it; `None` at the
    /// branch's ends.
    pub fn step(&self, range: BranchRange, forward: bool) -> Option<u32> {
        self.review.step(range.into(), forward).map(|at| at as u32)
    }

    /// What was read of each commit, from the "Viewed" marks.
    pub fn progress(&self) -> BranchProgress {
        let mut files = self
            .files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let progress = branch_review::progress(
            &self.git,
            &self.root,
            &self.git_dir,
            &self.review,
            &mut files,
        );
        BranchProgress {
            commits: progress
                .commits
                .into_iter()
                .map(|ring| match ring {
                    Ring::Empty => BranchRing::Empty,
                    Ring::Part => BranchRing::Part,
                    Ring::Full => BranchRing::Full,
                })
                .collect(),
            viewed_by_commits: progress.viewed_by_commits,
        }
    }

    /// The user's last review against the branch as it is: the later of
    /// the one marked in Scry and, for a pull request, the one given on
    /// GitHub.
    pub fn last_review(&self) -> LastReview {
        let commits = self.review.commits.len();
        let never = LastReview {
            state: SinceReview::Never,
            first: 0,
            new_commits: 0,
            rebased: false,
            age: String::new(),
            on_github: false,
            read: vec![false; commits],
        };
        let kept = (!self.git_dir.as_os_str().is_empty())
            .then(|| last_review::Store::new(&self.git_dir).get(&self.review.key(Range::All)))
            .flatten();
        let given = self
            .review
            .pull
            .as_ref()
            .and_then(|pull| pull.reviewed.clone());
        let (tip, read_then, seconds, on_github) = match (kept, given) {
            (Some(kept), Some((_, time))) if (kept.at / 1000) as i64 >= time => {
                (kept.tip, kept.commits, (kept.at / 1000) as i64, false)
            }
            (_, Some((commit, time))) => (commit, Vec::new(), time, true),
            (Some(kept), None) => (kept.tip, kept.commits, (kept.at / 1000) as i64, false),
            (None, None) => return never,
        };
        let standing = last_review::since(&self.git, &self.review, &tip, &read_then);
        let (state, first, rebased) = match standing.since {
            last_review::Since::Nothing { rebased } => (SinceReview::Nothing, 0, rebased),
            last_review::Since::From { first, rebased } => (SinceReview::New, first, rebased),
            last_review::Since::Unknown => (SinceReview::Unknown, 0, true),
        };
        LastReview {
            state,
            first: first as u32,
            new_commits: standing.read.iter().filter(|read| !**read).count() as u32,
            rebased,
            age: file_blame::short_age(seconds, now()),
            on_github,
            read: standing.read,
        }
    }

    /// Mark as Reviewed: remembers the branch's last commit, and what
    /// each of its commits changes, as read.
    pub fn mark_reviewed(&self) -> Result<(), ScryError> {
        if self.git_dir.as_os_str().is_empty() {
            return Err(ScryError::Refused {
                message: String::from("A review is remembered in a git repository."),
            });
        }
        mark_reviewed(&self.git, &self.git_dir, &self.review)
            .map_err(|error| crate::failed(format!("The review could not be remembered: {error}")))
    }

    /// Forgets the review marked in Scry; one given on GitHub stays.
    pub fn forget_reviewed(&self) -> Result<(), ScryError> {
        if self.git_dir.as_os_str().is_empty() {
            return Ok(());
        }
        last_review::Store::new(&self.git_dir)
            .forget(&self.review.key(Range::All))
            .map_err(|error| crate::failed(format!("The review could not be forgotten: {error}")))
    }

    /// Whether the branch or the base moved since the review was read:
    /// the commits listed are then no longer the branch's. A pull
    /// request's ends move when it is fetched again.
    pub fn moved(&self) -> bool {
        match Review::open(&self.git, &self.review.branch, &self.review.base) {
            Ok(mut now) => {
                now.pull = self.review.pull.clone();
                now != *self.review
            }
            Err(_) => true,
        }
    }
}

/// Remembers `review`, as it is now, as read.
pub(crate) fn mark_reviewed(
    git: &GitCli,
    git_dir: &std::path::Path,
    review: &Review,
) -> std::io::Result<()> {
    let record = last_review::record(git, review, crate::changes::millis());
    last_review::Store::new(git_dir).set(&review.key(Range::All), record)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn git(dir: &std::path::Path, args: &[&str]) {
        crate::test_repo::git(dir, args);
    }

    /// main, then feature with two commits on one file.
    fn repository() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet", "--initial-branch=main"]);
        fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
        git(root, &["add", "a.txt"]);
        git(root, &["commit", "--quiet", "-m", "start"]);
        git(root, &["checkout", "--quiet", "-b", "feature"]);
        fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();
        git(root, &["commit", "--quiet", "-am", "add three"]);
        fs::write(root.join("a.txt"), "one\ntwo\nTHREE\n").unwrap();
        git(root, &["commit", "--quiet", "-am", "shout three"]);
        dir
    }

    #[test]
    fn the_sheet_proposes_the_current_branch_against_the_default_one() {
        let dir = repository();
        let path = dir.path().display().to_string();
        let options = branch_options(path.clone()).unwrap();
        assert_eq!(options.branch.as_deref(), Some("feature"));
        assert_eq!(options.branches.len(), 2);
        assert_eq!(
            suggested_base(path.clone(), "feature".into()).as_deref(),
            Some("main")
        );
        let summary = branch_summary(path, "feature".into(), "main".into()).unwrap();
        assert_eq!((summary.commits, summary.files), (2, 1));
        assert_eq!(
            (summary.added, summary.removed, summary.base_ahead),
            (1, 0, 0)
        );
        assert_eq!(summary.authors, ["Scry Test"]);
        let waiting = reviewable_branch(dir.path().display().to_string()).unwrap();
        assert_eq!(
            (
                waiting.branch.as_str(),
                waiting.base.as_str(),
                waiting.commits
            ),
            ("feature", "main", 2)
        );
        assert_eq!(reviewable_branch(String::from("/no/such/folder")), None);
    }

    #[test]
    fn a_range_is_a_change_set_that_says_what_it_compares() {
        let dir = repository();
        let path = dir.path().display().to_string();
        let review = BranchReview::open(path, "feature".into(), "main".into()).unwrap();
        let info = review.info();
        assert_eq!(info.commits.len(), 2);
        assert_eq!(info.commits[0].subject, "add three");

        let all = review.changes(BranchRange::All);
        let header = all.header();
        assert!(header.review);
        assert_eq!(header.title, "Review · feature");
        assert_eq!(header.new_note, "all changes · 2 commits");
        assert!(!header.live);
        assert_eq!(all.files().unwrap().len(), 1);
        // The last commit is in the range: nothing comes later.
        assert!(all.changed_later(0).is_empty());

        // The first commit adds line 3, which the second rewrites.
        let first = review.changes(BranchRange::Commit { at: 0 });
        assert_eq!(first.header().new_note, "add three · commit 1 of 2");
        assert_eq!(first.files().unwrap().len(), 1);
        let later = first.changed_later(0);
        assert_eq!(later.len(), 1);
        assert_eq!((later[0].first, later[0].count, later[0].commit), (3, 1, 1));
        assert_eq!(later[0].short_id, info.commits[1].short_id);

        assert_eq!(review.step(BranchRange::All, true), Some(0));
        assert_eq!(review.step(BranchRange::Commit { at: 1 }, true), None);
        assert_eq!(
            review.normalized(BranchRange::Commits { first: 1, end: 0 }),
            BranchRange::Commits { first: 0, end: 1 }
        );
        // A commit the review does not have is not another one.
        assert_eq!(
            review.normalized(BranchRange::Commits { first: 5, end: 0 }),
            BranchRange::All
        );
    }

    /// A comment written in one commit is kept for the review: it shows
    /// on its lines there, is outdated in a range where they changed,
    /// and is edited, marked done and deleted from any range.
    #[test]
    fn a_comment_is_kept_for_the_review_and_follows_its_lines() {
        let dir = repository();
        let path = dir.path().display().to_string();
        let review = BranchReview::open(path.clone(), "feature".into(), "main".into()).unwrap();
        let first = review.changes(BranchRange::Commit { at: 0 });
        assert!(first.keeps_comments());
        first.files().unwrap();
        assert!(first.file_comments(0).is_empty());
        // Nothing to write on, or nothing written.
        assert!(first.add_comment(0, false, 3, 4, "Why?".into()).is_err());
        assert!(first.add_comment(0, false, 3, 3, "  ".into()).is_err());

        let id = first
            .add_comment(0, false, 3, 3, "Why three?".into())
            .unwrap();
        let placed = first.file_comments(0);
        assert_eq!(placed.len(), 1);
        assert_eq!(placed[0].comment.on, ["three"]);
        assert_eq!(
            (placed[0].first, placed[0].last, placed[0].outdated),
            (3, 3, false)
        );

        // The last commit shouts the line: the comment is outdated in
        // all changes, and stays where its line was.
        let all = review.changes(BranchRange::All);
        all.files().unwrap();
        let placed = all.file_comments(0);
        assert_eq!((placed[0].first, placed[0].outdated), (3, true));
        assert_eq!(all.review_comments().len(), 1);

        all.edit_comment(id.clone(), "Why not four?".into())
            .unwrap();
        all.set_comment_done(id.clone(), true).unwrap();
        let read = first.review_comments();
        assert_eq!(read[0].text, "Why not four?");
        assert!(read[0].done && read[0].edited.is_some());

        all.delete_comment(id).unwrap();
        assert!(first.review_comments().is_empty());

        // Outside a review there is nowhere to keep one.
        let plain = ChangeSet::open(path, false, None, Vec::new()).unwrap();
        assert!(!plain.keeps_comments());
        assert!(plain.add_comment(0, false, 1, 1, "x".into()).is_err());
    }

    /// The agent's review of a range: asked, answered from outside,
    /// its findings placed in each range, kept as a comment or
    /// dismissed, and stale once the branch moved.
    #[test]
    fn the_agent_s_findings_are_kept_or_dismissed() {
        use crate::{FindingSeverity, FindingState};
        use scry_core::agent_review::{Finding, ReviewAnswer, ReviewStore, Severity};
        use scry_core::comments::Side;

        let dir = repository();
        let path = dir.path().display().to_string();
        let review = BranchReview::open(path.clone(), "feature".into(), "main".into()).unwrap();
        let all = review.changes(BranchRange::All);
        all.files().unwrap();
        let state = all.agent_review();
        assert!(state.available && !state.watching);
        assert!(state.asked_at.is_none() && state.answer.is_none());

        let id = all.ask_review("All changes".into()).unwrap();
        assert!(id.starts_with('R'), "{id}");
        let state = all.agent_review();
        assert!(state.asked_at.is_some());
        assert_eq!(state.asked_range.as_deref(), Some("All changes"));

        let store = ReviewStore::new(&dir.path().join(".git"));
        let ask = store.open_ask(&id).unwrap().1;
        assert_eq!(
            (ask.branch.as_str(), ask.base.as_str()),
            ("feature", "main")
        );
        assert_eq!(ask.old.len(), 40);
        assert_eq!(ask.new, ask.tip);
        let found = [
            Finding::new(
                "a.txt",
                Side::New,
                3,
                vec!["THREE".into()],
                Severity::High,
                "Why shout?",
            ),
            Finding::new(
                "a.txt",
                Side::New,
                1,
                vec!["one".into()],
                Severity::Low,
                "One what?",
            ),
        ];
        store
            .give(
                "main...feature",
                &ReviewAnswer {
                    id: id.clone(),
                    by: String::from("claude-code 2.1.330"),
                    at: 50,
                    range: ask.range.clone(),
                    tip: ask.tip.clone(),
                    merge_base: ask.merge_base.clone(),
                    text: String::new(),
                    failed: false,
                    findings: found.to_vec(),
                    earlier: Vec::new(),
                },
            )
            .unwrap();

        let state = all.agent_review();
        assert!(state.asked_at.is_none());
        let answer = state.answer.unwrap();
        assert_eq!(
            (answer.by.as_str(), answer.by_name.as_str()),
            ("claude-code 2.1.330", "Claude Code")
        );
        assert!(!answer.stale && !answer.failed);
        assert_eq!(state.findings.len(), 2);
        assert_eq!(state.findings[0].severity, FindingSeverity::High);
        assert!(
            state
                .findings
                .iter()
                .all(|one| one.state == FindingState::Pending)
        );
        let placed = all.file_findings(0);
        assert_eq!((placed[0].first, placed[0].outdated), (3, false));

        // In the first commit the line is not shouted yet: outdated.
        let first = review.changes(BranchRange::Commit { at: 0 });
        first.files().unwrap();
        let placed = first.file_findings(0);
        assert_eq!((placed[0].first, placed[0].outdated), (3, true));
        assert_eq!((placed[1].first, placed[1].outdated), (1, false));

        // Kept: a comment of the user's, from the agent; twice is once.
        let comment = first.keep_finding(found[0].id.clone()).unwrap();
        assert_eq!(first.keep_finding(found[0].id.clone()).unwrap(), comment);
        let comments = all.review_comments();
        assert_eq!(comments.len(), 1);
        assert_eq!(comments[0].text, "Why shout?");
        assert_eq!(comments[0].from.as_deref(), Some("claude-code 2.1.330"));
        // The comment written and the finding not marked as kept, as
        // when the second write failed: kept again, it is the same
        // comment, not another.
        store.unkeep("main...feature", &comment).unwrap();
        assert_eq!(all.agent_review().findings[0].state, FindingState::Pending);
        assert_eq!(first.keep_finding(found[0].id.clone()).unwrap(), comment);
        assert_eq!(all.review_comments().len(), 1);
        assert_eq!(all.agent_review().findings[0].state, FindingState::Kept);
        all.dismiss_findings(vec![found[1].id.clone()]).unwrap();
        let states: Vec<FindingState> = all
            .agent_review()
            .findings
            .iter()
            .map(|one| one.state)
            .collect();
        assert_eq!(states, [FindingState::Kept, FindingState::Dismissed]);
        all.restore_finding(found[1].id.clone()).unwrap();
        assert_eq!(all.agent_review().findings[1].state, FindingState::Pending);
        assert!(all.keep_finding("F00000000".into()).is_err());

        // Its comment deleted, a kept finding is a proposal again, and
        // can be kept anew.
        all.delete_comment(comment.clone()).unwrap();
        assert_eq!(all.agent_review().findings[0].state, FindingState::Pending);
        let anew = first.keep_finding(found[0].id.clone()).unwrap();
        assert_eq!(all.review_comments().len(), 1);
        assert_eq!(all.review_comments()[0].id, anew);

        // A new answer: what the user had not decided on stays, marked
        // as from an earlier review, where it was in its file.
        let again = all.ask_review("All changes".into()).unwrap();
        let new = Finding::new(
            "a.txt",
            Side::New,
            2,
            vec!["two".into()],
            Severity::Medium,
            "Two of what?",
        );
        store
            .give(
                "main...feature",
                &ReviewAnswer {
                    id: again,
                    by: String::from("claude-code 2.1.330"),
                    at: 60,
                    range: ask.range.clone(),
                    tip: ask.tip.clone(),
                    merge_base: ask.merge_base.clone(),
                    text: String::new(),
                    failed: false,
                    findings: vec![new.clone()],
                    earlier: Vec::new(),
                },
            )
            .unwrap();
        let shown: Vec<(String, bool)> = all
            .agent_review()
            .findings
            .into_iter()
            .map(|one| (one.id, one.earlier))
            .collect();
        assert_eq!(
            shown,
            [(new.id.clone(), false), (found[1].id.clone(), true)]
        );
        let placed: Vec<(u32, bool)> = all
            .file_findings(0)
            .into_iter()
            .map(|one| (one.first, one.finding.earlier))
            .collect();
        assert_eq!(placed, [(2, false), (1, true)]);
        // An earlier finding is kept like the others.
        let late = all.keep_finding(found[1].id.clone()).unwrap();
        assert!(all.review_comments().iter().any(|one| one.id == late));

        // Asked again and taken back: the answer stays.
        all.ask_review("All changes".into()).unwrap();
        assert!(all.agent_review().asked_at.is_some());
        all.cancel_review().unwrap();
        let state = all.agent_review();
        assert!(state.asked_at.is_none() && state.answer.is_some());

        // The branch moves: the review is about an earlier one.
        fs::write(dir.path().join("a.txt"), "one\ntwo\nTHREE\nfour\n").unwrap();
        git(dir.path(), &["commit", "--quiet", "-am", "add four"]);
        let moved = BranchReview::open(path.clone(), "feature".into(), "main".into()).unwrap();
        assert!(
            moved
                .changes(BranchRange::All)
                .agent_review()
                .answer
                .unwrap()
                .stale
        );

        // Outside a review there is nothing to ask.
        let plain = ChangeSet::open(path, false, None, Vec::new()).unwrap();
        assert!(!plain.agent_review().available);
        assert!(plain.ask_review("All changes".into()).is_err());
    }

    #[test]
    fn viewing_a_commit_s_files_fills_its_ring() {
        let dir = repository();
        let path = dir.path().display().to_string();
        let review = BranchReview::open(path, "feature".into(), "main".into()).unwrap();
        assert_eq!(
            review.progress().commits,
            [BranchRing::Empty, BranchRing::Empty]
        );

        let first = review.changes(BranchRange::Commit { at: 0 });
        first.files().unwrap();
        first.set_viewed(0, true).unwrap();
        let progress = review.progress();
        assert_eq!(progress.commits, [BranchRing::Full, BranchRing::Empty]);
        assert!(progress.viewed_by_commits.is_empty());

        let second = review.changes(BranchRange::Commit { at: 1 });
        second.files().unwrap();
        second.set_viewed(0, true).unwrap();
        assert_eq!(review.progress().viewed_by_commits, ["a.txt"]);
        assert!(!review.moved());

        fs::write(dir.path().join("a.txt"), "one\n").unwrap();
        git(dir.path(), &["commit", "--quiet", "-am", "less"]);
        assert!(review.moved());
    }

    /// Marked as reviewed, a branch has nothing new; a commit more is
    /// new from its place; forgotten, no review is remembered.
    #[test]
    fn what_is_new_since_the_review_marked() {
        let dir = repository();
        let path = dir.path().display().to_string();
        let open = || BranchReview::open(path.clone(), "feature".into(), "main".into()).unwrap();
        let review = open();
        let never = review.last_review();
        assert_eq!(never.state, SinceReview::Never);
        assert_eq!(never.read, [false, false]);

        review.mark_reviewed().unwrap();
        let marked = review.last_review();
        assert_eq!(marked.state, SinceReview::Nothing);
        assert_eq!(
            (marked.new_commits, marked.rebased, marked.on_github),
            (0, false, false)
        );
        assert_eq!(marked.age, "now");

        fs::write(dir.path().join("a.txt"), "one\ntwo\nTHREE\nfour\n").unwrap();
        git(dir.path(), &["commit", "--quiet", "-am", "add four"]);
        let grown = open().last_review();
        assert_eq!(grown.state, SinceReview::New);
        assert_eq!((grown.first, grown.new_commits), (2, 1));
        assert_eq!(grown.read, [true, true, false]);

        // Rewritten: every commit is replayed by another committer, so
        // each has a new id and changes what it changed.
        git(
            dir.path(),
            &[
                "-c",
                "user.name=Someone Else",
                "rebase",
                "--quiet",
                "--force-rebase",
                "main",
            ],
        );
        let rewritten = open().last_review();
        assert_eq!(rewritten.state, SinceReview::New);
        assert!(rewritten.rebased);
        assert_eq!(rewritten.read, [true, true, false]);

        open().forget_reviewed().unwrap();
        assert_eq!(open().last_review().state, SinceReview::Never);
    }
}
