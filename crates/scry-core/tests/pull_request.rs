//! Reading pull requests: GitHub's answers, played by a test's own host,
//! and the fetch of a pull request's commits from a real repository in a
//! temporary directory that stands for GitHub.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use scry_core::branch_review::{Range, Review};
use scry_core::git::GitCli;
use scry_core::pull_request::{
    self, CheckState, Decision, Event, Host, HostError, Hunk, Posted, Remote, Side, State, Verdict,
    Why,
};
use serde_json::{Value, json};
use tempfile::TempDir;

/// Answers every query with the same JSON, and remembers what was
/// asked: the host, the query and its variables.
struct Played {
    answer: String,
    asked: RefCell<Vec<(String, String, Value)>>,
}

impl Played {
    fn new(answer: &str) -> Played {
        Played {
            answer: answer.to_string(),
            asked: RefCell::new(Vec::new()),
        }
    }
}

impl Host for Played {
    fn graphql(&self, host: &str, query: &str, variables: &Value) -> Result<String, HostError> {
        self.asked
            .borrow_mut()
            .push((host.to_string(), query.to_string(), variables.clone()));
        Ok(self.answer.clone())
    }
}

fn acme() -> Remote {
    Remote {
        name: String::from("origin"),
        host: String::from("github.com"),
        owner: String::from("acme"),
        repository: String::from("app"),
    }
}

const QUEUE: &str = r#"{"data":{"viewer":{"login":"me"},"repository":{"nameWithOwner":"acme/app","pullRequests":{"totalCount":73,"nodes":[
  {"number":15,"title":"Bump NetworkKit","isDraft":false,"updatedAt":"2026-11-30T14:42:08Z","author":{"login":"dependabot"},"baseRefName":"main","headRefName":"deps/networkkit","additions":6,"deletions":6,"changedFiles":2,"reviewDecision":"REVIEW_REQUIRED","commits":{"totalCount":1,"nodes":[{"commit":{"statusCheckRollup":{"state":"SUCCESS"}}}]},"reviewRequests":{"nodes":[{"requestedReviewer":null},{"requestedReviewer":{"__typename":"Team","name":"core"}}]}},
  {"number":14,"title":"Retry failed uploads","isDraft":true,"updatedAt":"2026-11-29T10:00:00Z","author":{"login":"me"},"baseRefName":"main","headRefName":"feature/retry","additions":412,"deletions":88,"changedFiles":14,"reviewDecision":"CHANGES_REQUESTED","commits":{"totalCount":7,"nodes":[{"commit":{"statusCheckRollup":{"state":"FAILURE"}}}]},"reviewRequests":{"nodes":[]}},
  null,
  {"number":12,"title":"Migrate settings","isDraft":false,"updatedAt":"2026-11-28T09:00:00Z","author":null,"baseRefName":"release","headRefName":"settings","additions":1204,"deletions":640,"changedFiles":38,"reviewDecision":null,"commits":{"totalCount":5,"nodes":[{"commit":{"statusCheckRollup":null}}]},"reviewRequests":{"nodes":[{"requestedReviewer":{"__typename":"User","login":"me"}}]}}
]}}}}"#;

#[test]
fn the_queue_lists_what_asks_for_the_user_first() {
    let host = Played::new(QUEUE);
    let queue = pull_request::queue(&host, &acme()).unwrap();

    assert_eq!(queue.repository, "acme/app");
    assert_eq!(queue.viewer, "me");
    assert_eq!(queue.total, 73);
    let numbers: Vec<(u32, Why)> = queue
        .pulls
        .iter()
        .map(|pull| (pull.number, pull.why))
        .collect();
    assert_eq!(
        numbers,
        [
            (12, Why::ReviewRequested),
            (14, Why::Mine),
            (15, Why::Other)
        ]
    );
    let mine = &queue.pulls[1];
    assert!(mine.draft);
    assert_eq!(
        (mine.added, mine.removed, mine.files, mine.commits),
        (412, 88, 14, 7)
    );
    assert_eq!(mine.decision, Decision::ChangesRequested);
    assert_eq!(mine.checks, CheckState::Failed);
    assert_eq!(
        (mine.base.as_str(), mine.head.as_str()),
        ("main", "feature/retry")
    );
    // An account that is gone, and a commit with no check.
    assert_eq!(queue.pulls[0].author, "");
    assert_eq!(queue.pulls[0].checks, CheckState::None);
    assert_eq!(queue.pulls[0].decision, Decision::None);
    assert_eq!(queue.pulls[2].checks, CheckState::Passed);

    let asked = host.asked.borrow();
    assert_eq!(asked[0].0, "github.com");
    assert_eq!(asked[0].2, json!({ "owner": "acme", "name": "app" }));
}

