//! A repository's pull requests on GitHub, for the app: the queue, one
//! pull request's page, its review, and its threads where they show in
//! the code; and what the user posts on it: a review, a reply, a
//! resolution, each on an explicit action of theirs.

use std::sync::Arc;

use scry_core::branch_review::{self, Live, OnGithub, Pull, Review};
use scry_core::comments::{self, Place};
use scry_core::diff::{self, Marks};
use scry_core::file_blame;
use scry_core::pull_request::{
    self, CheckState, Decision, GhCli, Host, HostError, Listed, Side, State, Thread, TokenHost,
    Verdict, Why,
};

use crate::branch_review::{BranchReview, now, repository};
use crate::changes::{ChangeSet, LineComment};
use crate::{ScryError, failed};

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
    /// What GitHub left out of its answer.
    #[uniffi(default = [])]
    pub notices: Vec<String>,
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
    /// What GitHub left out of its answer, or Scry did not ask for.
    #[uniffi(default = [])]
    pub notices: Vec<String>,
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
    let remote = pull_request::remote(&git, host)?;
    let queue = pull_request::queue(host, &remote)?;
    let now = now();
    Ok(PullQueue {
        repository: queue.repository,
        viewer: queue.viewer,
        pulls: queue.pulls.iter().map(|listed| row(listed, now)).collect(),
        total: queue.total as u32,
        notices: queue.notices,
    })
}

pub(crate) fn page_with(host: &dyn Host, path: &str, number: u32) -> Result<PullPage, ScryError> {
    let (git, _) = repository(path)?;
    let remote = pull_request::remote(&git, host)?;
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
        notices: page.notices,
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
    let remote = pull_request::remote(&git, host)?;
    let page = pull_request::page(host, &remote, number)?;
    let fetched = pull_request::fetch(&git, &remote, &page)?;
    let review = Review::open(&git, &fetched.head, &fetched.base)?.of_pull(Pull {
        number,
        title: page.listed.title,
        head: page.listed.head,
        base: page.listed.base,
        url: page.url,
        id: page.id,
        host: remote.host,
        head_id: page.head_id,
        mine: !page.viewer.is_empty() && page.listed.author == page.viewer,
        author: page.listed.author,
        viewer: page.viewer,
        base_id: page.base_id,
        github: Live::new(OnGithub {
            reviewed: page.reviewed,
            pending: page.pending,
            threads: page.threads,
        }),
    });
    Ok(BranchReview::of(git, root, review))
}

/// The open pull requests of the repository holding `path`, read from
/// GitHub through `gh`.
#[uniffi::export]
pub fn pull_requests(path: String) -> Result<PullQueue, ScryError> {
    queue_with(access().as_ref(), &path)
}

/// The pull request `number` of the repository holding `path`.
#[uniffi::export]
pub fn pull_request(path: String, number: u32) -> Result<PullPage, ScryError> {
    page_with(access().as_ref(), &path, number)
}

/// The review of the pull request `number`: its commits are fetched
/// under `refs/scry/pull/`, and read as a branch's are.
#[uniffi::export]
pub fn open_pull_request(path: String, number: u32) -> Result<Arc<BranchReview>, ScryError> {
    open_with(access().as_ref(), &path, number)
}

/// The tokens to reach GitHub with, by host; `None` to go through
/// `gh`. Kept for the process: the app reads them from the Keychain.
static TOKENS: std::sync::Mutex<Option<TokenHost>> = std::sync::Mutex::new(None);

/// What reaches GitHub now: the user's tokens, or `gh`.
fn access() -> Box<dyn Host> {
    let tokens = TOKENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .clone();
    match tokens {
        Some(tokens) => Box::new(tokens),
        None => Box::new(GhCli::discover()),
    }
}

/// Reaches GitHub through `gh` from now on.
#[uniffi::export]
pub fn github_use_gh() {
    *TOKENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = None;
}

/// Reaches GitHub with these personal access tokens from now on, each
/// for its host ("github.com"), and never through `gh`.
#[uniffi::export]
pub fn github_use_tokens(tokens: std::collections::HashMap<String, String>) {
    *TOKENS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(TokenHost::new(tokens));
}

/// The login `token` is of on `host`: asks GitHub, which proves the
/// token works before it is kept.
#[uniffi::export]
pub fn github_token_login(host: String, token: String) -> Result<String, ScryError> {
    let host = host.trim().to_ascii_lowercase();
    Ok(TokenHost::new([(host.clone(), token)]).login(&host)?)
}

/// One account `gh` is signed in with.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct GithubAccount {
    /// "github.com", or a GitHub Enterprise host.
    pub host: String,
    pub login: String,
    /// The one `gh` uses on this host.
    pub active: bool,
    /// Its token works; otherwise `gh` must sign in again.
    pub signed_in: bool,
    /// What the token may do: "repo, read:org".
    pub scopes: String,
}

