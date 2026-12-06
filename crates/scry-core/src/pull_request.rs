//! Reading a repository's pull requests on GitHub: the open ones, one
//! of them with its description, reviewers, checks and conversation, and
//! the threads written on its lines.
//!
//! GitHub is asked through `gh`, the user's own command, already signed
//! in: Scry keeps no token. Everything goes through the [`Host`] trait,
//! as git goes through `Git`, so tests answer in its place and another
//! way of asking can replace it. Reading writes nothing to GitHub; a
//! review, a reply and a resolution do, each on an explicit action of
//! the user's.
//!
//! A pull request's commits are fetched under `refs/scry/pull/<n>/`, out
//! of the user's branches, and are then read as the review of a branch
//! against its base is.

use std::fmt;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde::Deserialize;
pub use serde_json::Value;
use serde_json::json;

use crate::bounded;
use crate::branch_review::OnGithub;
use crate::comments::{self, Comment, Place};
use crate::diff::{ChangedFile, TextDiff};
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
    /// `gh` is not signed in to this host.
    SignedOut(String),
    /// This host refused the token Scry was given for it.
    TokenRefused(String),
    /// The host did not answer in time: what was asked may have been
    /// done all the same.
    NoAnswer(String),
    /// GitHub did not take what was posted, or it cannot be told. The
    /// whole sentence, said as it is.
    Unsent(String),
    Git(GitError),
}

impl fmt::Display for HostError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HostError::Missing => write!(
                f,
                "Scry reads pull requests through GitHub’s command, gh, and did not find it. Install it (brew install gh), then sign in with gh auth login; or give a token in Settings › GitHub."
            ),
            HostError::SignedOut(host) if host == "github.com" => write!(
                f,
                "gh is not signed in to GitHub. Run gh auth login in a terminal, then try again."
            ),
            HostError::SignedOut(host) => write!(
                f,
                "gh is not signed in to {host}. Run gh auth login --hostname {host} in a terminal, then try again."
            ),
            HostError::TokenRefused(host) => write!(
                f,
                "{host} refused the token: it is wrong, expired or revoked. Give another one in Settings › GitHub."
            ),
            HostError::Failed(said) => write!(f, "GitHub could not be read: {}", said.trim()),
            HostError::Unreadable(why) => {
                write!(f, "GitHub’s answer was not understood: {why}")
            }
            HostError::NoRemote => write!(f, "This repository has no remote on GitHub."),
            HostError::NoAnswer(host) => write!(f, "{host} did not answer in time."),
            HostError::Unsent(why) => write!(f, "{why}"),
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
    /// Runs a GraphQL query or mutation on `host` with these variables,
    /// a JSON object, and gives the answer's JSON.
    fn graphql(&self, host: &str, query: &str, variables: &Value) -> Result<String, HostError>;

    /// The hosts it can reach besides github.com: those `gh` is signed
    /// in to, or those a token is kept for. A remote elsewhere is not
    /// read as GitHub's.
    fn hosts(&self) -> Vec<String> {
        Vec::new()
    }
}

/// Asks through the `gh` executable.
#[derive(Clone)]
pub struct GhCli {
    program: Option<PathBuf>,
    /// How long one request may take.
    limit: Duration,
    /// Where `gh` keeps its configuration; `None` for where `gh` looks.
    config: Option<PathBuf>,
}

/// How long `gh` or curl may take to answer one request.
pub const ANSWER_LIMIT: Duration = Duration::from_secs(60);

/// How long `git fetch` may take to bring a pull request's commits.
pub const FETCH_LIMIT: Duration = Duration::from_secs(120);

impl GhCli {
    /// The `gh` the user runs: the one on the `PATH`, or else
    /// Homebrew's. Opened from the Finder, the app's `PATH` has neither.
    pub fn discover() -> GhCli {
        let path = std::env::var_os("PATH").unwrap_or_default();
        GhCli {
            program: choose_program(std::env::split_paths(&path).collect(), |candidate| {
                candidate.is_file()
            }),
            limit: ANSWER_LIMIT,
            config: None,
        }
    }

    pub fn with_program(program: PathBuf) -> GhCli {
        GhCli {
            program: Some(program),
            limit: ANSWER_LIMIT,
            config: None,
        }
    }

    /// The same, with its configuration in `folder`, as `GH_CONFIG_DIR`
    /// would say.
    pub fn with_config(mut self, folder: PathBuf) -> GhCli {
        self.config = Some(folder);
        self
    }

    /// The same, giving up on a request after `limit`.
    pub fn with_limit(mut self, limit: Duration) -> GhCli {
        self.limit = limit;
        self
    }

    /// How `gh` stands on this machine: where it is, its version, and
    /// the accounts it is signed in with. Nothing is asked of GitHub
    /// beyond what `gh auth status` asks to check each account.
    pub fn connection(&self) -> Connection {
        let Some(program) = &self.program else {
            return Connection::default();
        };
        let run = |arguments: &[&str]| {
            bounded::run(
                Command::new(program)
                    .args(arguments)
                    .env("GH_PROMPT_DISABLED", "1")
                    .env("GH_NO_UPDATE_NOTIFIER", "1")
                    .env("NO_COLOR", "1"),
                b"",
                self.limit,
            )
            .ok()
            .flatten()
        };
        let version = run(&["--version"])
            .map(|output| version(&String::from_utf8_lossy(&output.stdout)))
            .unwrap_or_default();
        let mut connection = Connection {
            program: Some(program.clone()),
            version,
            accounts: Vec::new(),
            problem: None,
        };
        // It leaves with an error when an account is signed out, and
        // still lists them.
        match run(&["auth", "status", "--json", "hosts"]) {
            Some(output) => match accounts(&String::from_utf8_lossy(&output.stdout)) {
                Some(accounts) => connection.accounts = accounts,
                None => {
                    let said = String::from_utf8_lossy(&output.stderr);
                    connection.problem = Some(match said.trim() {
                        "" => String::from("gh did not say which accounts it is signed in with."),
                        said if said.contains("unknown flag") => String::from(
                            "This gh is too old to list its accounts: update it (brew upgrade gh).",
                        ),
                        said => said.to_string(),
                    });
                }
            },
            None => {
                connection.problem = Some(String::from(
                    "gh did not answer in time when asked for its accounts.",
                ));
            }
        }
        connection
    }