fn page_answer(head: &str, base: &str) -> String {
    format!(
        r#"{{"data":{{"viewer":{{"login":"me"}},"repository":{{"pullRequest":{{
  "id":"PR_7","number":7,"title":"Greet by name","isDraft":false,"updatedAt":"2026-11-30T14:42:08Z","author":{{"login":"sam"}},
  "baseRefName":"main","headRefName":"feature/greet","additions":3,"deletions":1,"changedFiles":1,"reviewDecision":"CHANGES_REQUESTED",
  "state":"OPEN","body":"Greets **by name**.","url":"https://github.com/acme/app/pull/7","baseRefOid":"{base}","headRefOid":"{head}",
  "labels":{{"nodes":[{{"name":"feature"}}]}},
  "commits":{{"totalCount":2,"nodes":[{{"commit":{{"statusCheckRollup":{{"state":"FAILURE","contexts":{{"nodes":[
    {{"__typename":"CheckRun","name":"build","status":"COMPLETED","conclusion":"SUCCESS","detailsUrl":"https://ci/1"}},
    {{"__typename":"CheckRun","name":"test","status":"COMPLETED","conclusion":"FAILURE","detailsUrl":"https://ci/2"}},
    {{"__typename":"CheckRun","name":"lint","status":"IN_PROGRESS","conclusion":null,"detailsUrl":null}},
    {{"__typename":"CheckRun","name":"deploy","status":"COMPLETED","conclusion":"SKIPPED","detailsUrl":null}},
    {{"__typename":"StatusContext","context":"licence","state":"SUCCESS","targetUrl":null}}
  ]}}}}}}}}]}},
  "reviewRequests":{{"nodes":[{{"requestedReviewer":{{"__typename":"User","login":"me"}}}}]}},
  "latestOpinionatedReviews":{{"nodes":[{{"author":{{"login":"alex"}},"state":"CHANGES_REQUESTED"}},{{"author":{{"login":"me"}},"state":"APPROVED"}}]}},
  "comments":{{"nodes":[{{"author":{{"login":"sam"}},"body":"Ready again.","createdAt":"2026-11-30T12:00:00Z","url":"https://c/2"}}]}},
  "reviews":{{"nodes":[
    {{"author":{{"login":"alex"}},"state":"CHANGES_REQUESTED","body":"","submittedAt":"2026-11-29T12:00:00Z","url":"https://r/1"}},
    {{"author":{{"login":"alex"}},"state":"COMMENTED","body":"","submittedAt":"2026-11-29T13:00:00Z","url":"https://r/2"}}
  ]}},
  "reviewThreads":{{"nodes":[
    {{"id":"T1","isResolved":false,"isOutdated":false,"viewerCanReply":true,"viewerCanResolve":true,"viewerCanUnresolve":false,"path":"greet.txt","line":3,"startLine":2,"originalLine":3,"originalStartLine":2,"diffSide":"RIGHT",
      "comments":{{"nodes":[
        {{"author":{{"login":"alex"}},"body":"Why two lines?","createdAt":"2026-11-29T12:00:00Z","url":"https://t/1","diffHunk":"@@ -1,2 +1,4 @@\n hello\n-world\n+dear\n+name"}},
        {{"author":{{"login":"me"}},"body":"Done.","createdAt":"2026-11-29T15:00:00Z","url":"https://t/2","diffHunk":"@@ -1,2 +1,4 @@\n hello","viewerDidAuthor":true,"pullRequestReview":{{"state":"PENDING"}}}}
      ]}}}},
    {{"id":"T2","isResolved":true,"isOutdated":true,"viewerCanReply":true,"viewerCanResolve":false,"viewerCanUnresolve":true,"path":"greet.txt","line":null,"startLine":null,"originalLine":2,"originalStartLine":null,"diffSide":"LEFT",
      "comments":{{"nodes":[{{"author":null,"body":"Keep it?","createdAt":"2026-11-29T12:00:00Z","url":"https://t/3","diffHunk":"@@ -1,2 +1,4 @@\n hello\n-world"}}]}}}},
    {{"id":"T3","isResolved":false,"isOutdated":false,"path":"greet.txt","line":null,"startLine":null,"originalLine":null,"originalStartLine":null,"diffSide":"RIGHT",
      "comments":{{"nodes":[{{"author":{{"login":"alex"}},"body":"Rename the file?","createdAt":"2026-11-29T12:00:00Z","url":"https://t/4","diffHunk":""}}]}}}}
  ]}}
}}}}}}}}"#
    )
}