/// How Scry reaches GitHub: through `gh`, as it stands on this Mac.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct GithubConnection {
    /// Where `gh` is; `None` when it was not found.
    pub program: Option<String>,
    pub version: String,
    pub accounts: Vec<GithubAccount>,
    /// Why the accounts could not be read.
    pub problem: Option<String>,
}

/// `gh` on this Mac and the accounts it is signed in with, for
/// Settings. Scry keeps no token of its own.
#[uniffi::export]
pub fn github_connection() -> GithubConnection {
    let connection = GhCli::discover().connection();
    GithubConnection {
        program: connection
            .program
            .map(|program| program.display().to_string()),
        version: connection.version,
        accounts: connection
            .accounts
            .into_iter()
            .map(|account| GithubAccount {
                host: account.host,
                login: account.login,
                active: account.active,
                signed_in: account.signed_in,
                scopes: account.scopes,
            })
            .collect(),
        problem: connection.problem,
    }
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
    /// The user wrote it, in Scry or on GitHub.
    #[uniffi(default = false)]
    pub mine: bool,
    /// It is in a review the user has not submitted yet on GitHub:
    /// nobody else sees it.
    #[uniffi(default = false)]
    pub pending: bool,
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
    /// The user may reply to it.
    #[uniffi(default = false)]
    pub can_reply: bool,
    /// The user may resolve it, or open it again once resolved.
    #[uniffi(default = false)]
    pub can_resolve: bool,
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
        can_reply: thread.can_reply,
        can_resolve: thread.can_resolve,
        comments: thread
            .comments
            .iter()
            .map(|comment| ThreadComment {
                author: comment.author.clone(),
                text: comment.text.clone(),
                age: file_blame::short_age(comment.time, now),
                url: comment.url.clone(),
                mine: comment.mine,
                pending: comment.pending,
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
                pull.github
                    .read()
                    .threads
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
        let threads: Vec<Thread> = pull
            .github
            .read()
            .threads
            .iter()
            .filter(on_file)
            .cloned()
            .collect();
        if threads.is_empty() {
            return Vec::new();
        }
        let Ok(diff::FileDiff::Text(text)) = self.read_file(&file, Marks::Auto) else {
            return Vec::new();
        };
        let now = now();
        threads
            .iter()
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

/// What a review says of the pull request as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum ReviewVerdict {
    Comment,
    Approve,
    RequestChanges,
}

/// A private comment of the user's, and where it would be posted.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct DraftLanding {
    pub comment: LineComment,
    /// It lands on lines of the change as GitHub shows it: `first` to
    /// `last`, on its side. Otherwise (its lines are gone, or out of
    /// what the change shows) it goes into the review's text, under
    /// its file's name.
    pub on_lines: bool,
    pub first: u32,
    pub last: u32,
}

/// A review GitHub took.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PostedReview {
    /// Its page on GitHub.
    pub url: String,
    /// How many of the comments it carried could not be removed from
    /// the drafts: they are on GitHub, and would be posted again.
    pub left: u32,
}

fn not_a_pull() -> ScryError {
    ScryError::Refused {
        message: String::from("This is posted on a pull request, and this review reads none."),
    }
}

impl ChangeSet {
    /// The user's comments not done, each with where a review would
    /// post it; empty outside a pull request.
    fn landings(&self) -> Vec<pull_request::Landing> {
        let (Some(_), Some(all), Ok(kept), Some(reviewed)) = (
            self.pull(),
            self.all_changes(),
            self.changed_comments(),
            self.reviewed(),
        ) else {
            return Vec::new();
        };
        let _ = all.files();
        pull_request::landings(
            &reviewed.git,
            &reviewed.review.merge_base,
            &reviewed.review.branch,
            &all.listed_files(),
            kept.all(),
            &|file| match all.read_file(file, Marks::Auto) {
                Ok(diff::FileDiff::Text(text)) => Some(text),
                _ => None,
            },
        )
    }