    /// The hosts `gh` keeps an account for, from its own configuration
    /// (`hosts.yml`); nothing is run.
    pub fn hosts(&self) -> Vec<String> {
        let folder = self
            .config
            .clone()
            .or_else(|| std::env::var_os("GH_CONFIG_DIR").map(PathBuf::from))
            .or_else(|| {
                std::env::var_os("XDG_CONFIG_HOME").map(|home| PathBuf::from(home).join("gh"))
            })
            .or_else(|| {
                std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".config/gh"))
            });
        folder
            .and_then(|folder| std::fs::read_to_string(folder.join("hosts.yml")).ok())
            .map(|text| gh_hosts(&text))
            .unwrap_or_default()
    }
}

/// The hosts of `gh`'s `hosts.yml`: its keys that are not indented.
pub fn gh_hosts(text: &str) -> Vec<String> {
    text.lines()
        .filter(|line| !line.starts_with([' ', '\t', '#', '-']))
        .filter_map(|line| line.strip_suffix(':'))
        .map(|host| host.trim().trim_matches(['"', '\'']).to_ascii_lowercase())
        .filter(|host| !host.is_empty())
        .collect()
}

/// Asks GitHub's API itself, with a personal access token per host,
/// classic or fine-grained: no `gh`. The request is sent by `curl`,
/// which takes the token on its standard input, so it shows in no list
/// of processes.
#[derive(Clone)]
pub struct TokenHost {
    /// By host: "github.com", or a GitHub Enterprise host.
    tokens: std::collections::BTreeMap<String, String>,
    curl: PathBuf,
}

impl TokenHost {
    pub fn new(tokens: impl IntoIterator<Item = (String, String)>) -> TokenHost {
        TokenHost {
            tokens: tokens
                .into_iter()
                .map(|(host, token)| (host.trim().to_ascii_lowercase(), token.trim().to_string()))
                .filter(|(host, token)| !host.is_empty() && !token.is_empty())
                .collect(),
            curl: PathBuf::from("/usr/bin/curl"),
        }
    }

    /// The same, sending with another program: a test's own.
    pub fn with_curl(mut self, curl: PathBuf) -> TokenHost {
        self.curl = curl;
        self
    }

    /// The login the token of `host` is of: what proves it works.
    pub fn login(&self, host: &str) -> Result<String, HostError> {
        #[derive(Deserialize)]
        struct Data {
            viewer: Actor,
        }
        let answer = self.graphql(host, "query{viewer{login}}", &json!({}))?;
        Ok(read::<Data>(&answer)?.viewer.login)
    }
}

/// Where GitHub's GraphQL API of `host` is.
pub fn api_url(host: &str) -> String {
    match host {
        "github.com" => String::from("https://api.github.com/graphql"),
        // GitHub Enterprise Cloud with data residency.
        host if host.ends_with(".ghe.com") => format!("https://api.{host}/graphql"),
        host => format!("https://{host}/api/graphql"),
    }
}

/// What `curl` reads on its standard input to send `body` to `url` as
/// the bearer of `token`: one option per line, each value between
/// quotes, as `curl --config` reads them. After the answer it writes a
/// line with the HTTP status.
pub fn curl_config(url: &str, token: &str, body: &str) -> String {
    // Between quotes curl reads a backslash as an escape.
    let quoted = |text: &str| {
        let escaped = text
            .replace('\\', "\\\\")
            .replace('"', "\\\"")
            .replace('\n', "\\n")
            .replace('\r', "\\r");
        format!("\"{escaped}\"")
    };
    [
        format!("url = {}", quoted(url)),
        String::from("request = \"POST\""),
        format!(
            "header = {}",
            quoted(&format!("Authorization: bearer {token}"))
        ),
        String::from("header = \"Content-Type: application/json\""),
        String::from("header = \"Accept: application/vnd.github+json\""),
        String::from("user-agent = \"scry\""),
        format!("data-binary = {}", quoted(body)),
        String::from("write-out = \"\\n%{http_code}\""),
        String::new(),
    ]
    .join("\n")
}

/// What GitHub answered, from `curl`'s output ending with the status
/// line [`curl_config`] asks for: the body when the request was taken,
/// or why it was not.
pub fn http_answer(host: &str, output: &str) -> Result<String, HostError> {
    let (body, status) = output.rsplit_once('\n').unwrap_or(("", output));
    let said = || {
        #[derive(Deserialize)]
        struct Refusal {
            message: String,
        }
        serde_json::from_str::<Refusal>(body)
            .map(|refusal| refusal.message)
            .unwrap_or_else(|_| body.trim().chars().take(300).collect())
    };
    match status.trim() {
        "200" => Ok(body.to_string()),
        "401" => Err(HostError::TokenRefused(host.to_string())),
        "403" => Err(HostError::Failed(format!(
            "{host} did not let the token do this: {}",
            said()
        ))),
        status => Err(HostError::Failed(format!(
            "{host} answered {status}: {}",
            said()
        ))),
    }
}

/// What curl leaves with when `--max-time` ran out.
const CURL_TIMED_OUT: i32 = 28;