#[test]
fn a_pull_request_is_read_whole() {
    let host = Played::new(&page_answer("aaa", "bbb"));
    let page = pull_request::page(&host, &acme(), 7).unwrap();

    assert_eq!(page.listed.number, 7);
    assert_eq!((page.id.as_str(), page.viewer.as_str()), ("PR_7", "me"));
    assert_eq!(page.listed.why, Why::ReviewRequested);
    assert_eq!(page.state, State::Open);
    assert_eq!(page.body, "Greets **by name**.");
    assert_eq!(page.labels, ["feature"]);
    assert_eq!(
        (page.head_id.as_str(), page.base_id.as_str()),
        ("aaa", "bbb")
    );
    // Asked and not answered first; an earlier opinion of someone asked
    // again does not show twice.
    let reviewers: Vec<(&str, Verdict)> = page
        .reviewers
        .iter()
        .map(|reviewer| (reviewer.name.as_str(), reviewer.verdict))
        .collect();
    assert_eq!(
        reviewers,
        [("me", Verdict::Asked), ("alex", Verdict::ChangesRequested)]
    );
    let checks: Vec<(&str, CheckState)> = page
        .checks
        .iter()
        .map(|check| (check.name.as_str(), check.state))
        .collect();
    assert_eq!(
        checks,
        [
            ("build", CheckState::Passed),
            ("test", CheckState::Failed),
            ("lint", CheckState::Pending),
            ("deploy", CheckState::Skipped),
            ("licence", CheckState::Passed),
        ]
    );
    assert_eq!(page.checks[1].url, "https://ci/2");
    // A verdict with no text stays; a review that only carried threads
    // does not. Oldest first.
    let remarks: Vec<(&str, &str, Option<Verdict>)> = page
        .remarks
        .iter()
        .map(|remark| (remark.author.as_str(), remark.text.as_str(), remark.verdict))
        .collect();
    assert_eq!(
        remarks,
        [
            ("alex", "", Some(Verdict::ChangesRequested)),
            ("sam", "Ready again.", None)
        ]
    );

    let asked = host.asked.borrow();
    assert_eq!(asked[0].2["number"], json!(7));
}

#[test]
fn a_thread_knows_its_lines_and_their_text() {
    let host = Played::new(&page_answer("aaa", "bbb"));
    let page = pull_request::page(&host, &acme(), 7).unwrap();
    let [on_lines, gone, on_file] = &page.threads[..] else {
        panic!("three threads: {:?}", page.threads);
    };

    assert_eq!(on_lines.side, Side::New);
    assert_eq!((on_lines.first, on_lines.last), (2, 3));
    assert_eq!(on_lines.on, ["dear", "name"]);
    assert!(!on_lines.resolved && !on_lines.outdated);
    let said: Vec<(&str, &str)> = on_lines
        .comments
        .iter()
        .map(|comment| (comment.author.as_str(), comment.text.as_str()))
        .collect();
    assert_eq!(said, [("alex", "Why two lines?"), ("me", "Done.")]);
    // The reply is the user's, written on GitHub in a review not
    // submitted yet.
    let whose: Vec<(bool, bool)> = on_lines
        .comments
        .iter()
        .map(|comment| (comment.mine, comment.pending))
        .collect();
    assert_eq!(whose, [(false, false), (true, true)]);

    // Its lines are gone from the change: where it was written.
    assert_eq!(gone.side, Side::Old);
    assert_eq!((gone.first, gone.last), (2, 2));
    assert_eq!(gone.on, ["world"]);
    assert!(gone.resolved && gone.outdated);
    assert_eq!(gone.comments[0].author, "");

    // On the whole file.
    assert_eq!((on_file.first, on_file.last), (0, 0));
    assert!(on_file.on.is_empty());

    // What the user may do, as GitHub says: resolve one, open the
    // other again, and nothing on a thread that says nothing of it.
    assert!(on_lines.can_reply && on_lines.can_resolve);
    assert!(gone.can_resolve);
    assert!(!on_file.can_reply && !on_file.can_resolve);
}