    pub(crate) fn submit_with(
        &self,
        host: &dyn Host,
        verdict: ReviewVerdict,
        body: &str,
        ids: &[String],
        in_text: bool,
    ) -> Result<PostedReview, ScryError> {
        let pull = self.pull().ok_or_else(not_a_pull)?;
        pull.takes_posts()?;
        if pull.mine && verdict != ReviewVerdict::Comment {
            return Err(ScryError::Refused {
                message: String::from(
                    "It is your own pull request: you comment on it, and neither approve it nor request changes.",
                ),
            });
        }
        let review = pull_request::compose(body, &self.landings(), ids, in_text);
        if verdict != ReviewVerdict::Approve && review.is_empty() {
            return Err(ScryError::Refused {
                message: String::from(
                    "Write a text or include a comment: GitHub takes no empty review.",
                ),
            });
        }
        let url = pull_request::submit(
            host,
            &pull.host,
            &pull.id,
            &pull.head_id,
            match verdict {
                ReviewVerdict::Comment => pull_request::Event::Comment,
                ReviewVerdict::Approve => pull_request::Event::Approve,
                ReviewVerdict::RequestChanges => pull_request::Event::RequestChanges,
            },
            &review.text,
            &review.on_lines,
        )?;
        // What was read is what the review was given on.
        if let Some(reviewed) = self.reviewed() {
            let _ = crate::branch_review::mark_reviewed(
                &reviewed.git,
                &reviewed.git_dir,
                &reviewed.review,
            );
        }
        // Posted, they are on GitHub: the drafts the review carried go,
        // and no other. One that stays would be posted again.
        let left = review
            .carried
            .iter()
            .filter(|id| self.delete_comment(id.to_string()).is_err())
            .count() as u32;
        Ok(PostedReview { url, left })
    }

    pub(crate) fn reply_with(
        &self,
        host: &dyn Host,
        thread: &str,
        text: &str,
    ) -> Result<ReviewThread, ScryError> {
        let pull = self.pull().ok_or_else(not_a_pull)?;
        pull.takes_posts()?;
        if text.trim().is_empty() {
            return Err(ScryError::Refused {
                message: String::from("Write the reply first."),
            });
        }
        let comment = pull_request::reply(host, &pull.host, thread, text)?;
        changed(&pull, thread, |changed| changed.comments.push(comment))
    }

    pub(crate) fn resolve_with(
        &self,
        host: &dyn Host,
        thread: &str,
        resolved: bool,
    ) -> Result<ReviewThread, ScryError> {
        let pull = self.pull().ok_or_else(not_a_pull)?;
        let resolution = pull_request::resolve(host, &pull.host, thread, resolved)?;
        changed(&pull, thread, |changed| {
            changed.resolved = resolution.resolved;
            changed.can_resolve = resolution.can_resolve;
        })
    }

    pub(crate) fn read_again_with(&self, host: &dyn Host) -> Result<PullReading, ScryError> {
        let pull = self.pull().ok_or_else(not_a_pull)?;
        let afresh = pull_request::read_again(host, &pull.host, &pull.id)?;
        if afresh.head_id != pull.head_id || afresh.base_id != pull.base_id {
            return Ok(PullReading::Moved);
        }
        pull.github.change(|github| *github = afresh.github);
        Ok(PullReading::InPlace)
    }
}

/// The thread `id` of `pull`, changed by `change` after GitHub took
/// what changed it.
fn changed(
    pull: &branch_review::Pull,
    id: &str,
    change: impl FnOnce(&mut Thread),
) -> Result<ReviewThread, ScryError> {
    let thread = pull
        .github
        .change(|github| github.change_thread(id, change))
        .ok_or_else(|| {
            failed(String::from(
                "GitHub took it, but the thread is no longer in this review: Read Again shows it.",
            ))
        })?;
    Ok(review_thread(&thread, now()))
}

/// What reading a pull request again found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum PullReading {
    /// Its branches are where they were: its threads, the review not
    /// submitted and the last review are read again in place.
    InPlace,
    /// One of its branches moved: the review must be opened again, the
    /// commits fetched.
    Moved,
}

#[uniffi::export]
impl ChangeSet {
    /// The user's comments not done, each with where it would be
    /// posted; empty outside a pull request.
    pub fn review_drafts(&self) -> Vec<DraftLanding> {
        self.landings()
            .into_iter()
            .map(
                |pull_request::Landing { comment, lines, .. }| DraftLanding {
                    on_lines: lines.is_some(),
                    first: lines.map_or(comment.first, |(first, _)| first) as u32,
                    last: lines.map_or(comment.last, |(_, last)| last) as u32,
                    comment: crate::changes::line_comment(&comment),
                },
            )
            .collect()
    }

    /// Posts a review on the pull request: its verdict, its text and
    /// the comments named by `comments`, which then leave the drafts.
    /// With `in_text` every comment goes into the review's text, none
    /// on lines: what is left when GitHub refuses a comment's lines.
    /// This writes to GitHub.
    pub fn submit_review(
        &self,
        verdict: ReviewVerdict,
        body: String,
        comments: Vec<String>,
        in_text: bool,
    ) -> Result<PostedReview, ScryError> {
        self.submit_with(access().as_ref(), verdict, &body, &comments, in_text)
    }

    /// Posts a reply in a thread of the pull request, and gives the
    /// thread with it, as GitHub took it. This writes to GitHub.
    pub fn reply_thread(&self, id: String, text: String) -> Result<ReviewThread, ScryError> {
        self.reply_with(access().as_ref(), &id, &text)
    }