impl Host for TokenHost {
    fn graphql(&self, host: &str, query: &str, variables: &Value) -> Result<String, HostError> {
        let host = host.to_ascii_lowercase();
        let token = self.tokens.get(&host).ok_or_else(|| {
            HostError::Failed(format!(
                "Scry has no token for {host}. Give one in Settings › GitHub, or choose gh there."
            ))
        })?;
        let body = json!({ "query": query, "variables": variables }).to_string();
        let mut child = Command::new(&self.curl)
            .args([
                // First, or curl reads the user's `~/.curlrc`: a proxy,
                // `insecure`, `verbose` would change where the token goes
                // or show it.
                "-q",
                "--silent",
                "--show-error",
                "--max-time",
                "60",
                "--config",
                "-",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|error| HostError::Failed(format!("curl could not be run: {error}")))?;
        if let Some(mut input) = child.stdin.take() {
            let _ = input.write_all(curl_config(&api_url(&host), token, &body).as_bytes());
        }
        let output = child
            .wait_with_output()
            .map_err(|error| HostError::Failed(error.to_string()))?;
        if output.status.code() == Some(CURL_TIMED_OUT) {
            return Err(HostError::NoAnswer(host));
        }
        if !output.status.success() {
            // No network, no such host: what curl says, which never
            // holds the token.
            let said = String::from_utf8_lossy(&output.stderr);
            return Err(HostError::Failed(format!(
                "{host} could not be reached: {}",
                said.trim().trim_start_matches("curl: ")
            )));
        }
        http_answer(&host, &String::from_utf8_lossy(&output.stdout))
    }

    fn hosts(&self) -> Vec<String> {
        self.tokens.keys().cloned().collect()
    }
}

/// One account `gh` knows on one host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Account {
    /// "github.com", or a GitHub Enterprise host.
    pub host: String,
    pub login: String,
    /// The one `gh` uses on this host, when it knows several.
    pub active: bool,
    /// Its token works; otherwise `gh` must sign in again.
    pub signed_in: bool,
    /// What the token may do, as `gh` says it: "repo, read:org".
    pub scopes: String,
}

/// `gh` on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Connection {
    /// `None` when `gh` was not found.
    pub program: Option<PathBuf>,
    /// "2.103.3".
    pub version: String,
    /// By host, the active one of each first.
    pub accounts: Vec<Account>,
    /// Why the accounts could not be read.
    pub problem: Option<String>,
}

/// "2.103.3" from `gh version 2.103.3 (2026-10-26)`.
pub fn version(said: &str) -> String {
    said.split_whitespace()
        .find(|word| word.starts_with(|first: char| first.is_ascii_digit()))
        .unwrap_or_default()
        .to_string()
}

/// The accounts `gh auth status --json hosts` lists; `None` when it is
/// not that JSON.
pub fn accounts(json: &str) -> Option<Vec<Account>> {
    #[derive(Deserialize)]
    struct Status {
        hosts: std::collections::BTreeMap<String, Vec<Entry>>,
    }
    #[derive(Deserialize)]
    struct Entry {
        #[serde(default)]
        state: String,
        #[serde(default)]
        active: bool,
        #[serde(default)]
        login: String,
        #[serde(default)]
        scopes: String,
    }
    let status: Status = serde_json::from_str(json.trim()).ok()?;
    let mut accounts: Vec<Account> = status
        .hosts
        .into_iter()
        .flat_map(|(host, entries)| {
            entries.into_iter().map(move |entry| Account {
                host: host.clone(),
                login: entry.login,
                active: entry.active,
                signed_in: entry.state == "success",
                scopes: entry.scopes,
            })
        })
        .collect();
    // github.com first, then the other hosts by name.
    accounts.sort_by(|a, b| {
        (a.host != "github.com", &a.host, !a.active, &a.login).cmp(&(
            b.host != "github.com",
            &b.host,
            !b.active,
            &b.login,
        ))
    });
    Some(accounts)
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
    fn graphql(&self, host: &str, query: &str, variables: &Value) -> Result<String, HostError> {
        let program = self.program.as_ref().ok_or(HostError::Missing)?;
        // The request on the standard input, as GitHub's API takes it:
        // a review's comments are a list no flag of `gh` can carry.
        let request = json!({ "query": query, "variables": variables }).to_string();
        let output = bounded::run(
            Command::new(program)
                .args(["api", "graphql", "--hostname", host, "--input", "-"])
                // Never a question in a terminal that is not there, nor a
                // notice of a newer version in the answer.
                .env("GH_PROMPT_DISABLED", "1")
                .env("GH_NO_UPDATE_NOTIFIER", "1")
                .env("NO_COLOR", "1"),
            request.as_bytes(),
            self.limit,
        )
        .map_err(|error| match error.kind() {
            std::io::ErrorKind::NotFound => HostError::Missing,
            _ => HostError::Failed(error.to_string()),
        })?
        .ok_or_else(|| HostError::NoAnswer(host.to_string()))?;
        let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
        if !output.status.success() {
            // An answer with data and errors is part of what was asked:
            // `gh` fails on it, and what it holds is still read.
            if serde_json::from_str::<Value>(&stdout).is_ok_and(|answer| !answer["data"].is_null())
            {
                return Ok(stdout);
            }
            let said = String::from_utf8_lossy(&output.stderr).into_owned();
            if said.contains("gh auth login") {
                return Err(HostError::SignedOut(host.to_ascii_lowercase()));
            }
            // A GraphQL error comes on the standard output, as JSON.
            return Err(HostError::Failed(if said.trim().is_empty() {
                stdout
            } else {
                said
            }));
        }
        Ok(stdout)
    }

    fn hosts(&self) -> Vec<String> {
        GhCli::hosts(self)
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

/// The remote whose pull requests are read, chosen as `gh` chooses
/// among those on a host `host` reaches: the one `gh repo set-default`
/// marked, else `upstream` (a fork's pull requests are its parent's),
/// else `origin`, else the first that names a repository. An SSH alias
/// (`git@github-work:acme/app.git`) is read through `ssh -G`.
pub fn remote(git: &dyn Git, host: &dyn Host) -> Result<Remote, HostError> {
    remote_with(git, &host.hosts(), &ssh_hostname)
}

/// The host SSH connects to for `alias`, as the user's SSH
/// configuration says; `None` when it cannot tell.
pub fn ssh_hostname(alias: &str) -> Option<String> {
    if alias.starts_with('-') {
        return None;
    }
    let ended = bounded::run(
        Command::new("ssh").args(["-G", "--", alias]),
        b"",
        Duration::from_secs(5),
    )
    .ok()??;
    String::from_utf8_lossy(&ended.stdout)
        .lines()
        .find_map(|line| line.strip_prefix("hostname "))
        .map(|host| host.trim().to_ascii_lowercase())
}

/// [`remote`], with the hosts reached besides github.com, `known`, and
/// what an SSH alias stands for, `alias`.
pub fn remote_with(
    git: &dyn Git,
    known: &[String],
    alias: &dyn Fn(&str) -> Option<String>,
) -> Result<Remote, HostError> {
    let reached = |host: &str| host == "github.com" || known.iter().any(|known| known == host);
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
            let (host, owner, repository) =
                [rewritten, written].into_iter().flatten().find_map(|url| {
                    let (host, owner, repository) = parse_remote(&url)?;
                    if reached(&host) {
                        return Some((host, owner, repository));
                    }
                    // Over SSH, a name of the user's own for a host.
                    let ssh = !url.trim_start().starts_with("http");
                    let host = alias(&host).filter(|host| ssh && reached(host))?;
                    Some((host, owner, repository))
                })?;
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
    /// What GitHub left out of its answer, said to the user.
    pub notices: Vec<String>,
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
    /// The user wrote it, in Scry or anywhere else: GitHub's word.
    pub mine: bool,
    /// It is in a review the user started on GitHub and has not
    /// submitted yet: nobody else sees it.
    pub pending: bool,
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
    /// The user may reply to it.
    pub can_reply: bool,
    /// The user may resolve it, or open it again once resolved.
    pub can_resolve: bool,
    /// The first comment, then the replies.
    pub comments: Vec<ThreadComment>,
}

/// A review the user started on GitHub and has not submitted: nobody
/// else sees it, GitHub takes no other review of theirs meanwhile, and
/// a reply they post joins it, unseen too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pending {
    /// Its page on GitHub, where it is submitted or discarded.
    pub url: String,
    /// How many comments wait in it.
    pub comments: usize,
}

/// One pull request read whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Page {
    /// What GitHub's API names it by.
    pub id: String,
    /// The user's login on GitHub.
    pub viewer: String,
    pub listed: Listed,
    pub state: State,
    /// The description, Markdown.
    pub body: String,
    pub url: String,
    pub labels: Vec<String>,
    /// The commits its two branches are at on GitHub.
    pub base_id: String,
    pub head_id: String,
    /// The commit the user's last submitted review was made at, and
    /// when, in seconds since 1970; `None` when they gave none. A
    /// review is a verdict, a text or a thread opened: replies in
    /// threads others opened are not one.
    pub reviewed: Option<(String, i64)>,
    /// The review the user started on GitHub and has not submitted.
    pub pending: Option<Pending>,
    pub reviewers: Vec<Reviewer>,
    pub checks: Vec<Check>,
    /// Comments and reviews with a text, oldest first.
    pub remarks: Vec<Remark>,
    pub threads: Vec<Thread>,
    /// What GitHub left out of its answer, or Scry did not ask for:
    /// said to the user.
    pub notices: Vec<String>,
}