#[test]
fn what_github_refuses_is_said() {
    let host =
        Played::new(r#"{"data":null,"errors":[{"message":"Could not resolve to a Repository."}]}"#);
    let error = pull_request::queue(&host, &acme()).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Could not resolve to a Repository.")
    );

    let host =
        Played::new(r#"{"data":{"viewer":{"login":"me"},"repository":{"pullRequest":null}}}"#);
    let error = pull_request::page(&host, &acme(), 9).unwrap_err();
    assert!(error.to_string().contains("#9 was not found"), "{error}");

    let host = Played::new("<html>");
    assert!(matches!(
        pull_request::queue(&host, &acme()),
        Err(HostError::Unreadable(_))
    ));
}

#[test]
fn a_review_is_posted_whole_at_once() {
    let host = Played::new(
        r#"{"data":{"addPullRequestReview":{"pullRequestReview":{"url":"https://github.com/acme/app/pull/7#pullrequestreview-1"}}}}"#,
    );
    let comments = [
        Posted {
            path: String::from("greet.txt"),
            side: Side::New,
            first: 2,
            last: 3,
            text: String::from("Why two lines?"),
        },
        Posted {
            path: String::from("greet.txt"),
            side: Side::Old,
            first: 2,
            last: 2,
            text: String::from("Keep it?"),
        },
    ];

    let url = pull_request::submit(
        &host,
        "github.com",
        "PR_7",
        "aaa",
        Event::RequestChanges,
        " Two things.\n",
        &comments,
    )
    .unwrap();

    assert_eq!(
        url,
        "https://github.com/acme/app/pull/7#pullrequestreview-1"
    );
    let asked = host.asked.borrow();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].1.contains("addPullRequestReview(input:$input)"));
    assert_eq!(
        asked[0].2,
        json!({ "input": {
            "pullRequestId": "PR_7",
            "commitOID": "aaa",
            "event": "REQUEST_CHANGES",
            "body": "Two things.",
            "threads": [
                { "path": "greet.txt", "line": 3, "side": "RIGHT", "startLine": 2, "startSide": "RIGHT", "body": "Why two lines?" },
                { "path": "greet.txt", "line": 2, "side": "LEFT", "body": "Keep it?" },
            ],
        }})
    );
}

#[test]
fn an_approval_needs_no_text() {
    let host = Played::new(
        r#"{"data":{"addPullRequestReview":{"pullRequestReview":{"url":"https://r/2"}}}}"#,
    );
    pull_request::submit(
        &host,
        "github.com",
        "PR_7",
        "aaa",
        Event::Approve,
        "  ",
        &[],
    )
    .unwrap();
    assert_eq!(
        host.asked.borrow()[0].2,
        json!({ "input": { "pullRequestId": "PR_7", "commitOID": "aaa", "event": "APPROVE", "threads": [] }})
    );
}

