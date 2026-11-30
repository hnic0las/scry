//! Reading a repository's pull requests on GitHub: the open ones, one
//! of them with its description, reviewers, checks and conversation, and
//! the threads written on its lines.
//!
//! GitHub is asked through `gh`, the user's own command, already signed
//! in: Scry keeps no token. Everything goes through the [`Host`] trait,
//! as git goes through `Git`, so tests answer in its place and another
//! way of asking can replace it. Nothing here writes to GitHub.
//!
//! A pull request's commits are fetched under `refs/scry/pull/<n>/`, out
//! of the user's branches, and are then read as the review of a branch
//! against its base is.

use std::fmt;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::Deserialize;

use crate::git::{Git, GitError};

/// Why GitHub could not be read.
#[derive(Debug)]
pub enum HostError {
    /// `gh` is not installed where Scry looks.
    Missing,
    /// `gh` ran and failed: not signed in, no network, no such pull
    /// request. What it said.
    Failed(String),
    /// The answer is not what was asked for.
    Unreadable(String),
    /// No remote of the repository is on GitHub.
    NoRemote,
    Git(GitError),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::Missing => write!(
                f,
                "Scry reads pull requests through GitHub’s command, gh, and did not find it. Install it (brew install gh), then sign in with gh auth login."
            ),
            HostError::Failed(said) if said.contains("gh auth login") => write!(
                f,
                "gh is not signed in to GitHub. Run gh auth login in a terminal, then try again."
            ),
            HostError::Failed(said) => write!(f, "GitHub could not be read: {}", said.trim()),
            HostError::Unreadable(why) => {
                write!(f, "GitHub’s answer was not understood: {why}")
            }
            HostError::NoRemote => write!(f, "This repository has no remote on GitHub."),
            HostError::Git(error) => write!(f, "{error}"),
        }
    }
}

impl std::error::Error for HostError {}

impl From<GitError> for HostError {
    fn from(error: GitError) -> HostError {
        HostError::Git(error)
    }
}

/// Something that asks GitHub.
pub trait Host {
    /// Runs a GraphQL query on `host` with these variables, and gives
    /// the answer's JSON. A value made of digits is sent as a number.
    fn graphql(
        &self,
        host: &str,
        query: &str,
        variables: &[(&str, &str)],
    ) -> Result<String, HostError>;
}

/// Asks through the `gh` executable.
#[derive(Clone)]
pub struct GhCli {
    program: Option<PathBuf>,
}

impl GhCli {
    /// The `gh` the user runs: the one on the `PATH`, or else
    /// Homebrew's. Opened from the Finder, the app's `PATH` has neither.
    pub fn discover() -> GhCli {
        let path = std::env::var_os("PATH").unwrap_or_default();
        GhCli {
            program: choose_program(std::env::split_paths(&path).collect(), |candidate| {
                candidate.is_file()
            }),
        }
    }

    pub fn with_program(program: PathBuf) -> GhCli {
        GhCli {
            program: Some(program),
        }
    }
}

/// `GhCli::discover`'s choice among the `PATH`'s folders, with `exists`
/// telling which files exist.
pub fn choose_program(path: Vec<PathBuf>, exists: impl Fn(&Path) -> bool) -> Option<PathBuf> {
    let homebrew = [
        PathBuf::from("/opt/homebrew/bin/gh"),
        PathBuf::from("/usr/local/bin/gh"),
    ];
    path.into_iter()
        .map(|directory| directory.join("gh"))
        .chain(homebrew)
        .find(|candidate| exists(candidate))
}

