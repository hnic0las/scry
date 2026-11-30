//! A repository's pull requests on GitHub, for the app: the queue, one
//! pull request's page, its review, and its threads where they show in
//! the code. Read only.

use std::sync::Arc;

use scry_core::branch_review::{Pull, Review};
use scry_core::comments::{self, Place};
use scry_core::diff::{self, Marks};
use scry_core::file_blame;
use scry_core::pull_request::{
    self, CheckState, Decision, GhCli, Host, HostError, Listed, Side, State, Thread, Verdict, Why,
};

use crate::ScryError;
use crate::branch_review::{BranchReview, now, repository};
use crate::changes::ChangeSet;

impl From<HostError> for ScryError {
    fn from(error: HostError) -> ScryError {
        match error {
            HostError::Git(error) => ScryError::from(error),
            other => ScryError::Refused {
                message: other.to_string(),
            },
        }
    }
}

/// Why a pull request is in the queue.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PullWhy {
    ReviewRequested,
    Mine,
    Other,
}

/// What the reviews add up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PullDecision {
    None,
    Required,
    Approved,
    ChangesRequested,
}

/// Where checks stand, all together or one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PullCheckState {
    None,
    Pending,
    Passed,
    Failed,
    Skipped,
}

/// One pull request of the queue.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PullRow {
    pub number: u32,
    pub title: String,
    pub author: String,
    pub draft: bool,
    /// "3 d": since it last changed.
    pub age: String,
    pub base: String,
    pub head: String,
    pub added: u32,
    pub removed: u32,
    pub files: u32,
    pub commits: u32,
    pub decision: PullDecision,
    pub checks: PullCheckState,
    pub why: PullWhy,
}