#[test]
fn a_reply_and_a_resolution_name_their_thread() {
    let host = Played::new(r#"{"data":{"x":{}}}"#);
    pull_request::reply(&host, "github.com", "T1", "Done.\n").unwrap();
    pull_request::resolve(&host, "github.com", "T1", true).unwrap();
    pull_request::resolve(&host, "github.com", "T1", false).unwrap();

    let asked = host.asked.borrow();
    assert!(asked[0].1.contains("addPullRequestReviewThreadReply"));
    assert_eq!(
        asked[0].2,
        json!({ "input": { "pullRequestReviewThreadId": "T1", "body": "Done." }})
    );
    assert!(asked[1].1.contains("{resolveReviewThread"));
    assert!(asked[2].1.contains("{unresolveReviewThread"));
    assert_eq!(asked[2].2, json!({ "input": { "threadId": "T1" }}));
}

#[test]
fn what_github_refuses_to_take_is_said() {
    let host = Played::new(
        r#"{"data":{"addPullRequestReview":null},"errors":[{"message":"Can not approve your own pull request"}]}"#,
    );
    let error = pull_request::submit(&host, "github.com", "PR_7", "aaa", Event::Approve, "", &[])
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("Can not approve your own pull request"),
        "{error}"
    );

    let host = Played::new(r#"{"data":null,"errors":[{"message":"Resource not accessible"}]}"#);
    assert!(pull_request::reply(&host, "github.com", "T1", "x").is_err());
    assert!(pull_request::resolve(&host, "github.com", "T1", true).is_err());
}

/// Two throwaway repositories: one stands for GitHub, with a pull
/// request's head under `refs/pull/7/head`; the other is the user's,
/// with it as `origin`.
struct Repos {
    root: TempDir,
}

impl Repos {
    fn new() -> Repos {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("gitconfig"), "").unwrap();
        let repos = Repos { root };
        for name in ["github", "mine"] {
            fs::create_dir(repos.root.path().join(name)).unwrap();
            repos.git(name, &["init", "--quiet", "--initial-branch=main"]);
        }
        repos
    }

    fn path(&self, name: &str) -> PathBuf {
        self.root.path().join(name)
    }

    fn git(&self, name: &str, args: &[&str]) -> String {
        let done = Command::new("git")
            .arg("-C")
            .arg(self.path(name))
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.root.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Scry Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Scry Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}");
        String::from_utf8_lossy(&done.stdout).trim().to_string()
    }

    fn commit(&self, name: &str, path: &str, content: &str, message: &str) {
        fs::write(self.path(name).join(path), content).unwrap();
        self.git(name, &["add", "--", path]);
        self.git(name, &["commit", "--quiet", "-m", message]);
    }

    fn cli(&self, name: &str) -> GitCli {
        GitCli::new(self.path(name))
            .with_env(
                "GIT_CONFIG_GLOBAL",
                &self.root.path().join("gitconfig").display().to_string(),
            )
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
    }
}

#[test]
fn a_pull_request_s_commits_are_fetched_out_of_the_user_s_branches() {
    let repos = Repos::new();
    repos.commit("github", "greet.txt", "hello\nworld\n", "start");
    repos.git("github", &["switch", "--quiet", "-c", "feature/greet"]);
    repos.commit("github", "greet.txt", "hello\ndear\nworld\n", "dear");
    repos.commit("github", "greet.txt", "hello\ndear\nname\n", "name");
    let head = repos.git("github", &["rev-parse", "HEAD"]);
    // What GitHub keeps for every pull request; the branch itself may
    // be in a fork.
    repos.git("github", &["update-ref", "refs/pull/7/head", &head]);
    repos.git("github", &["switch", "--quiet", "main"]);
    repos.git("github", &["branch", "--quiet", "-D", "feature/greet"]);
    let base = repos.git("github", &["rev-parse", "main"]);
    let github = repos.path("github").display().to_string();
    repos.git("mine", &["remote", "add", "origin", &github]);

    let git = repos.cli("mine");
    let host = Played::new(&page_answer(&head, &base));
    let page = pull_request::page(&host, &acme(), 7).unwrap();
    let fetched = pull_request::fetch(&git, &acme(), &page).unwrap();

    assert_eq!(fetched.head, "refs/scry/pull/7/head");
    assert_eq!(repos.git("mine", &["rev-parse", &fetched.head]), head);
    assert_eq!(repos.git("mine", &["rev-parse", &fetched.base]), base);
    // No branch, no tag, nothing checked out.
    assert_eq!(repos.git("mine", &["branch", "--all"]), "");

    let review = Review::open(&git, &fetched.head, &fetched.base).unwrap();
    let subjects: Vec<&str> = review
        .commits
        .iter()
        .map(|commit| commit.subject.as_str())
        .collect();
    assert_eq!(subjects, ["dear", "name"]);
    assert_eq!(
        review.key(Range::All),
        "refs/scry/pull/7/base...refs/scry/pull/7/head"
    );

    // What GitHub shows of the file: the change and three lines around
    // it, which is all of this small file.
    assert_eq!(
        pull_request::hunks(&git, &review.merge_base, &fetched.head, "greet.txt").unwrap(),
        [Hunk {
            old: (1, 2),
            new: (1, 3)
        }]
    );
    assert!(
        pull_request::hunks(&git, &review.merge_base, &fetched.head, "other.txt")
            .unwrap()
            .is_empty()
    );

    // Already there, at the commits GitHub names: the network is not
    // asked, so a remote that is gone does not matter.
    repos.git("mine", &["remote", "set-url", "origin", "/nowhere"]);
    assert_eq!(pull_request::fetch(&git, &acme(), &page).unwrap(), fetched);

    // GitHub names another commit: it must be fetched, and cannot be.
    let moved = pull_request::page(&Played::new(&page_answer(&base, &base)), &acme(), 7).unwrap();
    let error = pull_request::fetch(&git, &acme(), &moved).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("could not fetch pull request #7"),
        "{error}"
    );
}