impl Host for GhCli {
    fn graphql(
        &self,
        host: &str,
        query: &str,
        variables: &[(&str, &str)],
    ) -> Result<String, HostError> {
        let program = self.program.as_ref().ok_or(HostError::Missing)?;
        let mut command = Command::new(program);
        command
            .args(["api", "graphql", "--hostname", host])
            // Never a question in a terminal that is not there, nor a
            // notice of a newer version in the answer.
            .env("GH_PROMPT_DISABLED", "1")
            .env("GH_NO_UPDATE_NOTIFIER", "1")
            .env("NO_COLOR", "1");
        for (name, value) in variables {
            let number = !value.is_empty() && value.bytes().all(|byte| byte.is_ascii_digit());
            command
                .arg(if number { "-F" } else { "-f" })
                .arg(format!("{name}={value}"));
        }
        command.arg("-f").arg(format!("query={query}"));
        let output = command.output().map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => HostError::Missing,
            _ => HostError::Failed(error.to_string()),
        })?;
        if !output.status.success() {
            let said = String::from_utf8_lossy(&output.stderr);
            // A GraphQL error comes on the standard output, as JSON.
            let said = if said.trim().is_empty() {
                String::from_utf8_lossy(&output.stdout).into_owned()
            } else {
                said.into_owned()
            };
            return Err(HostError::Failed(said));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

/// A remote of the repository on GitHub.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remote {
    /// "origin".
    pub name: String,
    /// "github.com".
    pub host: String,
    pub owner: String,
    pub repository: String,
}

/// The host, owner and repository a remote's URL names:
/// `git@github.com:acme/app.git`, `https://github.com/acme/app`,
/// `ssh://git@github.com:22/acme/app.git`. `None` for a path on disk or
/// anything that is not `host/owner/repository`.
pub fn parse_remote(url: &str) -> Option<(String, String, String)> {
    let url = url.trim();
    let (host, path) = match url.split_once("://") {
        Some((scheme, rest)) => {
            if !["https", "http", "ssh", "git", "git+ssh"].contains(&scheme) {
                return None;
            }
            let (authority, path) = rest.split_once('/')?;
            let host = authority
                .rsplit_once('@')
                .map_or(authority, |(_, host)| host);
            (host.split(':').next()?, path)
        }
        // `git@github.com:acme/app.git`: no scheme, a colon before the path.
        None => {
            let (authority, path) = url.split_once(':')?;
            if authority.contains('/') {
                return None;
            }
            (
                authority
                    .rsplit_once('@')
                    .map_or(authority, |(_, host)| host),
                path,
            )
        }
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    let (owner, repository) = path.split_once('/')?;
    if host.is_empty() || owner.is_empty() || repository.is_empty() || repository.contains('/') {
        return None;
    }
    Some((
        host.to_ascii_lowercase(),
        owner.to_string(),
        repository.to_string(),
    ))
}

/// The remote whose pull requests are read, chosen as `gh` chooses: the
/// one `gh repo set-default` marked, else `upstream` (a fork's pull
/// requests are its parent's), else `origin`, else the first that names
/// a repository.
pub fn remote(git: &dyn Git) -> Result<Remote, HostError> {
    let names = git.run(&["remote"])?;
    let marked = git
        .output(&["config", "--get-regexp", r"^remote\..*\.gh-resolved$"])
        .ok()
        .filter(|output| output.status == Some(0))
        .map(|output| String::from_utf8_lossy(&output.stdout).into_owned())
        .unwrap_or_default();
    let marked: Vec<&str> = marked
        .lines()
        .filter_map(|line| {
            line.split(' ')
                .next()?
                .strip_prefix("remote.")?
                .strip_suffix(".gh-resolved")
        })
        .collect();
    let mut remotes: Vec<Remote> = names
        .lines()
        .filter(|name| !name.is_empty())
        .filter_map(|name| {
            // As git reads it, `insteadOf` applied, or else as written:
            // either may be the one that names the repository.
            let rewritten = git.run(&["remote", "get-url", name]).ok();
            let written = git
                .run(&["config", "--get", &format!("remote.{name}.url")])
                .ok();
            let (host, owner, repository) = [rewritten, written]
                .into_iter()
                .flatten()
                .find_map(|url| parse_remote(&url))?;
            Some(Remote {
                name: name.to_string(),
                host,
                owner,
                repository,
            })
        })
        .collect();
    let rank = |remote: &Remote| {
        if marked.contains(&remote.name.as_str()) {
            0
        } else {
            match remote.name.as_str() {
                "upstream" => 1,
                "origin" => 2,
                _ => 3,
            }
        }
    };
    remotes.sort_by_key(rank);
    remotes.into_iter().next().ok_or(HostError::NoRemote)
}

/// What the reviews of a pull request add up to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// The repository asks for no review.
    None,
    /// A review is asked for and none decided yet.
    Required,
    Approved,
    ChangesRequested,
}