/// The open pull requests of a repository.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullQueue {
    /// "acme/app".
    pub repository: String,
    /// The user's login on GitHub.
    pub viewer: String,
    /// Those asking for the user's review, then their own, then the
    /// others.
    pub pulls: Vec<PullRow>,
    /// How many are open: more than `pulls` when not all are listed.
    pub total: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PullState {
    Open,
    Merged,
    Closed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum PullVerdict {
    Asked,
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullReviewer {
    pub name: String,
    pub verdict: PullVerdict,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullCheck {
    pub name: String,
    pub state: PullCheckState,
    /// Empty when the check has no page.
    pub url: String,
}

/// Something said in the conversation, outside the code.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullRemark {
    pub author: String,
    /// Markdown.
    pub text: String,
    pub age: String,
    /// The verdict of the review it came with.
    pub verdict: Option<PullVerdict>,
    pub url: String,
}

/// One pull request read whole.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct PullPage {
    pub row: PullRow,
    pub state: PullState,
    /// The description, Markdown.
    pub body: String,
    pub url: String,
    pub labels: Vec<String>,
    pub reviewers: Vec<PullReviewer>,
    pub checks: Vec<PullCheck>,
    pub remarks: Vec<PullRemark>,
    /// Threads on lines of the code, and those not resolved.
    pub threads: u32,
    pub open_threads: u32,
}

fn check_state(state: CheckState) -> PullCheckState {
    match state {
        CheckState::None => PullCheckState::None,
        CheckState::Pending => PullCheckState::Pending,
        CheckState::Passed => PullCheckState::Passed,
        CheckState::Failed => PullCheckState::Failed,
        CheckState::Skipped => PullCheckState::Skipped,
    }
}

fn pull_verdict(verdict: Verdict) -> PullVerdict {
    match verdict {
        Verdict::Asked => PullVerdict::Asked,
        Verdict::Approved => PullVerdict::Approved,
        Verdict::ChangesRequested => PullVerdict::ChangesRequested,
        Verdict::Commented => PullVerdict::Commented,
        Verdict::Dismissed => PullVerdict::Dismissed,
    }
}

fn row(listed: &Listed, now: i64) -> PullRow {
    PullRow {
        number: listed.number,
        title: listed.title.clone(),
        author: listed.author.clone(),
        draft: listed.draft,
        age: file_blame::short_age(listed.updated, now),
        base: listed.base.clone(),
        head: listed.head.clone(),
        added: listed.added as u32,
        removed: listed.removed as u32,
        files: listed.files as u32,
        commits: listed.commits as u32,
        decision: match listed.decision {
            Decision::None => PullDecision::None,
            Decision::Required => PullDecision::Required,
            Decision::Approved => PullDecision::Approved,
            Decision::ChangesRequested => PullDecision::ChangesRequested,
        },
        checks: check_state(listed.checks),
        why: match listed.why {
            Why::ReviewRequested => PullWhy::ReviewRequested,
            Why::Mine => PullWhy::Mine,
            Why::Other => PullWhy::Other,
        },
    }
}

pub(crate) fn queue_with(host: &dyn Host, path: &str) -> Result<PullQueue, ScryError> {
    let (git, _) = repository(path)?;
    let remote = pull_request::remote(&git)?;
    let queue = pull_request::queue(host, &remote)?;
    let now = now();
    Ok(PullQueue {
        repository: queue.repository,
        viewer: queue.viewer,
        pulls: queue.pulls.iter().map(|listed| row(listed, now)).collect(),
        total: queue.total as u32,
    })
}

pub(crate) fn page_with(host: &dyn Host, path: &str, number: u32) -> Result<PullPage, ScryError> {
    let (git, _) = repository(path)?;
    let remote = pull_request::remote(&git)?;
    let page = pull_request::page(host, &remote, number)?;
    let now = now();
    Ok(PullPage {
        row: row(&page.listed, now),
        state: match page.state {
            State::Open => PullState::Open,
            State::Merged => PullState::Merged,
            State::Closed => PullState::Closed,
        },
        body: page.body,
        url: page.url,
        labels: page.labels,
        reviewers: page
            .reviewers
            .into_iter()
            .map(|reviewer| PullReviewer {
                name: reviewer.name,
                verdict: pull_verdict(reviewer.verdict),
            })
            .collect(),
        checks: page
            .checks
            .into_iter()
            .map(|check| PullCheck {
                name: check.name,
                state: check_state(check.state),
                url: check.url,
            })
            .collect(),
        remarks: page
            .remarks
            .into_iter()
            .map(|remark| PullRemark {
                author: remark.author,
                text: remark.text,
                age: file_blame::short_age(remark.time, now),
                verdict: remark.verdict.map(pull_verdict),
                url: remark.url,
            })
            .collect(),
        threads: page.threads.len() as u32,
        open_threads: page
            .threads
            .iter()
            .filter(|thread| !thread.resolved)
            .count() as u32,
    })
}

/// Reads the pull request again, fetches its commits and opens their
/// review.
pub(crate) fn open_with(
    host: &dyn Host,
    path: &str,
    number: u32,
) -> Result<Arc<BranchReview>, ScryError> {
    let (git, root) = repository(path)?;
    let remote = pull_request::remote(&git)?;
    let page = pull_request::page(host, &remote, number)?;
    let fetched = pull_request::fetch(&git, &remote, &page)?;
    let review = Review::open(&git, &fetched.head, &fetched.base)?.of_pull(Pull {
        number,
        title: page.listed.title,
        head: page.listed.head,
        base: page.listed.base,
        url: page.url,
        threads: page.threads,
    });
    Ok(BranchReview::of(git, root, review))
}

/// The open pull requests of the repository holding `path`, read from
/// GitHub through `gh`.
#[uniffi::export]
pub fn pull_requests(path: String) -> Result<PullQueue, ScryError> {
    queue_with(&GhCli::discover(), &path)
}

/// The pull request `number` of the repository holding `path`.
#[uniffi::export]
pub fn pull_request(path: String, number: u32) -> Result<PullPage, ScryError> {
    page_with(&GhCli::discover(), &path, number)
}

/// The review of the pull request `number`: its commits are fetched
/// under `refs/scry/pull/`, and read as a branch's are.
#[uniffi::export]
pub fn open_pull_request(path: String, number: u32) -> Result<Arc<BranchReview>, ScryError> {
    open_with(&GhCli::discover(), &path, number)
}

/// One comment of a thread.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ThreadComment {
    pub author: String,
    /// Markdown.
    pub text: String,
    /// "3 d".
    pub age: String,
    pub url: String,
}

/// A thread of the pull request, as GitHub has it.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct ReviewThread {
    pub id: String,
    pub path: String,
    pub old_side: bool,
    /// The lines it is on, from 1; 0 for a thread on the whole file.
    pub first: u32,
    pub last: u32,
    /// Their text when it was written.
    pub on: Vec<String>,
    pub resolved: bool,
    /// The first comment, then the replies.
    pub comments: Vec<ThreadComment>,
}

/// A thread where it shows in the file on screen.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PlacedThread {
    pub thread: ReviewThread,
    /// The lines it shows under, from 1, on its side.
    pub first: u32,
    pub last: u32,
    /// Its lines changed since, or are not in this range: it shows
    /// where they were.
    pub outdated: bool,
}

fn review_thread(thread: &Thread, now: i64) -> ReviewThread {
    ReviewThread {
        id: thread.id.clone(),
        path: thread.path.clone(),
        old_side: thread.side == Side::Old,
        first: thread.first as u32,
        last: thread.last as u32,
        on: thread.on.clone(),
        resolved: thread.resolved,
        comments: thread
            .comments
            .iter()
            .map(|comment| ThreadComment {
                author: comment.author.clone(),
                text: comment.text.clone(),
                age: file_blame::short_age(comment.time, now),
                url: comment.url.clone(),
            })
            .collect(),
    }
}