const REVIEWERS: &str = "reviewRequests(first:30){nodes{requestedReviewer{__typename ... on User{login} ... on Bot{login} ... on Mannequin{login} ... on Team{name}}}}";

const LISTED: &str = "number title isDraft updatedAt author{login} baseRefName headRefName additions deletions changedFiles reviewDecision";

fn queue_query() -> String {
    format!(
        "query($owner:String!,$name:String!){{viewer{{login}} repository(owner:$owner,name:$name){{nameWithOwner pullRequests(states:OPEN,first:{LISTED_AT_MOST},orderBy:{{field:UPDATED_AT,direction:DESC}}){{totalCount nodes{{{LISTED} commits(last:1){{totalCount nodes{{commit{{statusCheckRollup{{state}}}}}}}} {REVIEWERS}}}}}}}}}"
    )
}

/// What a pull request's page and its light reading both ask: the
/// reviews not submitted, the reviews, and the threads.
fn on_github_fields() -> String {
    format!(
        "waiting:reviews(states:PENDING,first:5){{nodes{{author{{login}} url comments{{totalCount}}}}}} reviews(last:{AT_MOST}){{totalCount nodes{{id author{{login}} state body submittedAt url commit{{oid}}}}}} reviewThreads(last:{AT_MOST}){{totalCount nodes{{id isResolved isOutdated viewerCanReply viewerCanResolve viewerCanUnresolve path line startLine originalLine originalStartLine diffSide comments(first:{REPLIES_AT_MOST}){{totalCount nodes{{{THREAD_COMMENT} diffHunk}}}}}}}}"
    )
}

/// What a thread's comment is read with.
const THREAD_COMMENT: &str =
    "author{login} body createdAt url viewerDidAuthor pullRequestReview{id state}";

fn page_query() -> String {
    format!(
        "query($owner:String!,$name:String!,$number:Int!){{viewer{{login}} repository(owner:$owner,name:$name){{pullRequest(number:$number){{id {LISTED} state body url baseRefOid headRefOid labels(first:30){{nodes{{name}}}} commits(last:1){{totalCount nodes{{commit{{statusCheckRollup{{state contexts(first:100){{nodes{{__typename ... on CheckRun{{name status conclusion detailsUrl}} ... on StatusContext{{context state targetUrl}}}}}}}}}}}}}} {REVIEWERS} latestOpinionatedReviews(first:30){{nodes{{author{{login}} state}}}} comments(last:{AT_MOST}){{totalCount nodes{{author{{login}} body createdAt url}}}} {}}}}}}}",
        on_github_fields()
    )
}

fn again_query() -> String {
    format!(
        "query($id:ID!){{viewer{{login}} node(id:$id){{... on PullRequest{{baseRefOid headRefOid {}}}}}}}",
        on_github_fields()
    )
}

/// How many comments, reviews and threads a page asks for: the latest.
const AT_MOST: usize = 100;

/// How many comments of a thread a page asks for: the first, which
/// holds the lines it is on.
const REPLIES_AT_MOST: usize = 50;