/// Where a pull request's checks stand, all together, or one of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckState {
    /// No check runs on it.
    None,
    Pending,
    Passed,
    Failed,
    /// Skipped, cancelled or neutral: it neither passed nor failed.
    Skipped,
}

/// Why a pull request concerns the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// Their review is asked for.
    ReviewRequested,
    /// They opened it.
    Mine,
    Other,
}

/// An open pull request, as the queue lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub number: u32,
    pub title: String,
    /// Empty when the account is gone.
    pub author: String,
    pub draft: bool,
    /// Last changed, in seconds since the Unix epoch.
    pub updated: i64,
    /// The branch it would merge into, and its own.
    pub base: String,
    pub head: String,
    pub added: usize,
    pub removed: usize,
    pub files: usize,
    pub commits: usize,
    pub decision: Decision,
    pub checks: CheckState,
    pub why: Why,
}

/// The open pull requests of a repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Queue {
    /// "acme/app".
    pub repository: String,
    /// The user's login on GitHub.
    pub viewer: String,
    /// Those asking for the user's review first, then their own, then
    /// the others; each group the last changed first.
    pub pulls: Vec<Listed>,
    /// How many are open, when more than are listed.
    pub total: usize,
}

/// Whether a pull request is still open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    Open,
    Merged,
    Closed,
}

/// What a reviewer said last, or that they are asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// Asked, and has not answered.
    Asked,
    Approved,
    ChangesRequested,
    Commented,
    Dismissed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reviewer {
    /// A login, or a team's name.
    pub name: String,
    pub verdict: Verdict,
}

/// One check of the pull request's last commit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Check {
    pub name: String,
    pub state: CheckState,
    /// Its page; empty when it has none.
    pub url: String,
}

/// Something said in the pull request's conversation, outside the code.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Remark {
    pub author: String,
    /// Markdown.
    pub text: String,
    /// In seconds since the Unix epoch.
    pub time: i64,
    /// The verdict of the review it came with; `None` for a comment.
    pub verdict: Option<Verdict>,
    pub url: String,
}

/// The side of the change a thread is on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Old,
    New,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ThreadComment {
    pub author: String,
    /// Markdown.
    pub text: String,
    /// In seconds since the Unix epoch.
    pub time: i64,
    pub url: String,
}

/// A discussion on lines of the change.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Thread {
    pub id: String,
    pub path: String,
    pub side: Side,
    /// The lines it is on, from 1: where GitHub places it now, or where
    /// it was written when the lines are gone. 0 for a thread on the
    /// whole file.
    pub first: usize,
    pub last: usize,
    /// Their text when it was written, from the hunk GitHub keeps: what
    /// the thread follows from one range of the review to another.
    pub on: Vec<String>,
    pub resolved: bool,
    /// GitHub's word: the lines changed since.
    pub outdated: bool,
    /// The first comment, then the replies.
    pub comments: Vec<ThreadComment>,
}

/// One pull request read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    pub listed: Listed,
    pub state: State,
    /// The description, Markdown.
    pub body: String,
    pub url: String,
    pub labels: Vec<String>,
    /// The commits its two branches are at on GitHub.
    pub base_id: String,
    pub head_id: String,
    pub reviewers: Vec<Reviewer>,
    pub checks: Vec<Check>,
    /// Comments and reviews with a text, oldest first.
    pub remarks: Vec<Remark>,
    pub threads: Vec<Thread>,
}

const REVIEWERS: &str = "reviewRequests(first:30){nodes{requestedReviewer{__typename ... on User{login} ... on Bot{login} ... on Mannequin{login} ... on Team{name}}}}";

const LISTED: &str = "number title isDraft updatedAt author{login} baseRefName headRefName additions deletions changedFiles reviewDecision";

fn queue_query() -> String {
    format!(
        "query($owner:String!,$name:String!){{viewer{{login}} repository(owner:$owner,name:$name){{nameWithOwner pullRequests(states:OPEN,first:{LISTED_AT_MOST},orderBy:{{field:UPDATED_AT,direction:DESC}}){{totalCount nodes{{{LISTED} commits(last:1){{totalCount nodes{{commit{{statusCheckRollup{{state}}}}}}}} {REVIEWERS}}}}}}}}}"
    )
}

