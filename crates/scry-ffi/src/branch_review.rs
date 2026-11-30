//! The review of a local branch, for the app: what the sheet proposes,
//! the branch's commits, each range as a `ChangeSet`, and what was read.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use scry_core::branch_review::{self, CommitFiles, Range, Review, Ring};
use scry_core::file_blame;
use scry_core::git::{GitCli, GitError};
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

fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs() as i64)
}

/// The repository holding `path`, with a git that runs at its root.
fn repository(path: &str) -> Result<(GitCli, PathBuf), ScryError> {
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
        Ok(Arc::new(BranchReview {
            git_dir: scry_core::asks::git_dir(&git).unwrap_or_default(),
            git,
            root,
            review: Arc::new(review),
            files: Mutex::new(CommitFiles::default()),
        }))
    }

    pub fn info(&self) -> BranchReviewInfo {
        let now = now();
        BranchReviewInfo {
            repository: folder_name(&self.root),
            root: self.root.display().to_string(),
            branch: self.review.branch.clone(),
            base: self.review.base.clone(),
            merge_base: self.review.merge_base_short.clone(),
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

    /// Whether the branch or the base moved since the review was read:
    /// the commits listed are then no longer the branch's.
    pub fn moved(&self) -> bool {
        match Review::open(&self.git, &self.review.branch, &self.review.base) {
            Ok(now) => now != *self.review,
            Err(_) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    fn git(dir: &std::path::Path, args: &[&str]) {
        let status = Command::new("git")
            .current_dir(dir)
            .args(["-c", "commit.gpgsign=false", "-c", "user.name=Scry Test"])
            .args(["-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap()
            .status;
        assert!(status.success(), "git {args:?}");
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
            review.normalized(BranchRange::Commits { first: 5, end: 0 }),
            BranchRange::Commits { first: 0, end: 1 }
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
}