/// What the page leaves out: GitHub gives `AT_MOST` of each list at
/// once, and Scry asks for no more.
fn cut(pull: &Pull) -> Vec<String> {
    let mut cut = Vec::new();
    for (nodes, what) in [
        (pull.comments.total, "comments"),
        (pull.reviews.total, "reviews"),
    ] {
        if nodes > AT_MOST {
            cut.push(format!(
                "Only the latest {AT_MOST} of {nodes} {what} are shown."
            ));
        }
    }
    if pull.review_threads.total > AT_MOST {
        cut.push(format!(
            "Only the latest {AT_MOST} of {} threads are shown.",
            pull.review_threads.total
        ));
    }
    let long = pull
        .review_threads
        .nodes
        .iter()
        .flatten()
        .filter(|thread| thread.comments.total > REPLIES_AT_MOST)
        .count();
    match long {
        0 => {}
        1 => cut.push(format!(
            "A thread shows only its first {REPLIES_AT_MOST} comments: the rest are on GitHub."
        )),
        long => cut.push(format!(
            "{long} threads show only their first {REPLIES_AT_MOST} comments: the rest are on GitHub."
        )),
    }
    cut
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
struct NodeData {
    viewer: Actor,
    node: Option<Pull>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Pull {
    #[serde(default)]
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
    id: String,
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
    /// The reviews not submitted: GitHub shows each only to who wrote
    /// it.
    #[serde(default)]
    waiting: Nodes<Waiting>,
}

/// A review started on GitHub and not submitted.
#[derive(Deserialize)]
struct Waiting {
    author: Option<Actor>,
    #[serde(default)]
    url: String,
    #[serde(default)]
    comments: Nodes<Value>,
}

/// The review a thread's comment came in.
#[derive(Deserialize)]
struct InReview {
    #[serde(default)]
    id: String,
    #[serde(default)]
    state: String,
}

#[derive(Deserialize)]
struct Oid {
    oid: String,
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
    // A review only.
    #[serde(default)]
    id: String,
    commit: Option<Oid>,
    // A thread's comment only.
    #[serde(default)]
    viewer_did_author: bool,
    pull_request_review: Option<InReview>,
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
    viewer_can_reply: bool,
    #[serde(default)]
    viewer_can_resolve: bool,
    #[serde(default)]
    viewer_can_unresolve: bool,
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
    read_partly(answer).map(|(data, _)| data)
}

/// The data of `answer`, and what GitHub could not give of it: a
/// field it refused (checks the token may not read, for one) leaves
/// the rest readable, said apart.
fn read_partly<T: for<'a> Deserialize<'a>>(answer: &str) -> Result<(T, Vec<String>), HostError> {
    let answer: Answer<T> =
        serde_json::from_str(answer).map_err(|error| HostError::Unreadable(error.to_string()))?;
    match answer.data {
        Some(data) => Ok((
            data,
            answer
                .errors
                .into_iter()
                .map(|problem| problem.message.trim().to_string())
                .filter(|message| !message.is_empty())
                .map(|message| format!("GitHub left part of it out: {message}"))
                .collect(),
        )),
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
        &json!({ "owner": remote.owner, "name": remote.repository }),
    )?;
    let (data, notices): (QueueData, _) = read_partly(&answer)?;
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
        notices,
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

fn thread_comment(comment: Said) -> ThreadComment {
    ThreadComment {
        author: login(comment.author),
        text: comment.body,
        time: seconds(comment.created_at.as_deref().unwrap_or("")),
        url: comment.url,
        mine: comment.viewer_did_author,
        pending: comment
            .pull_request_review
            .is_some_and(|review| review.state == "PENDING"),
    }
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
    let comments: Vec<ThreadComment> = node.comments.all().map(thread_comment).collect();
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
        can_reply: node.viewer_can_reply,
        can_resolve: if node.is_resolved {
            node.viewer_can_unresolve
        } else {
            node.viewer_can_resolve
        },
        comments,
    })
}

/// The commit `viewer`'s last submitted review was made at, and when.
/// A review is a verdict, a text, or a thread it opened: GitHub also
/// makes one of each reply in a thread, which is no reading of the
/// change.
fn last_review(
    viewer: &str,
    reviews: &Nodes<Said>,
    threads: &Nodes<ThreadNode>,
) -> Option<(String, i64)> {
    let opened: Vec<&str> = threads
        .nodes
        .iter()
        .flatten()
        .filter_map(|thread| thread.comments.nodes.iter().flatten().next())
        .filter_map(|first| first.pull_request_review.as_ref())
        .map(|review| review.id.as_str())
        .collect();
    reviews
        .nodes
        .iter()
        .flatten()
        .filter(|review| {
            review
                .author
                .as_ref()
                .is_some_and(|author| author.login == viewer)
        })
        .filter(|review| match review.state.as_deref() {
            Some("PENDING") | None => false,
            Some("COMMENTED") => {
                !review.body.trim().is_empty()
                    || (!review.id.is_empty() && opened.contains(&review.id.as_str()))
            }
            Some(_) => true,
        })
        .filter_map(|review| {
            Some((
                review.commit.as_ref()?.oid.clone(),
                seconds(review.submitted_at.as_deref()?),
            ))
        })
        .max_by_key(|(_, time)| *time)
}

/// What `pull` says changes while it is reviewed, for `viewer`: their
/// last review, the one they have not submitted, and the threads.
/// Takes the threads and the reviews not submitted out of `pull`.
fn on_github(viewer: &str, pull: &mut Pull) -> OnGithub {
    let reviewed = last_review(viewer, &pull.reviews, &pull.review_threads);
    let pending = std::mem::take(&mut pull.waiting)
        .all()
        .find(|waiting| {
            waiting
                .author
                .as_ref()
                .is_some_and(|author| author.login == viewer)
        })
        .map(|waiting| Pending {
            url: waiting.url,
            comments: waiting.comments.total,
        });
    OnGithub {
        reviewed,
        pending,
        threads: std::mem::take(&mut pull.review_threads)
            .all()
            .filter_map(thread)
            .collect(),
    }
}

/// The pull request `number` of `remote`'s repository, read whole.
pub fn page(host: &dyn Host, remote: &Remote, number: u32) -> Result<Page, HostError> {
    let answer = host.graphql(
        &remote.host,
        &page_query(),
        &json!({ "owner": remote.owner, "name": remote.repository, "number": number }),
    )?;
    let (data, mut notices): (PageData, _) = read_partly(&answer)?;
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
    notices.extend(cut(&pull));
    let OnGithub {
        reviewed,
        pending,
        threads,
    } = on_github(&data.viewer.login, &mut pull);
    let mut remarks: Vec<Remark> = std::mem::take(&mut pull.comments)
        .all()
        .map(|said| (said, false))
        .chain(
            std::mem::take(&mut pull.reviews)
                .all()
                // One not submitted is nothing said yet.
                .filter(|said| said.state.as_deref() != Some("PENDING"))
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
        id: std::mem::take(&mut pull.id),
        viewer: data.viewer.login,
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
        reviewed,
        pending,
        reviewers,
        checks,
        remarks,
        threads,
        notices,
    })
}