#[test]
fn the_remote_read_is_the_one_gh_would_choose() {
    let repos = Repos::new();
    let git = repos.cli("mine");
    assert!(matches!(
        pull_request::remote(&git),
        Err(HostError::NoRemote)
    ));

    repos.git("mine", &["remote", "add", "backup", "/srv/git/app.git"]);
    repos.git(
        "mine",
        &["remote", "add", "fork", "git@github.com:me/app.git"],
    );
    assert_eq!(pull_request::remote(&git).unwrap().owner, "me");

    repos.git(
        "mine",
        &["remote", "add", "origin", "https://github.com/acme/app.git"],
    );
    let remote = pull_request::remote(&git).unwrap();
    assert_eq!(
        (
            remote.name.as_str(),
            remote.host.as_str(),
            remote.owner.as_str(),
            remote.repository.as_str()
        ),
        ("origin", "github.com", "acme", "app")
    );

    // A fork's pull requests are its parent's.
    repos.git(
        "mine",
        &["remote", "add", "upstream", "git@github.com:parent/app.git"],
    );
    assert_eq!(pull_request::remote(&git).unwrap().owner, "parent");

    // What `gh repo set-default` marked wins.
    repos.git("mine", &["config", "remote.fork.gh-resolved", "base"]);
    assert_eq!(pull_request::remote(&git).unwrap().name, "fork");

    // A URL rewritten to something that names no repository is read as
    // written.
    repos.git(
        "mine",
        &["config", "url./srv/mirror/.insteadOf", "git@github.com:me/"],
    );
    assert_eq!(pull_request::remote(&git).unwrap().owner, "me");
}