#[uniffi::export]
impl ChangeSet {
    /// The threads of the pull request this change is a range of, in
    /// GitHub's order; empty outside one.
    pub fn review_threads(&self) -> Vec<ReviewThread> {
        let now = now();
        self.pull()
            .map(|pull| {
                pull.threads
                    .iter()
                    .map(|thread| review_thread(thread, now))
                    .collect()
            })
            .unwrap_or_default()
    }

    /// The threads on the file at `index` of the last list, each where
    /// it shows in the file as this range has it.
    pub fn file_threads(&self, index: u32) -> Vec<PlacedThread> {
        let Some(pull) = self.pull() else {
            return Vec::new();
        };
        let Some(file) = self.listed_file(index) else {
            return Vec::new();
        };
        let on_file = |thread: &&Thread| match thread.side {
            Side::New => thread.path == file.path,
            Side::Old => file.old_path.as_deref().unwrap_or(&file.path) == thread.path,
        };
        if !pull.threads.iter().any(|thread| on_file(&thread)) {
            return Vec::new();
        }
        let Ok(diff::FileDiff::Text(text)) = self.read_file(&file, Marks::Auto) else {
            return Vec::new();
        };
        let now = now();
        pull.threads
            .iter()
            .filter(on_file)
            .map(|thread| {
                let lines = match thread.side {
                    Side::Old => &text.old_lines,
                    Side::New => &text.new_lines,
                };
                let (first, last, outdated) = if thread.last == 0 {
                    // On the whole file: above its first line.
                    (1, 1, false)
                } else {
                    match comments::place(thread.first, thread.last, &thread.on, lines) {
                        Place::At { first, last } => (first, last, thread.outdated),
                        Place::Outdated { first, last } => (first, last, true),
                    }
                };
                PlacedThread {
                    thread: review_thread(thread, now),
                    first: first as u32,
                    last: last as u32,
                    outdated,
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branch_review::BranchRange;
    use std::fs;
    use std::path::Path;
    use std::process::Command;

    fn git(dir: &Path, args: &[&str]) -> String {
        let output = Command::new("git")
            .current_dir(dir)
            .args(["-c", "commit.gpgsign=false", "-c", "user.name=Scry Test"])
            .args(["-c", "user.email=test@example.com"])
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "git {args:?}");
        String::from_utf8_lossy(&output.stdout).trim().to_string()
    }

    fn commit(dir: &Path, content: &str, message: &str) {
        fs::write(dir.join("greet.txt"), content).unwrap();
        git(dir, &["add", "greet.txt"]);
        git(dir, &["commit", "--quiet", "-m", message]);
    }

    /// Answers every query with the same JSON.
    struct Played(String);

    impl Host for Played {
        fn graphql(&self, _: &str, _: &str, _: &[(&str, &str)]) -> Result<String, HostError> {
            Ok(self.0.clone())
        }
    }

    /// A repository that stands for GitHub, with the pull request 7 of
    /// two commits, and the user's, whose `origin` names it on GitHub
    /// and is rewritten to the folder.
    fn repositories() -> (tempfile::TempDir, Played) {
        let dir = tempfile::tempdir().unwrap();
        let (github, mine) = (dir.path().join("github"), dir.path().join("mine"));
        for root in [&github, &mine] {
            fs::create_dir(root).unwrap();
            git(root, &["init", "--quiet", "--initial-branch=main"]);
        }
        commit(&github, "hello\nworld\n", "start");
        let base = git(&github, &["rev-parse", "HEAD"]);
        commit(&github, "hello\ndear\nworld\n", "dear");
        commit(&github, "hello\ndear\nname\nbye\n", "name");
        let head = git(&github, &["rev-parse", "HEAD"]);
        git(&github, &["update-ref", "refs/pull/7/head", &head]);
        git(&github, &["reset", "--quiet", "--hard", &base]);
        git(
            &mine,
            &["remote", "add", "origin", "https://github.com/acme/app.git"],
        );
        git(
            &mine,
            &[
                "config",
                &format!("url.{}.insteadOf", github.display()),
                "https://github.com/acme/app.git",
            ],
        );
        let answer = format!(
            r#"{{"data":{{"viewer":{{"login":"me"}},"repository":{{"pullRequest":{{
  "number":7,"title":"Greet by name","author":{{"login":"sam"}},"baseRefName":"main","headRefName":"feature/greet",
  "state":"OPEN","body":"","url":"https://github.com/acme/app/pull/7","baseRefOid":"{base}","headRefOid":"{head}",
  "commits":{{"totalCount":2,"nodes":[]}},
  "reviewThreads":{{"nodes":[
    {{"id":"T1","isResolved":false,"isOutdated":false,"path":"greet.txt","line":3,"startLine":null,"originalLine":3,"originalStartLine":null,"diffSide":"RIGHT",
      "comments":{{"nodes":[{{"author":{{"login":"alex"}},"body":"Whose name?","createdAt":"2026-11-29T12:00:00Z","url":"https://t/1","diffHunk":"@@ -1,2 +1,4 @@\n hello\n-world\n+dear\n+name"}}]}}}},
    {{"id":"T2","isResolved":true,"isOutdated":true,"path":"greet.txt","line":null,"startLine":null,"originalLine":3,"originalStartLine":null,"diffSide":"RIGHT",
      "comments":{{"nodes":[{{"author":{{"login":"alex"}},"body":"Not the world?","createdAt":"2026-11-29T12:00:00Z","url":"https://t/2","diffHunk":"@@ -1,2 +1,3 @@\n hello\n+dear\n world"}}]}}}},
    {{"id":"T3","isResolved":false,"isOutdated":false,"path":"other.txt","line":1,"startLine":null,"originalLine":1,"originalStartLine":null,"diffSide":"RIGHT",
      "comments":{{"nodes":[{{"author":{{"login":"alex"}},"body":"Elsewhere.","createdAt":"2026-11-29T12:00:00Z","url":"https://t/3","diffHunk":"@@ -0,0 +1 @@\n+x"}}]}}}}
  ]}}
}}}}}}}}"#
        );
        (dir, Played(answer))
    }

    #[test]
    fn a_pull_request_opens_as_the_review_of_its_commits() {
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();

        let review = open_with(&host, &mine, 7).unwrap();
        let info = review.info();

        // Named as GitHub names them, not by the refs they were fetched
        // under.
        assert_eq!(
            (info.branch.as_str(), info.base.as_str()),
            ("feature/greet", "main")
        );
        let subjects: Vec<&str> = info
            .commits
            .iter()
            .map(|commit| commit.subject.as_str())
            .collect();
        assert_eq!(subjects, ["dear", "name"]);
        let pull = info.pull.unwrap();
        assert_eq!((pull.number, pull.threads, pull.open_threads), (7, 3, 2));
        let header = review.changes(BranchRange::All).header();
        assert_eq!(header.title, "#7 · Greet by name");
        assert_eq!(header.detail, "feature/greet into main · 2 commits");
        assert_eq!(
            (header.old_label.as_str(), header.new_label.as_str()),
            ("main", "feature/greet")
        );
        // Nothing moved since: the review is not read again.
        assert!(!review.moved());
        // Comments and the agent's review are kept per pull request.
        assert!(review.changes(BranchRange::All).keeps_comments());
    }

    #[test]
    fn threads_show_where_their_lines_are_in_the_range_on_screen() {
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let review = open_with(&host, &mine, 7).unwrap();

        let all = review.changes(BranchRange::All);
        assert_eq!(all.review_threads().len(), 3);
        all.files().unwrap();
        let placed = all.file_threads(0);
        let shown: Vec<(&str, u32, u32, bool)> = placed
            .iter()
            .map(|placed| {
                (
                    placed.thread.id.as_str(),
                    placed.first,
                    placed.last,
                    placed.outdated,
                )
            })
            .collect();
        // The second was written on "world", which the last commit
        // removed: where it was, outdated.
        assert_eq!(shown, [("T1", 3, 3, false), ("T2", 3, 3, true)]);
        assert_eq!(placed[0].thread.comments[0].author, "alex");

        // In the first commit alone, "world" is still on line 3 and
        // "name" is not written yet.
        let first = review.changes(BranchRange::Commit { at: 0 });
        first.files().unwrap();
        let shown: Vec<(String, u32, bool)> = first
            .file_threads(0)
            .into_iter()
            .map(|placed| (placed.thread.id, placed.first, placed.outdated))
            .collect();
        assert_eq!(
            shown,
            [(String::from("T1"), 3, true), (String::from("T2"), 3, true)]
        );
    }

    #[test]
    fn a_repository_that_is_not_on_github_says_so() {
        let dir = tempfile::tempdir().unwrap();
        git(dir.path(), &["init", "--quiet"]);
        let error = queue_with(&Played(String::new()), &dir.path().display().to_string());
        assert_eq!(
            error.unwrap_err().to_string(),
            ScryError::Refused {
                message: String::from("This repository has no remote on GitHub.")
            }
            .to_string()
        );
    }
}