/// What a light reading of a pull request says: where its two
/// branches are on GitHub, and what changed there while it was
/// reviewed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Afresh {
    pub base_id: String,
    pub head_id: String,
    pub github: OnGithub,
}

/// Reads again what changes on the pull request GitHub names `pull`
/// while it is reviewed, in one query: no page, no fetch.
pub fn read_again(host: &dyn Host, hostname: &str, pull: &str) -> Result<Afresh, HostError> {
    let answer = host.graphql(hostname, &again_query(), &json!({ "id": pull }))?;
    let data: NodeData = read(&answer)?;
    let mut node = data
        .node
        .filter(|node| !node.head_ref_oid.is_empty())
        .ok_or_else(|| {
            HostError::Failed(String::from("GitHub no longer has this pull request."))
        })?;
    Ok(Afresh {
        github: on_github(&data.viewer.login, &mut node),
        base_id: node.base_ref_oid,
        head_id: node.head_ref_oid,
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
    // The base by the commit GitHub names: a merged pull request's
    // branch is in its base by now, and the base branch may be gone.
    let base = if page.base_id.is_empty() {
        format!("+refs/heads/{}:{}", page.listed.base, fetched.base)
    } else {
        format!("+{}:{}", page.base_id, fetched.base)
    };
    // By its URL, not its name: fetched by name, git would also move
    // the remote-tracking branch (`origin/main`) under the user.
    let url = git.run(&["remote", "get-url", &remote.name])?;
    let output = git.output_within(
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
        FETCH_LIMIT,
    )?;
    let Some(output) = output else {
        return Err(HostError::Failed(format!(
            "git took more than {} minutes to fetch pull request #{number} from {} and was stopped. Try again, or run git fetch in a terminal to see why.",
            FETCH_LIMIT.as_secs() / 60,
            remote.name
        )));
    };
    if output.status != Some(0) {
        return Err(HostError::Failed(format!(
            "git could not fetch pull request #{number} from {}: {}",
            remote.name,
            output.stderr.trim()
        )));
    }
    Ok(fetched)
}

/// What a review says of the pull request as a whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Comment,
    Approve,
    RequestChanges,
}

/// A comment of a review, on lines of the change as GitHub shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Posted {
    pub path: String,
    pub side: Side,
    /// From 1, both in one hunk of the change.
    pub first: usize,
    pub last: usize,
    /// Markdown.
    pub text: String,
}

/// What tells the user that a review of theirs waits on GitHub, and
/// what to do about it.
pub const PENDING_REVIEW: &str = "A review of yours waits on GitHub, started there and not submitted. Submit or discard it on GitHub, then read the pull request again: until then Scry posts nothing on it.";

/// What GitHub says when a review is posted while another of the same
/// user waits.
const ONE_PENDING: &str = "one pending review";

/// What a mutation answered, or why `what` ("the review") was not
/// taken. An answer that did not come in time may have been taken all
/// the same, which is said: posted again, it would be there twice.
fn sent(answer: Result<String, HostError>, what: &str) -> Result<Value, HostError> {
    let answer = match answer {
        Ok(answer) => answer,
        Err(HostError::NoAnswer(host)) => {
            return Err(HostError::Unsent(format!(
                "{host} did not answer in time. It may have taken {what} all the same: look at the pull request on GitHub before you post again."
            )));
        }
        Err(HostError::Failed(said)) => return Err(refused(&said, what)),
        Err(other) => return Err(other),
    };
    let answer: Value =
        serde_json::from_str(&answer).map_err(|error| HostError::Unreadable(error.to_string()))?;
    let problems: Vec<&str> = answer["errors"]
        .as_array()
        .map(|errors| {
            errors
                .iter()
                .filter_map(|error| error["message"].as_str())
                .collect()
        })
        .unwrap_or_default();
    if !problems.is_empty() || answer["data"].is_null() {
        return Err(refused(&problems.join(" "), what));
    }
    Ok(answer)
}

/// Why GitHub did not take `what`, from what it said.
fn refused(said: &str, what: &str) -> HostError {
    if said.contains(ONE_PENDING) {
        return HostError::Unsent(String::from(PENDING_REVIEW));
    }
    HostError::Unsent(format!("GitHub did not take {what}: {}", said.trim()))
}