/// What `gh auth status --json hosts` says becomes the accounts, the
/// host github.com and each host's active account first; anything else
/// is no list at all.
#[test]
fn gh_s_accounts_are_read_from_its_status() {
    use scry_core::pull_request::{accounts, version};

    let said = r#"{"hosts":{"ghe.acme.test":[{"state":"error","active":true,"host":"ghe.acme.test","login":"ann","scopes":""}],"github.com":[{"state":"success","active":false,"host":"github.com","login":"old","scopes":"repo"},{"state":"success","active":true,"host":"github.com","login":"ann","tokenSource":"keyring","scopes":"gist, read:org, repo","gitProtocol":"ssh"}]}}"#;
    let read = accounts(said).unwrap();
    let listed: Vec<(&str, &str, bool, bool)> = read
        .iter()
        .map(|account| {
            (
                account.host.as_str(),
                account.login.as_str(),
                account.active,
                account.signed_in,
            )
        })
        .collect();
    assert_eq!(
        listed,
        [
            ("github.com", "ann", true, true),
            ("github.com", "old", false, true),
            ("ghe.acme.test", "ann", true, false),
        ]
    );
    assert_eq!(read[0].scopes, "gist, read:org, repo");
    assert_eq!(accounts(r#"{"hosts":{}}"#), Some(Vec::new()));
    assert_eq!(accounts("You are not logged into any GitHub hosts."), None);
    assert_eq!(accounts(""), None);

    assert_eq!(
        version("gh version 2.103.3 (2026-10-26)\nhttps://github.com/cli/cli\n"),
        "2.103.3"
    );
    assert_eq!(version(""), "");
}

/// With a token, the request goes to GitHub's API of the remote's host
/// through curl, the token on its standard input and in no argument;
/// the answer's status says when the token is refused.
#[test]
fn a_token_asks_github_s_api_without_gh() {
    use scry_core::pull_request::{Host, TokenHost, api_url, curl_config, http_answer};
    use std::os::unix::fs::PermissionsExt;

    assert_eq!(api_url("github.com"), "https://api.github.com/graphql");
    assert_eq!(
        api_url("ghe.acme.test"),
        "https://ghe.acme.test/api/graphql"
    );

    // What curl reads: quotes and backslashes of the request escaped.
    let config = curl_config(
        "https://api.github.com/graphql",
        "ghp_secret",
        r#"{"query":"query{a(b:\"c\\n\")}"}"#,
    );
    assert!(
        config.contains("url = \"https://api.github.com/graphql\"\n"),
        "{config}"
    );
    assert!(
        config.contains("header = \"Authorization: bearer ghp_secret\"\n"),
        "{config}"
    );
    assert!(
        config.contains(r#"data-binary = "{\"query\":\"query{a(b:\\\"c\\\\n\\\")}\"}""#),
        "{config}"
    );
    assert!(
        config.ends_with("write-out = \"\\n%{http_code}\"\n"),
        "{config}"
    );

    // The status line after the answer.
    assert_eq!(
        http_answer("github.com", "{\"data\":{}}\n200").unwrap(),
        "{\"data\":{}}"
    );
    let refused = http_answer("github.com", "{\"message\":\"Bad credentials\"}\n401").unwrap_err();
    assert!(
        refused.to_string().contains("github.com refused the token"),
        "{refused}"
    );
    let forbidden = http_answer(
        "github.com",
        "{\"message\":\"Resource protected by organization SAML enforcement.\"}\n403",
    )
    .unwrap_err();
    assert!(
        forbidden.to_string().contains(
            "did not let the token do this: Resource protected by organization SAML enforcement."
        ),
        "{forbidden}"
    );
    let down = http_answer("github.com", "<html>Bad gateway</html>\n502").unwrap_err();
    assert!(
        down.to_string().contains("github.com answered 502"),
        "{down}"
    );

    // A curl of the test's own: it keeps what it was given and answers.
    let folder = tempfile::tempdir().unwrap();
    let curl = folder.path().join("curl");
    let seen = folder.path().join("seen");
    fs::write(
        &curl,
        format!(
            "#!/bin/sh\necho \"$@\" > '{0}.args'\ncat > '{0}'\nprintf '{{\"data\":{{\"viewer\":{{\"login\":\"ann\"}}}}}}\\n200'\n",
            seen.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let host = TokenHost::new([(String::from("GitHub.com"), String::from(" ghp_secret\n"))])
        .with_curl(curl);
    assert_eq!(host.login("github.com").unwrap(), "ann");
    let given = fs::read_to_string(&seen).unwrap();
    assert!(
        given.contains("header = \"Authorization: bearer ghp_secret\"\n"),
        "{given}"
    );
    assert!(
        given.contains("url = \"https://api.github.com/graphql\"\n"),
        "{given}"
    );
    let arguments = fs::read_to_string(folder.path().join("seen.args")).unwrap();
    assert!(!arguments.contains("ghp_secret"), "{arguments}");
    assert!(arguments.contains("--config -"), "{arguments}");

    // A host with no token says where to give one.
    let none = host
        .graphql("ghe.acme.test", "query{viewer{login}}", &json!({}))
        .unwrap_err();
    assert!(
        none.to_string()
            .contains("Scry has no token for ghe.acme.test"),
        "{none}"
    );
}