fn page_query() -> String {
    format!(
        "query($owner:String!,$name:String!,$number:Int!){{viewer{{login}} repository(owner:$owner,name:$name){{pullRequest(number:$number){{{LISTED} state body url baseRefOid headRefOid labels(first:30){{nodes{{name}}}} commits(last:1){{totalCount nodes{{commit{{statusCheckRollup{{state contexts(first:100){{nodes{{__typename ... on CheckRun{{name status conclusion detailsUrl}} ... on StatusContext{{context state targetUrl}}}}}}}}}}}}}} {REVIEWERS} latestOpinionatedReviews(first:30){{nodes{{author{{login}} state}}}} comments(first:100){{nodes{{author{{login}} body createdAt url}}}} reviews(first:100){{nodes{{author{{login}} state body submittedAt url}}}} reviewThreads(first:100){{nodes{{id isResolved isOutdated path line startLine originalLine originalStartLine diffSide comments(first:50){{nodes{{author{{login}} body createdAt url diffHunk}}}}}}}}}}}}}}"
    )
}

/// How many pull requests the queue asks for.
const LISTED_AT_MOST: usize = 50;

#[derive(Deserialize)]
struct Answer<T> {
    data: Option<T>,
    #[serde(default)]
    errors: Vec<Problem>,
}

#[derive(Deserialize)]
struct Problem {
    #[serde(default)]
    message: String,
}

#[derive(Deserialize)]
struct Nodes<T> {
    #[serde(default = "Vec::new")]
    nodes: Vec<Option<T>>,
    #[serde(default, rename = "totalCount")]
    total: usize,
}

impl<T> Default for Nodes<T> {
    fn default() -> Nodes<T> {
        Nodes {
            nodes: Vec::new(),
            total: 0,
        }
    }
}

impl<T> Nodes<T> {
    fn all(self) -> impl Iterator<Item = T> {
        self.nodes.into_iter().flatten()
    }
}

#[derive(Deserialize)]
struct Actor {
    #[serde(default)]
    login: String,
}

fn login(actor: Option<Actor>) -> String {
    actor.map(|actor| actor.login).unwrap_or_default()
}