/// Posts one review on the pull request GitHub names `pull`, as it is
/// at the commit `head`: its verdict, its text and its comments, all at
/// once. Gives the review's page. This writes to GitHub: only an
/// explicit action of the user's calls it.
pub fn submit(
    host: &dyn Host,
    hostname: &str,
    pull: &str,
    head: &str,
    event: Event,
    body: &str,
    comments: &[Posted],
) -> Result<String, HostError> {
    let side = |side: Side| match side {
        Side::Old => "LEFT",
        Side::New => "RIGHT",
    };
    let threads: Vec<Value> = comments
        .iter()
        .map(|comment| {
            let mut thread = json!({
                "path": comment.path,
                "line": comment.last,
                "side": side(comment.side),
                "body": comment.text,
            });
            if comment.first < comment.last {
                thread["startLine"] = json!(comment.first);
                thread["startSide"] = json!(side(comment.side));
            }
            thread
        })
        .collect();
    let mut input = json!({
        "pullRequestId": pull,
        "commitOID": head,
        "event": match event {
            Event::Comment => "COMMENT",
            Event::Approve => "APPROVE",
            Event::RequestChanges => "REQUEST_CHANGES",
        },
        "threads": threads,
    });
    if !body.trim().is_empty() {
        input["body"] = json!(body.trim());
    }
    let answer = sent(
        host.graphql(
            hostname,
            "mutation($input:AddPullRequestReviewInput!){addPullRequestReview(input:$input){pullRequestReview{url}}}",
            &json!({ "input": input }),
        ),
        "the review",
    )?;
    Ok(
        answer["data"]["addPullRequestReview"]["pullRequestReview"]["url"]
            .as_str()
            .unwrap_or_default()
            .to_string(),
    )
}

/// Posts a reply in the thread GitHub names `thread`, and gives it as
/// GitHub has it. A reply that joined a review the user has not
/// submitted is on GitHub and nobody sees it: that is an error, said
/// with what to do.
pub fn reply(
    host: &dyn Host,
    hostname: &str,
    thread: &str,
    text: &str,
) -> Result<ThreadComment, HostError> {
    let answer = sent(
        host.graphql(
            hostname,
            &format!(
                "mutation($input:AddPullRequestReviewThreadReplyInput!){{addPullRequestReviewThreadReply(input:$input){{comment{{{THREAD_COMMENT}}}}}}}"
            ),
            &json!({ "input": { "pullRequestReviewThreadId": thread, "body": text.trim() } }),
        ),
        "the reply",
    )?;
    let comment = &answer["data"]["addPullRequestReviewThreadReply"]["comment"];
    if comment["pullRequestReview"]["state"] == "PENDING" {
        return Err(HostError::Unsent(String::from(
            "The reply is on GitHub, in a review of yours that waits there, not submitted: nobody sees it yet. Submit that review on GitHub; do not post the reply again.",
        )));
    }
    let said: Said = serde_json::from_value(comment.clone()).map_err(|_| {
        HostError::Unreadable(String::from(
            "GitHub took the reply, but its answer does not say what it holds: Read Again shows it.",
        ))
    })?;
    Ok(thread_comment(said))
}

/// Where a thread stands after it was resolved or opened again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Resolution {
    pub resolved: bool,
    /// The user may change it back.
    pub can_resolve: bool,
}

/// Resolves the thread GitHub names `thread`, or opens it again, and
/// gives where it stands as GitHub answers.
pub fn resolve(
    host: &dyn Host,
    hostname: &str,
    thread: &str,
    resolved: bool,
) -> Result<Resolution, HostError> {
    let mutation = if resolved {
        "resolveReviewThread"
    } else {
        "unresolveReviewThread"
    };
    let input = if resolved {
        "ResolveReviewThreadInput"
    } else {
        "UnresolveReviewThreadInput"
    };
    let answer = sent(
        host.graphql(
            hostname,
            &format!(
                "mutation($input:{input}!){{{mutation}(input:$input){{thread{{id isResolved viewerCanResolve viewerCanUnresolve}}}}}}"
            ),
            &json!({ "input": { "threadId": thread } }),
        ),
        "this",
    )?;
    let said = &answer["data"][mutation]["thread"];
    // GitHub took it: what it does not say is what was asked.
    let now = said["isResolved"].as_bool().unwrap_or(resolved);
    let back = if now {
        "viewerCanUnresolve"
    } else {
        "viewerCanResolve"
    };
    Ok(Resolution {
        resolved: now,
        can_resolve: said[back].as_bool().unwrap_or(true),
    })
}

/// The lines of one file the change shows on GitHub, hunk by hunk: a
/// review's comment can only be on those.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Hunk {
    /// The first line and how many, on each side; from 1.
    pub old: (usize, usize),
    pub new: (usize, usize),
}

impl Hunk {
    /// Whether lines `first..=last` of `side` are all in this hunk.
    pub fn holds(&self, side: Side, first: usize, last: usize) -> bool {
        let (start, count) = match side {
            Side::Old => self.old,
            Side::New => self.new,
        };
        count > 0 && first >= start && last < start + count && first <= last
    }
}

/// The hunks of the file `path` between `base` and `head`, with the
/// three lines of context GitHub shows around a change; `old_path` is
/// its path in `base` when it was renamed, and the hunks are then those
/// of the renamed file, not of a file wholly added. What the user set
/// for their own diffs (context between hunks, algorithm, a text
/// conversion) is left out: GitHub does not know it.
pub fn hunks(
    git: &dyn Git,
    base: &str,
    head: &str,
    old_path: Option<&str>,
    path: &str,
) -> Result<Vec<Hunk>, GitError> {
    // `GitCli` has git read paths as they are written: `pages/[id].tsx`
    // is no pattern.
    let mut arguments = vec![
        "diff",
        "--unified=3",
        "--inter-hunk-context=0",
        "--diff-algorithm=myers",
        "--indent-heuristic",
        "--no-color",
        "--no-ext-diff",
        "--no-textconv",
        if old_path.is_some() {
            "--find-renames"
        } else {
            "--no-renames"
        },
        "--end-of-options",
        base,
        head,
        "--",
        path,
    ];
    arguments.extend(old_path);
    let diff = git.run(&arguments)?;
    // `@@ -28,12 +28,24 @@`; a count left out is 1.
    let range = |text: &str| -> Option<(usize, usize)> {
        let (start, count) = text.split_once(',').unwrap_or((text, "1"));
        Some((start.parse().ok()?, count.parse().ok()?))
    };
    Ok(diff
        .lines()
        .filter_map(|line| {
            let mut fields = line.strip_prefix("@@ -")?.split(' ');
            let old = range(fields.next()?)?;
            let new = range(fields.next()?.strip_prefix('+')?)?;
            Some(Hunk { old, new })
        })
        .collect())
}