    /// Resolves a thread of the pull request on GitHub, or opens it
    /// again, and gives the thread as GitHub answered.
    pub fn resolve_thread(&self, id: String, resolved: bool) -> Result<ReviewThread, ScryError> {
        self.resolve_with(access().as_ref(), &id, resolved)
    }

    /// Asks GitHub, in one query, for what changes on the pull request
    /// while it is reviewed: the threads, the review not submitted, the
    /// last review. Every range of the review sees them changed, unless
    /// a branch moved.
    pub fn read_pull_again(&self) -> Result<PullReading, ScryError> {
        self.read_again_with(access().as_ref())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::branch_review::BranchRange;
    use std::fs;
    use std::path::Path;

    fn git(dir: &Path, args: &[&str]) -> String {
        crate::test_repo::git(dir, args)
    }

    fn commit(dir: &Path, content: &str, message: &str) {
        fs::write(dir.join("greet.txt"), content).unwrap();
        git(dir, &["add", "greet.txt"]);
        git(dir, &["commit", "--quiet", "-m", message]);
    }

    /// Takes every mutation, and remembers them.
    #[derive(Default)]
    struct Taking(std::cell::RefCell<Vec<(String, String, pull_request::Value)>>);

    impl Host for Taking {
        fn graphql(
            &self,
            host: &str,
            query: &str,
            variables: &pull_request::Value,
        ) -> Result<String, HostError> {
            self.0
                .borrow_mut()
                .push((host.to_string(), query.to_string(), variables.clone()));
            // What GitHub answers each mutation with.
            Ok(String::from(if query.contains("{addPullRequestReview(") {
                r#"{"data":{"addPullRequestReview":{"pullRequestReview":{"url":"https://r/1"}}}}"#
            } else if query.contains("{addPullRequestReviewThreadReply(") {
                r#"{"data":{"addPullRequestReviewThreadReply":{"comment":{"author":{"login":"me"},"body":"Done.","createdAt":"2026-12-04T10:00:00Z","url":"https://t/9","viewerDidAuthor":true,"pullRequestReview":{"id":"R2","state":"COMMENTED"}}}}}"#
            } else if query.contains("{resolveReviewThread(") {
                r#"{"data":{"resolveReviewThread":{"thread":{"id":"T1","isResolved":true,"viewerCanResolve":false,"viewerCanUnresolve":true}}}}"#
            } else {
                r#"{"data":null,"errors":[{"message":"Not a mutation Scry sends."}]}"#
            }))
        }
    }

    /// Answers every query with the same JSON.
    struct Played(String);

    impl Host for Played {
        fn graphql(&self, _: &str, _: &str, _: &pull_request::Value) -> Result<String, HostError> {
            Ok(self.0.clone())
        }
    }

    /// A repository that stands for GitHub, with the pull request 7 of
    /// two commits, and the user's, whose `origin` names it on GitHub
    /// and is rewritten to the folder.
    fn repositories() -> (tempfile::TempDir, Played) {
        repositories_with("")
    }

    /// The same, with more fields in the pull request's answer:
    /// `"waiting":{…},`.
    fn repositories_with(more: &str) -> (tempfile::TempDir, Played) {
        let dir = tempfile::tempdir().unwrap();
        let (github, mine) = (dir.path().join("github"), dir.path().join("mine"));
        for root in [&github, &mine] {
            fs::create_dir(root).unwrap();
            git(root, &["init", "--quiet", "--initial-branch=main"]);
        }
        commit(&github, "hello\nworld\n", "start");
        let base = git(&github, &["rev-parse", "HEAD"]);
        commit(&github, "hello\ndear\nworld\n", "dear");
        let first = git(&github, &["rev-parse", "HEAD"]);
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
  "id":"PR_7","number":7,"title":"Greet by name","author":{{"login":"sam"}},"baseRefName":"main","headRefName":"feature/greet",
  "state":"OPEN","body":"","url":"https://github.com/acme/app/pull/7","baseRefOid":"{base}","headRefOid":"{head}",
  "reviews":{{"nodes":[{{"id":"R1","author":{{"login":"me"}},"state":"COMMENTED","body":"Read.","submittedAt":"2026-11-29T12:00:00Z","url":"https://r/0","commit":{{"oid":"{first}"}}}}]}},
  {more}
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
    fn a_review_posts_the_drafts_where_they_land() {
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let review = open_with(&host, &mine, 7).unwrap();
        let info = review.info().pull.unwrap();
        assert_eq!((info.viewer.as_str(), info.mine), ("me", false));

        // One comment on a line of the final change, and one written in
        // the first commit on a line the second removes.
        let all = review.changes(BranchRange::All);
        all.files().unwrap();
        let on_name = all
            .add_comment(0, false, 3, 3, String::from("Whose name?"))
            .unwrap();
        let first = review.changes(BranchRange::Commit { at: 0 });
        first.files().unwrap();
        let on_world = first
            .add_comment(0, false, 3, 3, String::from("Keep the world."))
            .unwrap();
        let done = all
            .add_comment(0, false, 1, 1, String::from("Dealt with."))
            .unwrap();
        all.set_comment_done(done.clone(), true).unwrap();

        let drafts = all.review_drafts();
        let landed: Vec<(&str, bool, u32)> = drafts
            .iter()
            .map(|draft| (draft.comment.id.as_str(), draft.on_lines, draft.last))
            .collect();
        assert_eq!(
            landed,
            [(on_name.as_str(), true, 3), (on_world.as_str(), false, 3)]
        );

        // An empty review is not sent.
        let taking = Taking::default();
        assert!(
            all.submit_with(&taking, ReviewVerdict::Comment, " ", &[], false)
                .is_err()
        );
        assert!(taking.0.borrow().is_empty());

        let url = all
            .submit_with(
                &taking,
                ReviewVerdict::RequestChanges,
                "Two things.",
                &[on_name, on_world, done.clone(), String::from("unknown")],
                false,
            )
            .unwrap();
        assert_eq!(
            url,
            PostedReview {
                url: String::from("https://r/1"),
                left: 0
            }
        );
        let asked = taking.0.borrow();
        assert_eq!(asked[0].0, "github.com");
        let input = &asked[0].2["input"];
        assert_eq!(input["pullRequestId"], "PR_7");
        assert_eq!(input["event"], "REQUEST_CHANGES");
        assert_eq!(input["commitOID"].as_str().unwrap().len(), 40);
        assert_eq!(
            input["threads"],
            r#"[{"path":"greet.txt","line":3,"side":"RIGHT","body":"Whose name?"}]"#
                .parse::<pull_request::Value>()
                .unwrap()
        );
        assert_eq!(
            input["body"],
            "Two things.\n\n**`greet.txt`, line 3**\n\nKeep the world."
        );
        // Posted, the drafts are gone; the one done stays, though it
        // was named: it was not posted.
        assert!(all.review_drafts().is_empty());
        let kept: Vec<String> = all
            .review_comments()
            .into_iter()
            .map(|comment| comment.id)
            .collect();
        assert_eq!(kept, [done]);
    }

    /// An opinion asked about a thread carries the thread, its lines in
    /// the whole change and the change around them; a plan about a
    /// private comment, the comment; answers are read back per comment.
    #[test]
    fn the_agent_is_asked_about_a_thread_and_a_private_comment() {
        use crate::advice::{AdviceVerdict, PlanStanding};
        use scry_core::advice::{Advice, AdviceStore, Kind, PlanState, Verdict};

        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let review = open_with(&host, &mine, 7).unwrap();
        // Asked from the first commit, where the thread's line is not.
        let first = review.changes(BranchRange::Commit { at: 0 });
        first.files().unwrap();
        assert!(first.advice().available);
        assert!(first.advice().items.is_empty());

        let opinion = first.ask_advice(String::from("T1"), false).unwrap();
        assert!(opinion.starts_with('O'), "{opinion}");
        let store = AdviceStore::new(&dir.path().join("mine").join(".git"));
        let (key, ask, answer) = store.find(&opinion).unwrap();
        assert_eq!(answer, None);
        assert_eq!(
            (ask.path.as_str(), ask.first, ask.last),
            ("greet.txt", 3, 3)
        );
        assert_eq!(ask.on, ["name"]);
        assert!(!ask.outdated);
        assert!(ask.excerpt.contains(">     3 + name\n"), "{}", ask.excerpt);
        assert_eq!(
            (ask.branch.as_str(), ask.base.as_str()),
            ("feature/greet", "main")
        );
        let pull = ask.pull.clone().unwrap();
        assert_eq!(
            (pull.number, pull.author.as_str(), pull.mine),
            (7, "sam", false)
        );
        assert_eq!(ask.said.len(), 1);
        assert_eq!(
            (ask.said[0].author.as_str(), ask.said[0].text.as_str()),
            ("alex", "Whose name?")
        );

        // A thread whose lines the change no longer holds.
        let outdated = first.ask_advice(String::from("T2"), false).unwrap();
        let (_, ask, _) = store.find(&outdated).unwrap();
        assert!(ask.outdated && ask.excerpt.is_empty());

        // A private comment.
        let comment = first
            .add_comment(0, false, 2, 2, String::from("Dear who?"))
            .unwrap();
        let plan = first.ask_advice(comment.clone(), true).unwrap();
        assert!(plan.starts_with('P'), "{plan}");
        let (_, ask, _) = store.find(&plan).unwrap();
        assert!(ask.said[0].mine && ask.said[0].text == "Dear who?");
        assert_eq!(
            (ask.first, ask.on.as_slice()),
            (2, [String::from("dear")].as_slice())
        );
        assert!(first.ask_advice(String::from("nothing"), false).is_err());

        let waiting = first.advice();
        let of = |subject: &str| {
            waiting
                .items
                .iter()
                .find(|item| item.subject == subject)
                .unwrap()
                .clone()
        };
        assert!(of("T1").opinion.unwrap().asked_at.is_some() && of("T1").plan.is_none());
        assert!(of(&comment).plan.unwrap().asked_at.is_some());

        let give = |kind: Kind, subject: &str, id: &str, verdict, state| {
            store
                .give(
                    &key,
                    kind,
                    subject,
                    Advice {
                        id: id.to_string(),
                        by: String::from("claude-code 2.1.332"),
                        at: 5,
                        text: String::from("Checked."),
                        failed: false,
                        verdict,
                        state,
                    },
                )
                .unwrap();
        };
        give(Kind::Opinion, "T1", &opinion, Some(Verdict::Disagree), None);
        give(Kind::Plan, &comment, &plan, None, Some(PlanState::Approved));
        // Read from any range of the review.
        let all = review.changes(BranchRange::All);
        let read = all.advice();
        let given = |subject: &str, plan: bool| {
            let item = read
                .items
                .iter()
                .find(|item| item.subject == subject)
                .unwrap();
            let state = if plan {
                item.plan.clone()
            } else {
                item.opinion.clone()
            }
            .unwrap();
            assert_eq!(state.asked_at, None);
            state.answer.unwrap()
        };
        assert_eq!(given("T1", false).verdict, Some(AdviceVerdict::Disagree));
        assert_eq!(given("T1", false).by_name, "Claude Code");
        assert_eq!(given(&comment, true).standing, Some(PlanStanding::Approved));

        // Taken back while waiting, the ask is gone; forgotten, so is
        // the answer.
        all.cancel_advice(String::from("T2"), false).unwrap();
        assert!(store.find(&outdated).is_none());
        all.forget_advice(String::from("T1"), false).unwrap();
        assert!(!all.advice().items.iter().any(|item| item.subject == "T1"));
        // A comment deleted takes what was asked about it.
        all.delete_comment(comment.clone()).unwrap();
        assert!(all.advice().items.is_empty());
        assert!(store.find(&plan).is_none());
    }

    /// A review given on GitHub at the first commit leaves the second
    /// new; one posted from Scry leaves nothing new.
    #[test]
    fn a_review_given_on_github_says_what_is_new() {
        use crate::branch_review::SinceReview;

        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let review = open_with(&host, &mine, 7).unwrap();
        let since = review.last_review();
        assert_eq!(since.state, SinceReview::New);
        assert_eq!(
            (since.first, since.new_commits, since.on_github),
            (1, 1, true)
        );
        assert_eq!(since.read, [true, false]);

        let all = review.changes(BranchRange::All);
        all.files().unwrap();
        all.submit_with(&Taking::default(), ReviewVerdict::Approve, "", &[], false)
            .unwrap();
        let since = review.last_review();
        assert_eq!(since.state, SinceReview::Nothing);
        assert!(!since.on_github);
    }

    #[test]
    fn a_reply_and_a_resolution_go_to_the_pull_request_s_host() {
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let all = open_with(&host, &mine, 7)
            .unwrap()
            .changes(BranchRange::All);
        let taking = Taking::default();

        assert!(all.reply_with(&taking, "T1", "  ").is_err());
        all.reply_with(&taking, "T1", "Done.").unwrap();
        all.resolve_with(&taking, "T1", true).unwrap();

        let asked = taking.0.borrow();
        assert_eq!(asked.len(), 2);
        assert_eq!(
            asked[0].2["input"],
            r#"{"body":"Done.","pullRequestReviewThreadId":"T1"}"#
                .parse::<pull_request::Value>()
                .unwrap()
        );
        assert!(asked[1].1.contains("{resolveReviewThread"));
        drop(asked);

        // A thread no longer in the review: GitHub took it, which is
        // said.
        let error = all.resolve_with(&taking, "T9", true).unwrap_err();
        assert!(error.message().contains("GitHub took it"), "{error:?}");

        // Outside a pull request there is nothing to post on.
        let local = BranchReview::open(
            mine.clone(),
            String::from("refs/scry/pull/7/head"),
            String::from("refs/scry/pull/7/base"),
        )
        .unwrap();
        assert!(
            local
                .changes(BranchRange::All)
                .resolve_with(&taking, "T1", true)
                .is_err()
        );
        assert!(local.changes(BranchRange::All).review_drafts().is_empty());
    }

    /// The pull request's answer of `played`, as a light reading gives
    /// it: the pull request by its id, changed by `change`.
    fn read_again_answer(played: &Played, change: impl FnOnce(&mut pull_request::Value)) -> Played {
        let page: pull_request::Value = played.0.parse().unwrap();
        let mut node = page["data"]["repository"]["pullRequest"].clone();
        change(&mut node);
        Played(format!(
            r#"{{"data":{{"viewer":{},"node":{node}}}}}"#,
            page["data"]["viewer"]
        ))
    }

    /// A reply, a resolution and a light reading change the review in
    /// place: every range of it sees what GitHub answered, nothing is
    /// fetched, and a branch that moved is said, not read.
    #[test]
    fn what_github_takes_changes_every_range_of_the_review_in_place() {
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let review = open_with(&host, &mine, 7).unwrap();
        let (all, last) = (
            review.changes(BranchRange::All),
            review.changes(BranchRange::Commit { at: 1 }),
        );
        let taking = Taking::default();

        let thread = all.reply_with(&taking, "T1", "Done.").unwrap();
        assert_eq!(thread.id, "T1");
        let said: Vec<(&str, &str, bool)> = thread
            .comments
            .iter()
            .map(|comment| (comment.author.as_str(), comment.text.as_str(), comment.mine))
            .collect();
        assert_eq!(
            said,
            [("alex", "Whose name?", false), ("me", "Done.", true)]
        );
        assert_eq!(thread.comments[1].url, "https://t/9");
        assert_eq!(last.review_threads()[0], thread);

        let thread = last.resolve_with(&taking, "T1", true).unwrap();
        assert!(thread.resolved && thread.can_resolve);
        assert_eq!(thread.comments.len(), 2);
        assert_eq!(all.review_threads()[0], thread);
        let pull = review.info().pull.unwrap();
        assert_eq!((pull.threads, pull.open_threads), (3, 1));

        // Read again: a thread answered on GitHub, one gone, a review
        // waiting there, and the user's last review at the head.
        let head = review.info().commits.last().unwrap().id.clone();
        let value = |text: &str| text.parse::<pull_request::Value>().unwrap();
        let again = read_again_answer(&host, |node| {
            node["reviewThreads"]["nodes"]
                .as_array_mut()
                .unwrap()
                .truncate(2);
            node["reviewThreads"]["nodes"][1]["isResolved"] = false.into();
            node["reviews"]["nodes"]
                .as_array_mut()
                .unwrap()
                .push(value(&format!(
                    r#"{{"id":"R3","author":{{"login":"me"}},"state":"APPROVED","body":"","submittedAt":"2026-12-01T12:00:00Z","url":"https://r/3","commit":{{"oid":"{head}"}}}}"#
                )));
            node["waiting"] = value(
                r#"{"nodes":[{"author":{"login":"me"},"url":"https://r/w","comments":{"totalCount":1}}]}"#,
            );
        });
        assert_eq!(last.read_again_with(&again).unwrap(), PullReading::InPlace);
        let threads = all.review_threads();
        assert_eq!(threads.len(), 2);
        // GitHub's own word replaces what was taken here.
        assert_eq!(threads[0].comments.len(), 1);
        assert!(!threads[0].resolved && !threads[1].resolved);
        let pull = review.info().pull.unwrap();
        assert_eq!((pull.threads, pull.open_threads), (2, 2));
        assert_eq!(
            pull.pending.map(|pending| pending.url),
            Some(String::from("https://r/w"))
        );
        let since = review.last_review();
        assert!(since.on_github);
        assert_eq!(since.state, crate::branch_review::SinceReview::Nothing);
        // The review waiting there stops a reply.
        assert!(all.reply_with(&taking, "T1", "Again.").is_err());

        // The branch moved on GitHub: said, and nothing is changed, for
        // the review to be opened again.
        let moved = read_again_answer(&host, |node| {
            node["headRefOid"] = "0123".into();
            node["reviewThreads"]["nodes"] = value("[]");
        });
        assert_eq!(all.read_again_with(&moved).unwrap(), PullReading::Moved);
        assert_eq!(all.review_threads().len(), 2);
        let base_moved = read_again_answer(&host, |node| {
            node["baseRefOid"] = "0123".into();
        });
        assert_eq!(
            all.read_again_with(&base_moved).unwrap(),
            PullReading::Moved
        );

        // Outside a pull request there is nothing to read again.
        let local = BranchReview::open(
            mine,
            String::from("refs/scry/pull/7/head"),
            String::from("refs/scry/pull/7/base"),
        )
        .unwrap();
        assert!(
            local
                .changes(BranchRange::All)
                .read_again_with(&again)
                .is_err()
        );
    }

    /// A review started on GitHub and not submitted: Scry says so and
    /// posts neither a review nor a reply, which would join it unseen.
    #[test]
    fn a_review_waiting_on_github_stops_what_scry_posts() {
        let (dir, host) = repositories_with(
            r#""waiting":{"nodes":[{"author":{"login":"me"},"url":"https://r/waiting","comments":{"totalCount":2}}]},"#,
        );
        let mine = dir.path().join("mine").display().to_string();
        let review = open_with(&host, &mine, 7).unwrap();
        assert_eq!(
            review.info().pull.unwrap().pending,
            Some(crate::branch_review::PendingReview {
                url: String::from("https://r/waiting"),
                comments: 2
            })
        );

        let all = review.changes(BranchRange::All);
        all.files().unwrap();
        let draft = all
            .add_comment(0, false, 3, 3, String::from("Whose name?"))
            .unwrap();
        let taking = Taking::default();
        let refused = |error: ScryError| match error {
            ScryError::Refused { message } => message,
            other => panic!("{other:?}"),
        };
        assert_eq!(
            refused(
                all.submit_with(&taking, ReviewVerdict::Approve, "", &[draft], false)
                    .unwrap_err()
            ),
            pull_request::PENDING_REVIEW
        );
        assert_eq!(
            refused(all.reply_with(&taking, "T1", "Done.").unwrap_err()),
            pull_request::PENDING_REVIEW
        );
        // Nothing was sent, the draft is still one; resolving a thread
        // is no part of a review.
        assert!(taking.0.borrow().is_empty());
        assert_eq!(all.review_drafts().len(), 1);
        all.resolve_with(&taking, "T1", true).unwrap();

        // Without one, the pull request says none waits.
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        assert_eq!(
            open_with(&host, &mine, 7)
                .unwrap()
                .info()
                .pull
                .unwrap()
                .pending,
            None
        );
    }

    /// When GitHub refuses a comment's lines, the same review goes with
    /// every comment in its text.
    #[test]
    fn a_review_can_carry_its_comments_in_its_text() {
        let (dir, host) = repositories();
        let mine = dir.path().join("mine").display().to_string();
        let all = open_with(&host, &mine, 7)
            .unwrap()
            .changes(BranchRange::All);
        all.files().unwrap();
        let on_name = all
            .add_comment(0, false, 3, 3, String::from("Whose name?"))
            .unwrap();
        assert!(all.review_drafts()[0].on_lines);

        let taking = Taking::default();
        all.submit_with(&taking, ReviewVerdict::Comment, "", &[on_name], true)
            .unwrap();
        let asked = taking.0.borrow();
        let input = &asked[0].2["input"];
        assert_eq!(input["threads"], pull_request::Value::Array(Vec::new()));
        assert_eq!(input["body"], "**`greet.txt`, line 3**\n\nWhose name?");
        assert!(all.review_drafts().is_empty());
    }

    /// On their own pull request the user only comments: the FFI says
    /// so, whatever the app shows.
    #[test]
    fn nobody_approves_their_own_pull_request() {
        let (dir, Played(answer)) = repositories();
        let host =
            Played(answer.replace(r#""author":{"login":"sam"}"#, r#""author":{"login":"me"}"#));
        let mine = dir.path().join("mine").display().to_string();
        let all = open_with(&host, &mine, 7)
            .unwrap()
            .changes(BranchRange::All);
        assert!(all.pull().unwrap().mine);
        let taking = Taking::default();
        for verdict in [ReviewVerdict::Approve, ReviewVerdict::RequestChanges] {
            match all.submit_with(&taking, verdict, "Fine.", &[], false) {
                Err(ScryError::Refused { message }) => {
                    assert!(
                        message.starts_with("It is your own pull request"),
                        "{message}"
                    )
                }
                other => panic!("{other:?}"),
            }
        }
        assert!(taking.0.borrow().is_empty());
        all.submit_with(&taking, ReviewVerdict::Comment, "Fine.", &[], false)
            .unwrap();
        assert_eq!(taking.0.borrow().len(), 1);
    }

    /// What GitHub left out reaches the app.
    #[test]
    fn what_github_left_out_is_given_to_the_app() {
        let (dir, Played(answer)) = repositories();
        let mut answer: pull_request::Value = answer.parse().unwrap();
        answer["errors"] = r#"[{"message":"Checks are hidden"}]"#.parse().unwrap();
        let mine = dir.path().join("mine").display().to_string();
        let page = page_with(&Played(answer.to_string()), &mine, 7).unwrap();
        assert_eq!(
            page.notices,
            ["GitHub left part of it out: Checks are hidden"]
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