#[derive(Deserialize)]
struct QueueData {
    viewer: Actor,
    repository: Option<QueueRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct QueueRepository {
    name_with_owner: String,
    pull_requests: Nodes<Pull>,
}

#[derive(Deserialize)]
struct PageData {
    viewer: Actor,
    repository: Option<PageRepository>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct PageRepository {
    pull_request: Option<Pull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    number: u32,
    #[serde(default)]
    title: String,
    #[serde(default)]
    is_draft: bool,
    #[serde(default)]
    updated_at: String,
    author: Option<Actor>,
    #[serde(default)]
    base_ref_name: String,
    #[serde(default)]
    head_ref_name: String,
    #[serde(default)]
    additions: usize,
    #[serde(default)]
    deletions: usize,
    #[serde(default)]
    changed_files: usize,
    review_decision: Option<String>,
    #[serde(default)]
    commits: Nodes<LastCommit>,
    #[serde(default)]
    review_requests: Nodes<Request>,
    // The page only.
    #[serde(default)]
    state: String,
    #[serde(default)]
    body: String,
    #[serde(default)]
    url: String,
    #[serde(default)]
    base_ref_oid: String,
    #[serde(default)]
    head_ref_oid: String,
    #[serde(default)]
    labels: Nodes<Label>,
    #[serde(default)]
    latest_opinionated_reviews: Nodes<Opinion>,
    #[serde(default)]
    comments: Nodes<Said>,
    #[serde(default)]
    reviews: Nodes<Said>,
    #[serde(default)]
    review_threads: Nodes<ThreadNode>,
}

#[derive(Deserialize)]
struct LastCommit {
    commit: CommitNode,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CommitNode {
    status_check_rollup: Option<Rollup>,
}

#[derive(Deserialize)]
struct Rollup {
    #[serde(default)]
    state: String,
    #[serde(default)]
    contexts: Nodes<Context>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Context {
    // A check run.
    name: Option<String>,
    status: Option<String>,
    conclusion: Option<String>,
    details_url: Option<String>,
    // A commit status.
    context: Option<String>,
    state: Option<String>,
    target_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Request {
    requested_reviewer: Option<Requested>,
}

#[derive(Deserialize)]
struct Requested {
    login: Option<String>,
    name: Option<String>,
}

#[derive(Deserialize)]
struct Label {
    name: String,
}

#[derive(Deserialize)]
struct Opinion {
    author: Option<Actor>,
    #[serde(default)]
    state: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Said {
    author: Option<Actor>,
    #[serde(default)]
    body: String,
    created_at: Option<String>,
    submitted_at: Option<String>,
    #[serde(default)]
    url: String,
    /// A review's verdict.
    state: Option<String>,
    #[serde(default)]
    diff_hunk: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ThreadNode {
    id: String,
    #[serde(default)]
    is_resolved: bool,
    #[serde(default)]
    is_outdated: bool,
    #[serde(default)]
    path: String,
    line: Option<usize>,
    start_line: Option<usize>,
    original_line: Option<usize>,
    original_start_line: Option<usize>,
    diff_side: Option<String>,
    #[serde(default)]
    comments: Nodes<Said>,
}

fn read<T: for<'a> Deserialize<'a>>(answer: &str) -> Result<T, HostError> {
    let answer: Answer<T> =
        serde_json::from_str(answer).map_err(|error| HostError::Unreadable(error.to_string()))?;
    match answer.data {
        Some(data) => Ok(data),
        None => Err(HostError::Failed(
            answer
                .errors
                .into_iter()
                .map(|problem| problem.message)
                .collect::<Vec<_>>()
                .join(" "),
        )),
    }
}

/// Seconds since the Unix epoch of GitHub's `2026-11-30T14:42:08Z`; 0
/// when it is not one.
pub fn seconds(time: &str) -> i64 {
    let number = |range: std::ops::Range<usize>| -> Option<i64> { time.get(range)?.parse().ok() };
    let read = || {
        let (year, month, day) = (number(0..4)?, number(5..7)?, number(8..10)?);
        let (hour, minute, second) = (number(11..13)?, number(14..16)?, number(17..19)?);
        // Days from the civil date, counting years from March.
        let year = if month <= 2 { year - 1 } else { year };
        let era = year.div_euclid(400);
        let of_era = year.rem_euclid(400);
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
        Some(days * 86_400 + hour * 3600 + minute * 60 + second)
    };
    read().unwrap_or(0)
}

fn check_state(status: Option<&str>, conclusion: Option<&str>) -> CheckState {
    match (status, conclusion) {
        (_, Some("SUCCESS")) => CheckState::Passed,
        (_, Some("FAILURE" | "TIMED_OUT" | "ACTION_REQUIRED" | "STARTUP_FAILURE" | "ERROR")) => {
            CheckState::Failed
        }
        (_, Some("SKIPPED" | "CANCELLED" | "NEUTRAL" | "STALE")) => CheckState::Skipped,
        (Some("COMPLETED"), _) => CheckState::Passed,
        _ => CheckState::Pending,
    }
}

fn rollup_state(state: &str) -> CheckState {
    match state {
        "SUCCESS" => CheckState::Passed,
        "FAILURE" | "ERROR" => CheckState::Failed,
        "PENDING" | "EXPECTED" => CheckState::Pending,
        _ => CheckState::None,
    }
}

fn verdict(state: &str) -> Verdict {
    match state {
        "APPROVED" => Verdict::Approved,
        "CHANGES_REQUESTED" => Verdict::ChangesRequested,
        "DISMISSED" => Verdict::Dismissed,
        "PENDING" => Verdict::Asked,
        _ => Verdict::Commented,
    }
}

impl Pull {
    /// The logins and teams asked for a review.
    fn asked(&self) -> Vec<String> {
        self.review_requests
            .nodes
            .iter()
            .flatten()
            .filter_map(|request| request.requested_reviewer.as_ref())
            .filter_map(|reviewer| reviewer.login.clone().or(reviewer.name.clone()))
            .collect()
    }

    fn listed(&self, viewer: &str) -> Listed {
        let author = self
            .author
            .as_ref()
            .map(|author| author.login.clone())
            .unwrap_or_default();
        let why = if self.asked().iter().any(|name| name == viewer) {
            Why::ReviewRequested
        } else if author == viewer {
            Why::Mine
        } else {
            Why::Other
        };
        let rollup = self
            .commits
            .nodes
            .iter()
            .flatten()
            .next()
            .and_then(|last| last.commit.status_check_rollup.as_ref());
        Listed {
            number: self.number,
            title: self.title.clone(),
            author,
            draft: self.is_draft,
            updated: seconds(&self.updated_at),
            base: self.base_ref_name.clone(),
            head: self.head_ref_name.clone(),
            added: self.additions,
            removed: self.deletions,
            files: self.changed_files,
            commits: self.commits.total,
            decision: match self.review_decision.as_deref() {
                Some("APPROVED") => Decision::Approved,
                Some("CHANGES_REQUESTED") => Decision::ChangesRequested,
                Some("REVIEW_REQUIRED") => Decision::Required,
                _ => Decision::None,
            },
            checks: rollup.map_or(CheckState::None, |rollup| rollup_state(&rollup.state)),
            why,
        }
    }
}

/// The open pull requests of `remote`'s repository.
pub fn queue(host: &dyn Host, remote: &Remote) -> Result<Queue, HostError> {
    let answer = host.graphql(
        &remote.host,
        &queue_query(),
        &[("owner", &remote.owner), ("name", &remote.repository)],
    )?;
    let data: QueueData = read(&answer)?;
    let repository = data.repository.ok_or_else(|| {
        HostError::Failed(format!(
            "{}/{} was not found on {}.",
            remote.owner, remote.repository, remote.host
        ))
    })?;
    let viewer = data.viewer.login;
    let total = repository.pull_requests.total;
    let mut pulls: Vec<Listed> = repository
        .pull_requests
        .all()
        .map(|pull| pull.listed(&viewer))
        .collect();
    // Stable: each group keeps GitHub's order, the last changed first.
    pulls.sort_by_key(|pull| match pull.why {
        Why::ReviewRequested => 0,
        Why::Mine => 1,
        Why::Other => 2,
    });
    Ok(Queue {
        repository: repository.name_with_owner,
        viewer,
        total: total.max(pulls.len()),
        pulls,
    })
}

/// The last lines of a hunk on one side, without their marks: the text
/// a thread on `count` lines was written on.
fn hunk_lines(hunk: &str, side: Side, count: usize) -> Vec<String> {
    let other = match side {
        Side::Old => '+',
        Side::New => '-',
    };
    let lines: Vec<&str> = hunk
        .lines()
        .filter(|line| !line.starts_with("@@") && !line.starts_with('\\'))
        .filter(|line| !line.starts_with(other))
        .collect();
    lines[lines.len().saturating_sub(count)..]
        .iter()
        .map(|line| line.get(1..).unwrap_or("").to_string())
        .collect()
}

fn thread(node: ThreadNode) -> Option<Thread> {
    let side = match node.diff_side.as_deref() {
        Some("LEFT") => Side::Old,
        _ => Side::New,
    };
    let last = node.line.or(node.original_line).unwrap_or(0);
    let first = match node.line {
        Some(_) => node.start_line,
        None => node.original_start_line,
    }
    .unwrap_or(last)
    .min(last);
    let hunk = node
        .comments
        .nodes
        .iter()
        .flatten()
        .next()
        .map(|comment| comment.diff_hunk.clone())
        .unwrap_or_default();
    let on = if last == 0 {
        Vec::new()
    } else {
        hunk_lines(&hunk, side, last - first + 1)
    };
    let comments: Vec<ThreadComment> = node
        .comments
        .all()
        .map(|comment| ThreadComment {
            author: login(comment.author),
            text: comment.body,
            time: seconds(comment.created_at.as_deref().unwrap_or("")),
            url: comment.url,
        })
        .collect();
    if comments.is_empty() || node.path.is_empty() {
        return None;
    }
    Some(Thread {
        id: node.id,
        path: node.path,
        side,
        // A hunk GitHub cut short holds the end of the lines only.
        first: if on.is_empty() {
            first
        } else {
            last + 1 - on.len()
        },
        last,
        on,
        resolved: node.is_resolved,
        outdated: node.is_outdated,
        comments,
    })
}

/// The pull request `number` of `remote`'s repository, read whole.
pub fn page(host: &dyn Host, remote: &Remote, number: u32) -> Result<Page, HostError> {
    let answer = host.graphql(
        &remote.host,
        &page_query(),
        &[
            ("owner", &remote.owner),
            ("name", &remote.repository),
            ("number", &number.to_string()),
        ],
    )?;
    let data: PageData = read(&answer)?;
    let mut pull = data
        .repository
        .and_then(|repository| repository.pull_request)
        .ok_or_else(|| {
            HostError::Failed(format!(
                "Pull request #{number} was not found in {}/{}.",
                remote.owner, remote.repository
            ))
        })?;
    let listed = pull.listed(&data.viewer.login);
    // Who was asked and has not answered, then what the others said last.
    let mut reviewers: Vec<Reviewer> = pull
        .asked()
        .into_iter()
        .map(|name| Reviewer {
            name,
            verdict: Verdict::Asked,
        })
        .collect();
    for opinion in std::mem::take(&mut pull.latest_opinionated_reviews).all() {
        let name = login(opinion.author);
        if !name.is_empty() && !reviewers.iter().any(|reviewer| reviewer.name == name) {
            reviewers.push(Reviewer {
                name,
                verdict: verdict(&opinion.state),
            });
        }
    }
    let checks = std::mem::take(&mut pull.commits)
        .all()
        .next()
        .and_then(|last| last.commit.status_check_rollup)
        .map(|rollup| {
            rollup
                .contexts
                .all()
                .filter_map(|context| match (context.name, context.context) {
                    (Some(name), _) => Some(Check {
                        name,
                        state: check_state(
                            context.status.as_deref(),
                            context.conclusion.as_deref(),
                        ),
                        url: context.details_url.unwrap_or_default(),
                    }),
                    (None, Some(name)) => Some(Check {
                        name,
                        state: rollup_state(context.state.as_deref().unwrap_or("")),
                        url: context.target_url.unwrap_or_default(),
                    }),
                    (None, None) => None,
                })
                .collect()
        })
        .unwrap_or_default();
    let mut remarks: Vec<Remark> = std::mem::take(&mut pull.comments)
        .all()
        .map(|said| (said, false))
        .chain(
            std::mem::take(&mut pull.reviews)
                .all()
                .map(|said| (said, true)),
        )
        .filter(|(said, review)| {
            // A review with no text and no verdict of its own only
            // carries its threads, which show in the code.
            !said.body.trim().is_empty()
                || (*review
                    && matches!(
                        said.state.as_deref(),
                        Some("APPROVED" | "CHANGES_REQUESTED")
                    ))
        })
        .map(|(said, review)| Remark {
            author: login(said.author),
            text: said.body,
            time: seconds(
                said.submitted_at
                    .as_deref()
                    .or(said.created_at.as_deref())
                    .unwrap_or(""),
            ),
            verdict: review.then(|| verdict(said.state.as_deref().unwrap_or(""))),
            url: said.url,
        })
        .collect();
    remarks.sort_by_key(|remark| remark.time);
    Ok(Page {
        listed,
        state: match pull.state.as_str() {
            "MERGED" => State::Merged,
            "CLOSED" => State::Closed,
            _ => State::Open,
        },
        body: pull.body,
        url: pull.url,
        labels: pull.labels.all().map(|label| label.name).collect(),
        base_id: pull.base_ref_oid,
        head_id: pull.head_ref_oid,
        reviewers,
        checks,
        remarks,
        threads: pull.review_threads.all().filter_map(thread).collect(),
    })
}

/// Where a pull request's two ends are kept in the repository, once
/// fetched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fetched {
    /// `refs/scry/pull/12/head`.
    pub head: String,
    /// `refs/scry/pull/12/base`.
    pub base: String,
}

/// Brings the commits of `page`'s pull request into the repository,
/// under `refs/scry/pull/<n>/`: its head, which GitHub keeps for every
/// pull request, forks included, and the branch it would merge into.
/// Nothing is asked of the network when both are already there, at the
/// commits GitHub names. No branch of the user's is touched.
pub fn fetch(git: &dyn Git, remote: &Remote, page: &Page) -> Result<Fetched, HostError> {
    let number = page.listed.number;
    let fetched = Fetched {
        head: format!("refs/scry/pull/{number}/head"),
        base: format!("refs/scry/pull/{number}/base"),
    };
    let at = |name: &str| {
        git.output(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ])
        .ok()
        .filter(|output| output.status == Some(0))
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    };
    if !page.head_id.is_empty()
        && at(&fetched.head).as_deref() == Some(page.head_id.as_str())
        && at(&fetched.base).as_deref() == Some(page.base_id.as_str())
    {
        return Ok(fetched);
    }
    let head = format!("+refs/pull/{number}/head:{}", fetched.head);
    let base = format!("+refs/heads/{}:{}", page.listed.base, fetched.base);
    // By its URL, not its name: fetched by name, git would also move
    // the remote-tracking branch (`origin/main`) under the user.
    let url = git.run(&["remote", "get-url", &remote.name])?;
    let output = git.output_with_env(
        &[
            "fetch",
            "--quiet",
            "--no-tags",
            "--no-write-fetch-head",
            "--end-of-options",
            url.trim(),
            &head,
            &base,
        ],
        // Never a question in a terminal that is not there.
        &[("GIT_TERMINAL_PROMPT", "0")],
    )?;
    if output.status != Some(0) {
        return Err(HostError::Failed(format!(
            "git could not fetch pull request #{number} from {}: {}",
            remote.name,
            output.stderr.trim()
        )));
    }
    Ok(fetched)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_s_url_names_a_repository() {
        let acme = Some((
            String::from("github.com"),
            String::from("acme"),
            String::from("app"),
        ));
        assert_eq!(parse_remote("git@github.com:acme/app.git"), acme);
        assert_eq!(parse_remote("https://github.com/acme/app"), acme);
        assert_eq!(
            parse_remote("https://someone@GitHub.com/acme/app.git/\n"),
            acme
        );
        assert_eq!(parse_remote("ssh://git@github.com:22/acme/app.git"), acme);
        assert_eq!(parse_remote("git://github.com/acme/app"), acme);
        assert_eq!(parse_remote("/srv/git/app.git"), None);
        assert_eq!(parse_remote("../app"), None);
        assert_eq!(parse_remote("file:///srv/git/acme/app.git"), None);
        assert_eq!(parse_remote("https://gitlab.com/group/sub/app.git"), None);
    }

    #[test]
    fn github_s_times_are_seconds_since_1970() {
        assert_eq!(seconds("1970-01-01T00:00:00Z"), 0);
        assert_eq!(seconds("2000-03-01T00:00:00Z"), 951_868_800);
        assert_eq!(seconds("2026-11-30T14:42:08Z"), 1_796_049_728);
        assert_eq!(seconds("soon"), 0);
    }

    #[test]
    fn gh_is_found_on_the_path_or_where_homebrew_puts_it() {
        let path = vec![PathBuf::from("/usr/bin"), PathBuf::from("/home/me/bin")];
        assert_eq!(
            choose_program(path.clone(), |candidate| candidate
                == Path::new("/home/me/bin/gh")),
            Some(PathBuf::from("/home/me/bin/gh"))
        );
        assert_eq!(
            choose_program(path.clone(), |candidate| candidate
                == Path::new("/opt/homebrew/bin/gh")),
            Some(PathBuf::from("/opt/homebrew/bin/gh"))
        );
        assert_eq!(choose_program(path, |_| false), None);
    }

    #[test]
    fn a_thread_s_lines_are_the_end_of_its_hunk_on_its_side() {
        let hunk = "@@ -28,4 +28,6 @@ type Extension\n \tOwner() string\n-old\n+one\n+two\n\\ No newline at end of file";
        assert_eq!(hunk_lines(hunk, Side::New, 2), ["one", "two"]);
        assert_eq!(hunk_lines(hunk, Side::Old, 2), ["\tOwner() string", "old"]);
        assert_eq!(hunk_lines(hunk, Side::New, 9).len(), 3);
    }
}