/// A private comment of the user's, and where a review would post it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Landing {
    pub comment: Comment,
    /// The lines it lands on in the change GitHub shows, on its side;
    /// `None` when it goes into the review's text: its lines are gone,
    /// or are not in what the change shows.
    pub lines: Option<(usize, usize)>,
    /// The path it is posted on: the file's name in the change, which a
    /// rename since the comment was written may have changed.
    pub path: String,
}

/// The comments of `comments` not done, each with where a review of the
/// change from `base` to `head` would post it. `files` are the files of
/// that whole change and `read` gives the text of one, `None` when it
/// has none to read.
pub fn landings(
    git: &dyn Git,
    base: &str,
    head: &str,
    files: &[ChangedFile],
    comments: &[Comment],
    read: &dyn Fn(&ChangedFile) -> Option<TextDiff>,
) -> Vec<Landing> {
    comments
        .iter()
        .filter(|comment| !comment.done)
        .map(|comment| {
            let (lines, path) = match lands(git, base, head, files, comment, read) {
                Some((lines, path)) => (Some(lines), path),
                None => (None, comment.path.clone()),
            };
            Landing {
                lines,
                path,
                comment: comment.clone(),
            }
        })
        .collect()
}

fn lands(
    git: &dyn Git,
    base: &str,
    head: &str,
    files: &[ChangedFile],
    comment: &Comment,
    read: &dyn Fn(&ChangedFile) -> Option<TextDiff>,
) -> Option<((usize, usize), String)> {
    let old = comment.side == comments::Side::Old;
    let file = files.iter().find(|file| {
        if old {
            file.old_path.as_deref().unwrap_or(&file.path) == comment.path
        } else {
            // Written before the file was renamed, it follows it.
            comment.is_on(&file.path, file.old_path.as_deref())
        }
    })?;
    // The old side of a renamed file: which of its two paths GitHub
    // wants there was never tried, and one comment it refuses takes
    // the whole review with it.
    if old && file.old_path.is_some() {
        return None;
    }
    let text = read(file)?;
    let (lines, side) = if old {
        (&text.old_lines, Side::Old)
    } else {
        (&text.new_lines, Side::New)
    };
    let Place::At { first, last } = comment.place(lines) else {
        return None;
    };
    hunks(git, base, head, file.old_path.as_deref(), &file.path)
        .is_ok_and(|hunks| hunks.iter().any(|hunk| hunk.holds(side, first, last)))
        .then(|| ((first, last), file.path.clone()))
}

/// A review ready to post.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Composed {
    /// The review's text, with the comments that go into it.
    pub text: String,
    pub on_lines: Vec<Posted>,
    /// The comments it carries, by id: those leave the drafts once
    /// GitHub took it, and no other.
    pub carried: Vec<String>,
}

impl Composed {
    /// Nothing to say: GitHub takes it only as an approval.
    pub fn is_empty(&self) -> bool {
        self.text.is_empty() && self.on_lines.is_empty()
    }
}

/// "**`greet.txt`, line 3**", before a comment that goes into the
/// review's text.
fn heading(comment: &Comment) -> String {
    let lines = if comment.first == comment.last {
        format!("line {}", comment.first)
    } else {
        format!("lines {}–{}", comment.first, comment.last)
    };
    let before = match comment.side {
        comments::Side::Old => ", before the change",
        comments::Side::New => "",
    };
    format!("**`{}`, {lines}{before}**", comment.path)
}

/// The review that says `body` and carries those of `landings` named
/// by `ids`: each on its lines, or in the text under its file's name
/// when it lands on none. With `in_text` they all go into the text:
/// what is left to do when GitHub refuses a comment's lines.
pub fn compose(body: &str, landings: &[Landing], ids: &[String], in_text: bool) -> Composed {
    let mut composed = Composed {
        text: body.trim().to_string(),
        on_lines: Vec::new(),
        carried: Vec::new(),
    };
    for Landing {
        comment,
        lines,
        path,
    } in landings
    {
        if !ids.contains(&comment.id) {
            continue;
        }
        composed.carried.push(comment.id.clone());
        match lines.filter(|_| !in_text) {
            Some((first, last)) => composed.on_lines.push(Posted {
                path: path.clone(),
                side: match comment.side {
                    comments::Side::Old => Side::Old,
                    comments::Side::New => Side::New,
                },
                first,
                last,
                text: comment.text.clone(),
            }),
            None => {
                if !composed.text.is_empty() {
                    composed.text.push_str("\n\n");
                }
                composed
                    .text
                    .push_str(&format!("{}\n\n{}", heading(comment), comment.text));
            }
        }
    }
    composed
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
        // No host, or no repository.
        assert_eq!(parse_remote("https:///acme/app"), None);
        assert_eq!(parse_remote("git@:acme/app.git"), None);
        assert_eq!(parse_remote("https://github.com/acme/.git"), None);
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
    fn a_hunk_holds_the_lines_it_shows() {
        let hunk = Hunk {
            old: (10, 0),
            new: (11, 4),
        };
        assert!(hunk.holds(Side::New, 11, 14));
        assert!(!hunk.holds(Side::New, 13, 15));
        assert!(!hunk.holds(Side::New, 10, 11));
        // Nothing of the old side shows where lines were only added.
        assert!(!hunk.holds(Side::Old, 10, 10));
    }

    #[test]
    fn a_thread_s_lines_are_the_end_of_its_hunk_on_its_side() {
        let hunk = "@@ -28,4 +28,6 @@ type Extension\n \tOwner() string\n-old\n+one\n+two\n\\ No newline at end of file";
        assert_eq!(hunk_lines(hunk, Side::New, 2), ["one", "two"]);
        assert_eq!(hunk_lines(hunk, Side::Old, 2), ["\tOwner() string", "old"]);
        assert_eq!(hunk_lines(hunk, Side::New, 9).len(), 3);
    }
}
