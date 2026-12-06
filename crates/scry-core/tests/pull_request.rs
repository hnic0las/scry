//! Reading pull requests: GitHub's answers, played by a test's own host,
//! and the fetch of a pull request's commits from a real repository in a
//! temporary directory that stands for GitHub.

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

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

/// A light reading gives what the page gives of the threads, the review
/// not submitted and the last review, asked by the pull request's id,
/// with nothing else.
#[test]
fn a_pull_request_is_read_again_lightly() {
    let page: Value = serde_json::from_str(&page_answer("bbb", "aaa")).unwrap();
    let mut node = page["data"]["repository"]["pullRequest"].clone();
    node["waiting"] = json!({ "nodes": [
        { "author": { "login": "alex" }, "url": "https://r/8", "comments": { "totalCount": 1 } },
        { "author": { "login": "me" }, "url": "https://r/9", "comments": { "totalCount": 2 } }
    ]});
    node["reviews"]["nodes"]
        .as_array_mut()
        .unwrap()
        .push(json!({ "author": { "login": "me" }, "state": "APPROVED", "body": "", "submittedAt": "2026-11-30T09:00:00Z", "url": "https://r/3", "commit": { "oid": "bbb" } }));
    let mut whole = page.clone();
    whole["data"]["repository"]["pullRequest"] = node.clone();
    let whole = pull_request::page(&Played::new(&whole.to_string()), &acme(), 7).unwrap();

    let host =
        Played::new(&json!({ "data": { "viewer": { "login": "me" }, "node": node } }).to_string());
    let afresh = pull_request::read_again(&host, "github.com", "PR_7").unwrap();

    assert_eq!(
        (afresh.head_id.as_str(), afresh.base_id.as_str()),
        ("bbb", "aaa")
    );
    assert_eq!(afresh.github.threads, whole.threads);
    assert_eq!(afresh.github.threads.len(), 3);
    assert_eq!(afresh.github.pending, whole.pending);
    assert_eq!(
        afresh
            .github
            .pending
            .as_ref()
            .map(|pending| pending.url.as_str()),
        Some("https://r/9")
    );
    assert_eq!(afresh.github.reviewed, whole.reviewed);
    assert_eq!(
        afresh.github.reviewed,
        Some((
            String::from("bbb"),
            pull_request::seconds("2026-11-30T09:00:00Z")
        ))
    );
    let asked = host.asked.borrow();
    assert_eq!(asked[0].0, "github.com");
    assert_eq!(asked[0].2, json!({ "id": "PR_7" }));
    assert!(asked[0].1.contains("node(id:$id)"), "{}", asked[0].1);
    for not_asked in ["repository", "labels", "statusCheckRollup", "comments(last"] {
        assert!(
            !asked[0].1.contains(not_asked),
            "{not_asked}: {}",
            asked[0].1
        );
    }

    // Gone, or not a pull request: said.
    let host = Played::new(r#"{"data":{"viewer":{"login":"me"},"node":null}}"#);
    let error = pull_request::read_again(&host, "github.com", "PR_7").unwrap_err();
    assert!(
        error
            .to_string()
            .contains("no longer has this pull request"),
        "{error}"
    );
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

/// GitHub's words for a pull request's state, its decision, its
/// reviews and its checks are each read as what they say.
#[test]
fn github_s_states_are_read_as_what_they_say() {
    let checks = |rollup: &str, contexts: Value| {
        json!({ "totalCount": 1, "nodes": [{ "commit": { "statusCheckRollup": {
            "state": rollup, "contexts": { "nodes": contexts } } } }] })
    };
    let answer = small_page(json!({
        "state": "MERGED",
        "reviewDecision": "APPROVED",
        "commits": checks("PENDING", json!([
            { "__typename": "StatusContext", "context": "ci", "state": "EXPECTED", "targetUrl": null },
        ])),
        "latestOpinionatedReviews": { "nodes": [{ "author": { "login": "bob" }, "state": "APPROVED" }] },
        "reviews": { "nodes": [
            review("R1", "bob", "APPROVED", "", "2026-11-29T12:00:00Z", "aaa"),
            review("R2", "carol", "DISMISSED", "Not this.", "2026-11-29T13:00:00Z", "aaa"),
        ] },
        "reviewThreads": { "nodes": [
            { "id": "T1", "path": "a.txt", "line": 1, "diffSide": "RIGHT", "comments": { "nodes": [] } },
        ] },
    }));
    let page = pull_request::page(&Played::new(&answer), &acme(), 7).unwrap();
    assert_eq!(page.state, State::Merged);
    assert_eq!(page.listed.decision, Decision::Approved);
    assert_eq!(page.listed.checks, CheckState::Pending);
    assert_eq!(page.checks[0].state, CheckState::Pending);
    let reviewers: Vec<(&str, Verdict)> = page
        .reviewers
        .iter()
        .map(|reviewer| (reviewer.name.as_str(), reviewer.verdict))
        .collect();
    assert_eq!(reviewers, [("bob", Verdict::Approved)]);
    let verdicts: Vec<Option<Verdict>> = page.remarks.iter().map(|remark| remark.verdict).collect();
    assert_eq!(
        verdicts,
        [Some(Verdict::Approved), Some(Verdict::Dismissed)]
    );
    // A thread with no comment left is not shown.
    assert!(page.threads.is_empty());

    let answer = small_page(json!({ "state": "CLOSED", "reviewDecision": "REVIEW_REQUIRED" }));
    let page = pull_request::page(&Played::new(&answer), &acme(), 7).unwrap();
    assert_eq!(page.state, State::Closed);
    assert_eq!(page.listed.decision, Decision::Required);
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
fn a_reply_and_a_resolution_name_their_thread_and_give_what_github_took() {
    let host = Played::new(
        r#"{"data":{
          "addPullRequestReviewThreadReply":{"comment":{"author":{"login":"me"},"body":"Done.","createdAt":"2026-12-04T10:00:00Z","url":"https://t/9","viewerDidAuthor":true,"pullRequestReview":{"id":"R1","state":"COMMENTED"}}},
          "resolveReviewThread":{"thread":{"id":"T1","isResolved":true,"viewerCanResolve":false,"viewerCanUnresolve":false}},
          "unresolveReviewThread":{"thread":{"id":"T1","isResolved":false,"viewerCanResolve":true,"viewerCanUnresolve":false}}}}"#,
    );
    let reply = pull_request::reply(&host, "github.com", "T1", "Done.\n").unwrap();
    assert_eq!(
        reply,
        pull_request::ThreadComment {
            author: String::from("me"),
            text: String::from("Done."),
            time: pull_request::seconds("2026-12-04T10:00:00Z"),
            url: String::from("https://t/9"),
            mine: true,
            pending: false,
        }
    );
    // As GitHub answers: resolved, and not to be opened again by this
    // user; then open, and to be resolved again.
    assert_eq!(
        pull_request::resolve(&host, "github.com", "T1", true).unwrap(),
        pull_request::Resolution {
            resolved: true,
            can_resolve: false
        }
    );
    assert_eq!(
        pull_request::resolve(&host, "github.com", "T1", false).unwrap(),
        pull_request::Resolution {
            resolved: false,
            can_resolve: true
        }
    );

    let asked = host.asked.borrow();
    assert!(asked[0].1.contains("addPullRequestReviewThreadReply"));
    assert_eq!(
        asked[0].2,
        json!({ "input": { "pullRequestReviewThreadId": "T1", "body": "Done." }})
    );
    assert!(asked[1].1.contains("{resolveReviewThread"));
    assert!(asked[2].1.contains("{unresolveReviewThread"));
    assert_eq!(asked[2].2, json!({ "input": { "threadId": "T1" }}));

    // Taken, with an answer that says nothing more: as asked.
    let host = Played::new(r#"{"data":{"resolveReviewThread":{"thread":null}}}"#);
    assert_eq!(
        pull_request::resolve(&host, "github.com", "T1", true).unwrap(),
        pull_request::Resolution {
            resolved: true,
            can_resolve: true
        }
    );
    // A reply taken whose answer cannot be read: said, not posted again.
    let host = Played::new(r#"{"data":{"addPullRequestReviewThreadReply":{"comment":null}}}"#);
    let error = pull_request::reply(&host, "github.com", "T1", "x").unwrap_err();
    assert!(
        error.to_string().contains("GitHub took the reply"),
        "{error}"
    );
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
        pull_request::hunks(&git, &review.merge_base, &fetched.head, None, "greet.txt").unwrap(),
        [Hunk {
            old: (1, 2),
            new: (1, 3)
        }]
    );
    assert!(
        pull_request::hunks(&git, &review.merge_base, &fetched.head, None, "other.txt")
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
        pull_request::remote(&git, &Played::new("")),
        Err(HostError::NoRemote)
    ));

    repos.git("mine", &["remote", "add", "backup", "/srv/git/app.git"]);
    repos.git(
        "mine",
        &["remote", "add", "fork", "git@github.com:me/app.git"],
    );
    assert_eq!(
        pull_request::remote(&git, &Played::new("")).unwrap().owner,
        "me"
    );

    repos.git(
        "mine",
        &["remote", "add", "origin", "https://github.com/acme/app.git"],
    );
    let remote = pull_request::remote(&git, &Played::new("")).unwrap();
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
    assert_eq!(
        pull_request::remote(&git, &Played::new("")).unwrap().owner,
        "parent"
    );

    // What `gh repo set-default` marked wins.
    repos.git("mine", &["config", "remote.fork.gh-resolved", "base"]);
    assert_eq!(
        pull_request::remote(&git, &Played::new("")).unwrap().name,
        "fork"
    );

    // A URL rewritten to something that names no repository is read as
    // written.
    repos.git(
        "mine",
        &["config", "url./srv/mirror/.insteadOf", "git@github.com:me/"],
    );
    assert_eq!(
        pull_request::remote(&git, &Played::new("")).unwrap().owner,
        "me"
    );
}

/// What `gh auth status --json hosts` says becomes the accounts, the
/// host github.com and each host's active account first; anything else
/// is no list at all.
#[test]
fn gh_s_accounts_are_read_from_its_status() {
    use scry_core::pull_request::{accounts, version};

    let said = r#"{"hosts":{"ghe.acme.test":[{"state":"error","active":true,"host":"ghe.acme.test","login":"ann","scopes":""}],"github.com":[{"state":"success","active":false,"host":"github.com","login":"abe","scopes":"repo"},{"state":"success","active":true,"host":"github.com","login":"ann","tokenSource":"keyring","scopes":"gist, read:org, repo","gitProtocol":"ssh"}]}}"#;
    // The active account first, whatever its name.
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
            ("github.com", "abe", false, true),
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
#[cfg(unix)]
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

/// A pull request's answer with only what a test is about.
fn small_page(pull: Value) -> String {
    let mut whole = json!({ "id": "PR_7", "number": 7, "state": "OPEN" });
    for (key, value) in pull.as_object().unwrap() {
        whole[key] = value.clone();
    }
    json!({ "data": { "viewer": { "login": "me" }, "repository": { "pullRequest": whole } } })
        .to_string()
}

fn review(id: &str, author: &str, state: &str, body: &str, at: &str, commit: &str) -> Value {
    json!({
        "id": id, "author": { "login": author }, "state": state, "body": body,
        "submittedAt": at, "url": format!("https://r/{id}"), "commit": { "oid": commit },
    })
}

/// A thread whose first comment came in the review `opened`, with one
/// reply that came in the review `replied`.
fn thread_in(opened: &str, replied: &str) -> Value {
    let comment = |review: &str| {
        json!({
            "author": { "login": "x" }, "body": "…", "createdAt": "2026-11-29T12:00:00Z",
            "url": "", "diffHunk": "@@ -0,0 +1 @@\n+x",
            "pullRequestReview": { "id": review, "state": "COMMENTED" },
        })
    };
    json!({
        "id": format!("T-{opened}"), "path": "greet.txt", "line": 1, "originalLine": 1,
        "diffSide": "RIGHT", "comments": { "nodes": [comment(opened), comment(replied)] },
    })
}

fn reviewed(reviews: Value, threads: Value) -> Option<(String, i64)> {
    let answer = small_page(json!({
        "reviews": { "nodes": reviews }, "reviewThreads": { "nodes": threads },
    }));
    pull_request::page(&Played::new(&answer), &acme(), 7)
        .unwrap()
        .reviewed
}

/// The user's last review is a verdict, a text or a thread they
/// opened; a reply in someone's thread is none, though GitHub makes a
/// review of it.
#[test]
fn a_reply_is_not_the_user_s_last_review() {
    let noon = "2026-11-29T12:00:00Z";
    let later = "2026-11-30T12:00:00Z";
    let last = "2026-12-01T12:00:00Z";
    let at = pull_request::seconds;

    // A reply after an approval: the approval stays the last review.
    assert_eq!(
        reviewed(
            json!([
                review("R1", "me", "APPROVED", "", noon, "aaa"),
                review("R2", "me", "COMMENTED", " \n", later, "bbb"),
            ]),
            json!([thread_in("R0", "R2")]),
        ),
        Some((String::from("aaa"), at(noon)))
    );
    // A comment with a text, a comment that opens a thread, a request
    // for changes and a dismissed verdict are each one.
    for (state, body, threads) in [
        ("COMMENTED", "Read it all.", json!([])),
        ("COMMENTED", "", json!([thread_in("R2", "R9")])),
        ("CHANGES_REQUESTED", "", json!([])),
        ("DISMISSED", "", json!([])),
    ] {
        assert_eq!(
            reviewed(
                json!([
                    review("R1", "me", "APPROVED", "", noon, "aaa"),
                    review("R2", "me", state, body, later, "bbb"),
                ]),
                threads,
            ),
            Some((String::from("bbb"), at(later))),
            "{state} {body}"
        );
    }
    // The latest counts, wherever GitHub lists it; nobody else's does,
    // nor one not submitted.
    assert_eq!(
        reviewed(
            json!([
                review("R3", "me", "APPROVED", "", last, "ccc"),
                review("R1", "me", "APPROVED", "", noon, "aaa"),
                review("R4", "alex", "APPROVED", "", last, "ddd"),
                { "id": "R5", "author": { "login": "me" }, "state": "PENDING", "body": "soon", "submittedAt": null, "commit": { "oid": "eee" } },
            ]),
            json!([]),
        ),
        Some((String::from("ccc"), at(last)))
    );
    assert_eq!(
        reviewed(
            json!([review("R2", "me", "COMMENTED", "", later, "bbb")]),
            json!([thread_in("R0", "R2")]),
        ),
        None
    );
    // A review GitHub gives no id for opens nothing.
    assert_eq!(
        reviewed(
            json!([review("", "me", "COMMENTED", "", later, "bbb")]),
            json!([thread_in("", "R9")]),
        ),
        None
    );
}

/// A review the user started on GitHub and did not submit is told
/// apart: it is no remark, and Scry says it waits.
#[test]
fn a_review_not_submitted_is_read_as_waiting() {
    let answer = small_page(json!({
        "waiting": { "nodes": [
            { "author": { "login": "alex" }, "url": "https://r/other", "comments": { "totalCount": 9 } },
            { "author": { "login": "me" }, "url": "https://r/mine", "comments": { "totalCount": 2 } },
        ]},
        "reviews": { "nodes": [
            { "id": "R5", "author": { "login": "me" }, "state": "PENDING", "body": "Not yet.", "submittedAt": null, "url": "https://r/mine" },
            review("R1", "alex", "COMMENTED", "Fine.", "2026-11-29T12:00:00Z", "aaa"),
        ]},
    }));
    let host = Played::new(&answer);
    let page = pull_request::page(&host, &acme(), 7).unwrap();

    assert_eq!(
        page.pending,
        Some(pull_request::Pending {
            url: String::from("https://r/mine"),
            comments: 2
        })
    );
    let said: Vec<&str> = page
        .remarks
        .iter()
        .map(|remark| remark.text.as_str())
        .collect();
    assert_eq!(said, ["Fine."]);
    let query = &host.asked.borrow()[0].1;
    assert!(query.contains("waiting:reviews(states:PENDING,"), "{query}");
    assert!(query.contains("pullRequestReview{id state}"), "{query}");

    // Nobody's but the user's, and none: nothing waits.
    let answer = small_page(json!({
        "waiting": { "nodes": [{ "author": { "login": "alex" }, "url": "https://r/other" }] },
    }));
    let page = pull_request::page(&Played::new(&answer), &acme(), 7).unwrap();
    assert_eq!(page.pending, None);
}

/// Fails every query the same way.
struct Failing(fn() -> HostError);

impl Host for Failing {
    fn graphql(&self, _: &str, _: &str, _: &Value) -> Result<String, HostError> {
        Err((self.0)())
    }
}

#[test]
fn a_post_that_may_have_been_taken_says_so() {
    let silent = Failing(|| HostError::NoAnswer(String::from("github.com")));
    let review = pull_request::submit(
        &silent,
        "github.com",
        "PR_7",
        "aaa",
        Event::Approve,
        "",
        &[],
    )
    .unwrap_err()
    .to_string();
    assert_eq!(
        review,
        "github.com did not answer in time. It may have taken the review all the same: look at the pull request on GitHub before you post again."
    );
    let reply = pull_request::reply(&silent, "github.com", "T1", "x")
        .unwrap_err()
        .to_string();
    assert!(
        reply.contains("may have taken the reply all the same"),
        "{reply}"
    );
    let resolution = pull_request::resolve(&silent, "github.com", "T1", true)
        .unwrap_err()
        .to_string();
    assert!(
        resolution.contains("did not answer in time"),
        "{resolution}"
    );
    // A read only says it was not answered.
    assert_eq!(
        pull_request::queue(&silent, &acme())
            .unwrap_err()
            .to_string(),
        "github.com did not answer in time."
    );

    // What gh says when it fails is a refusal like GitHub's own; not
    // signed in is said as for a read.
    let refusing =
        Failing(|| HostError::Failed(String::from("HTTP 422: Line could not be resolved\n")));
    assert_eq!(
        pull_request::submit(
            &refusing,
            "github.com",
            "PR_7",
            "aaa",
            Event::Approve,
            "",
            &[]
        )
        .unwrap_err()
        .to_string(),
        "GitHub did not take the review: HTTP 422: Line could not be resolved"
    );
    let signed_out = Failing(|| HostError::SignedOut(String::from("github.com")));
    assert_eq!(
        pull_request::reply(&signed_out, "github.com", "T1", "x")
            .unwrap_err()
            .to_string(),
        "gh is not signed in to GitHub. Run gh auth login in a terminal, then try again."
    );
    let missing = Failing(|| HostError::Missing);
    assert!(matches!(
        pull_request::reply(&missing, "github.com", "T1", "x"),
        Err(HostError::Missing)
    ));
}

#[test]
fn a_review_waiting_on_github_stops_a_post() {
    // GitHub refuses a second review while one waits.
    let host = Played::new(
        r#"{"data":{"addPullRequestReview":null},"errors":[{"message":"User can only have one pending review per pull request"}]}"#,
    );
    let error = pull_request::submit(&host, "github.com", "PR_7", "aaa", Event::Comment, "x", &[])
        .unwrap_err();
    assert_eq!(error.to_string(), pull_request::PENDING_REVIEW);
    assert!(matches!(error, HostError::Unsent(_)));

    // A reply GitHub put into the waiting review is not seen: said.
    let host = Played::new(
        r#"{"data":{"addPullRequestReviewThreadReply":{"comment":{"url":"https://t/9","pullRequestReview":{"state":"PENDING"}}}}}"#,
    );
    let error = pull_request::reply(&host, "github.com", "T1", "Done.").unwrap_err();
    assert!(
        error.to_string().contains("nobody sees it yet")
            && error.to_string().contains("do not post the reply again"),
        "{error}"
    );
    assert!(
        host.asked.borrow()[0]
            .1
            .contains("pullRequestReview{id state}"),
        "{}",
        host.asked.borrow()[0].1
    );
    // Posted for all to see.
    let host = Played::new(
        r#"{"data":{"addPullRequestReviewThreadReply":{"comment":{"url":"https://t/9","pullRequestReview":{"state":"COMMENTED"}}}}}"#,
    );
    let reply = pull_request::reply(&host, "github.com", "T1", "Done.").unwrap();
    assert!(!reply.pending);

    // Known when the pull request was read: nothing is asked.
    let pull = scry_core::branch_review::Pull {
        number: 7,
        title: String::new(),
        head: String::new(),
        base: String::new(),
        url: String::new(),
        id: String::new(),
        host: String::new(),
        head_id: String::new(),
        viewer: String::new(),
        mine: false,
        author: String::new(),
        base_id: String::new(),
        github: Default::default(),
    };
    assert!(pull.takes_posts().is_ok());
    // Read again: every copy of the review sees it.
    pull.github.change(|github| {
        github.pending = Some(pull_request::Pending {
            url: String::new(),
            comments: 0,
        })
    });
    assert_eq!(
        pull.takes_posts().unwrap_err().to_string(),
        pull_request::PENDING_REVIEW
    );
}

/// The lines a comment can be posted on are those GitHub shows, whatever
/// the user set for their own diffs, and a path is read as written.
#[test]
fn hunks_are_github_s_not_the_user_s() {
    let repos = Repos::new();
    let numbered = |changed: &[usize]| -> String {
        (1..=40)
            .map(|line| {
                if changed.contains(&line) {
                    format!("line {line} changed\n")
                } else {
                    format!("line {line}\n")
                }
            })
            .collect()
    };
    fs::create_dir(repos.path("mine").join("pages")).unwrap();
    repos.commit("mine", "pages/[id].tsx", &numbered(&[]), "start");
    repos.commit("mine", "pages/i.tsx", &numbered(&[]), "another");
    let base = repos.git("mine", &["rev-parse", "HEAD"]);
    // Two changes fifteen lines apart in one file, one in the other.
    repos.commit("mine", "pages/[id].tsx", &numbered(&[5, 20]), "two changes");
    repos.commit("mine", "pages/i.tsx", &numbered(&[30]), "elsewhere");
    fs::write(
        repos.root.path().join("gitconfig"),
        "[diff]\n\tinterHunkContext = 20\n\tcontext = 9\n\talgorithm = patience\n\trenames = false\n",
    )
    .unwrap();
    let git = repos.cli("mine");

    assert_eq!(
        pull_request::hunks(&git, &base, "HEAD", None, "pages/[id].tsx").unwrap(),
        [
            Hunk {
                old: (2, 7),
                new: (2, 7)
            },
            Hunk {
                old: (17, 7),
                new: (17, 7)
            },
        ]
    );
    assert_eq!(
        pull_request::hunks(&git, &base, "HEAD", None, "pages/i.tsx").unwrap(),
        [Hunk {
            old: (27, 7),
            new: (27, 7)
        }]
    );
}

fn draft(
    id: &str,
    path: &str,
    side: scry_core::comments::Side,
    line: usize,
    on: &str,
) -> scry_core::comments::Comment {
    scry_core::comments::Comment {
        id: id.to_string(),
        path: path.to_string(),
        side,
        first: line,
        last: line,
        on: vec![on.to_string()],
        text: format!("About {on}."),
        created: 0,
        edited: None,
        done: false,
        from: None,
    }
}

/// A private comment lands on its lines when the change GitHub shows
/// holds them; a renamed file is read as renamed, so a line far from
/// what changed in it goes into the review's text.
#[test]
fn a_draft_lands_where_github_shows_the_change() {
    use scry_core::comments::Side as On;
    use scry_core::diff::{self, Comparison, FileDiff, Marks};

    let repos = Repos::new();
    let numbered = |changed: Option<usize>| -> String {
        (1..=200)
            .map(|line| match changed {
                Some(at) if at == line => format!("line {line} changed\n"),
                _ => format!("line {line}\n"),
            })
            .collect()
    };
    repos.commit("mine", "a.txt", &numbered(None), "start");
    repos.commit("mine", "kept.txt", "one\ntwo\n", "kept");
    let base = repos.git("mine", &["rev-parse", "HEAD"]);
    repos.git("mine", &["mv", "a.txt", "b.txt"]);
    repos.commit("mine", "b.txt", &numbered(Some(2)), "rename and edit");
    repos.commit("mine", "kept.txt", "one\ntwo changed\n", "edit");
    let head = repos.git("mine", &["rev-parse", "HEAD"]);
    let git = repos.cli("mine");
    let comparison = Comparison::Commits {
        old: base.clone(),
        new: head.clone(),
    };
    let root = repos.path("mine");
    let files = diff::changed_files(&git, &root, &comparison, &[]).unwrap();
    assert_eq!(files[0].old_path.as_deref(), Some("a.txt"));
    let read = |file: &diff::ChangedFile| match diff::file_diff(
        &git,
        &root,
        &comparison,
        file,
        Marks::Auto,
    ) {
        Ok(FileDiff::Text(text)) => Some(text),
        _ => None,
    };

    let mut done = draft("done", "b.txt", On::New, 2, "line 2 changed");
    done.done = true;
    let drafts = [
        draft("near", "b.txt", On::New, 5, "line 5"),
        draft("edge", "b.txt", On::New, 6, "line 6"),
        draft("far", "b.txt", On::New, 150, "line 150"),
        draft("old", "a.txt", On::Old, 2, "line 2"),
        draft("gone", "b.txt", On::New, 3, "not there"),
        draft("nowhere", "missing.txt", On::New, 1, "x"),
        draft("removed", "kept.txt", On::Old, 2, "two"),
        done,
    ];
    let landings = pull_request::landings(&git, &base, &head, &files, &drafts, &read);
    let where_: Vec<(&str, Option<(usize, usize)>)> = landings
        .iter()
        .map(|landing| (landing.comment.id.as_str(), landing.lines))
        .collect();
    assert_eq!(
        where_,
        [
            // Three lines of context after the change on line 2.
            ("near", Some((5, 5))),
            ("edge", None),
            ("far", None),
            // The old side of a renamed file: in the text.
            ("old", None),
            ("gone", None),
            ("nowhere", None),
            // The old side of a file that kept its name.
            ("removed", Some((2, 2))),
        ]
    );
    // A file with no text to read holds no line.
    let unread = pull_request::landings(&git, &base, &head, &files, &drafts[..1], &|_| None);
    assert_eq!(unread[0].lines, None);

    // The review carries those asked for, and names only them.
    let ids: Vec<String> = ["near", "far", "removed", "done", "unknown"]
        .map(String::from)
        .to_vec();
    let review = pull_request::compose(" Two things. ", &landings, &ids, false);
    assert_eq!(review.carried, ["near", "far", "removed"]);
    assert_eq!(
        review.on_lines,
        [
            Posted {
                path: String::from("b.txt"),
                side: Side::New,
                first: 5,
                last: 5,
                text: String::from("About line 5.")
            },
            Posted {
                path: String::from("kept.txt"),
                side: Side::Old,
                first: 2,
                last: 2,
                text: String::from("About two.")
            },
        ]
    );
    assert_eq!(
        review.text,
        "Two things.\n\n**`b.txt`, line 150**\n\nAbout line 150."
    );
    assert!(!review.is_empty());

    // All in the text, when GitHub refused their lines.
    let mut ranged = landings.clone();
    ranged[6].comment.first = 1;
    let review = pull_request::compose("", &ranged, &ids, true);
    assert!(review.on_lines.is_empty());
    assert_eq!(review.carried, ["near", "far", "removed"]);
    assert_eq!(
        review.text,
        "**`b.txt`, line 5**\n\nAbout line 5.\n\n**`b.txt`, line 150**\n\nAbout line 150.\n\n**`kept.txt`, lines 1–2, before the change**\n\nAbout two."
    );

    // Nothing asked for, nothing said.
    let nothing = pull_request::compose("  ", &landings, &[], false);
    assert!(nothing.is_empty() && nothing.carried.is_empty());
    let lines_only = pull_request::compose("", &landings, &ids[..1], false);
    assert!(lines_only.text.is_empty() && !lines_only.is_empty());
}

/// `gh` is given the request on its standard input and the host as an
/// argument; when it fails, what it said is the error.
#[cfg(unix)]
#[test]
fn gh_is_asked_on_its_standard_input() {
    use scry_core::pull_request::GhCli;
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let script = |name: &str, body: &str| {
        let path = folder.path().join(name);
        fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        GhCli::with_program(path)
    };
    let seen = folder.path().join("seen");
    let taking = script(
        "gh",
        &format!(
            "echo \"$@\" > '{0}.args'\necho \"$GH_PROMPT_DISABLED\" >> '{0}.args'\ncat > '{0}'\nprintf '{{\"data\":{{\"x\":1}}}}'",
            seen.display()
        ),
    );
    let answer = taking
        .graphql("ghe.acme.test", "query($n:Int!){x}", &json!({ "n": 7 }))
        .unwrap();
    assert_eq!(answer, r#"{"data":{"x":1}}"#);
    assert_eq!(
        fs::read_to_string(folder.path().join("seen.args")).unwrap(),
        "api graphql --hostname ghe.acme.test --input -\n1\n"
    );
    assert_eq!(
        serde_json::from_str::<Value>(&fs::read_to_string(&seen).unwrap()).unwrap(),
        json!({ "query": "query($n:Int!){x}", "variables": { "n": 7 } })
    );

    // What it says on its standard error; or, for a GraphQL error, on
    // its standard output.
    let failing = script(
        "gh-fails",
        "cat > /dev/null\necho 'HTTP 502' >&2\necho ignored\nexit 1",
    );
    match failing.graphql("github.com", "query{x}", &json!({})) {
        Err(HostError::Failed(said)) => assert_eq!(said, "HTTP 502\n"),
        other => panic!("{other:?}"),
    }
    let refusing = script(
        "gh-refuses",
        "cat > /dev/null\necho '{\"errors\":[{\"message\":\"No\"}]}'\nexit 1",
    );
    match refusing.graphql("github.com", "query{x}", &json!({})) {
        Err(HostError::Failed(said)) => assert!(said.contains("\"message\":\"No\""), "{said}"),
        other => panic!("{other:?}"),
    }
    // Not where it was said to be.
    let gone = GhCli::with_program(folder.path().join("nothing"));
    assert!(matches!(
        gone.graphql("github.com", "query{x}", &json!({})),
        Err(HostError::Missing)
    ));
}

/// curl giving up after its time is not a refusal: GitHub may have done
/// what was asked.
#[cfg(unix)]
#[test]
fn a_token_s_request_that_times_out_is_told_apart() {
    use scry_core::pull_request::TokenHost;
    use std::os::unix::fs::PermissionsExt;

    let folder = tempfile::tempdir().unwrap();
    let curl = |name: &str, code: u8| {
        let path = folder.path().join(name);
        fs::write(
            &path,
            format!("#!/bin/sh\ncat > /dev/null\necho 'curl: (x) said' >&2\nexit {code}\n"),
        )
        .unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
        TokenHost::new([(String::from("github.com"), String::from("ghp_x"))]).with_curl(path)
    };
    match curl("slow", 28).graphql("GitHub.com", "query{x}", &json!({})) {
        Err(HostError::NoAnswer(host)) => assert_eq!(host, "github.com"),
        other => panic!("{other:?}"),
    }
    match curl("down", 6).graphql("github.com", "query{x}", &json!({})) {
        Err(HostError::Failed(said)) => {
            assert_eq!(said, "github.com could not be reached: (x) said")
        }
        other => panic!("{other:?}"),
    }
}

/// A remote on a host nothing reaches is not GitHub's; an SSH alias is
/// read as the host it stands for.
#[test]
fn only_a_remote_on_a_host_scry_reaches_is_read() {
    let repos = Repos::new();
    let git = repos.cli("mine");
    let none = |_: &str| None;
    repos.git(
        "mine",
        &["remote", "add", "origin", "https://gitlab.com/acme/app.git"],
    );
    assert!(matches!(
        pull_request::remote_with(&git, &[], &none),
        Err(HostError::NoRemote)
    ));

    // A GitHub fork beside it is read, though `origin` ranks first.
    repos.git(
        "mine",
        &["remote", "add", "fork", "git@github-work:me/app.git"],
    );
    let work = |alias: &str| (alias == "github-work").then(|| String::from("github.com"));
    let remote = pull_request::remote_with(&git, &[], &work).unwrap();
    assert_eq!(
        (
            remote.name.as_str(),
            remote.host.as_str(),
            remote.owner.as_str()
        ),
        ("fork", "github.com", "me")
    );
    // Not without the alias.
    assert!(pull_request::remote_with(&git, &[], &none).is_err());

    // A host `gh` or a token reaches is GitHub's; an HTTPS URL is never
    // an alias.
    let anything = |_: &str| Some(String::from("github.com"));
    assert_eq!(
        pull_request::remote_with(&git, &[String::from("gitlab.com")], &none)
            .unwrap()
            .name,
        "origin"
    );
    repos.git("mine", &["remote", "remove", "fork"]);
    assert!(pull_request::remote_with(&git, &[], &anything).is_err());
}

#[test]
fn gh_s_hosts_are_the_keys_of_its_hosts_file() {
    use scry_core::pull_request::gh_hosts;
    let file = "github.com:\n    user: me\n    users:\n        me:\n    git_protocol: ssh\n# kept\n\"GHE.acme.test\":\n    user: ann\n";
    assert_eq!(gh_hosts(file), ["github.com", "ghe.acme.test"]);
    assert!(gh_hosts("").is_empty());
    assert_eq!(
        pull_request::api_url("acme.ghe.com"),
        "https://api.acme.ghe.com/graphql"
    );
}

/// GitHub may answer with part of what was asked and an error for the
/// rest: what came is read, and what did not is said.
#[test]
fn a_partial_answer_is_read_and_its_gaps_said() {
    let mut answer: Value = serde_json::from_str(&small_page(json!({
        "body": "Still here.",
        "comments": { "totalCount": 240, "nodes": [] },
        "reviews": { "totalCount": 101, "nodes": [] },
        "reviewThreads": { "totalCount": 130, "nodes": [
            { "id": "T1", "path": "a.txt", "line": 1, "originalLine": 1, "diffSide": "RIGHT",
              "comments": { "totalCount": 51, "nodes": [{ "author": { "login": "x" }, "body": "…", "createdAt": "", "url": "", "diffHunk": "@@ -0,0 +1 @@\n+x" }] } },
        ]},
    })))
    .unwrap();
    answer["errors"] = json!([{ "message": "Resource not accessible by personal access token" }, { "message": " " }]);
    let page = pull_request::page(&Played::new(&answer.to_string()), &acme(), 7).unwrap();
    assert_eq!(page.body, "Still here.");
    assert_eq!(
        page.notices,
        [
            "GitHub left part of it out: Resource not accessible by personal access token",
            "Only the latest 100 of 240 comments are shown.",
            "Only the latest 100 of 101 reviews are shown.",
            "Only the latest 100 of 130 threads are shown.",
            "A thread shows only its first 50 comments: the rest are on GitHub.",
        ]
    );
    let query = &Played::new(&answer.to_string());
    pull_request::page(query, &acme(), 7).unwrap();
    let asked = &query.asked.borrow()[0].1;
    assert!(asked.contains("comments(last:100){totalCount "), "{asked}");
    assert!(
        asked.contains("reviewThreads(last:100){totalCount "),
        "{asked}"
    );
    assert!(asked.contains("comments(first:50){totalCount "), "{asked}");

    // Exactly at the limit, nothing is cut; two long threads are said
    // together.
    let long = |id: &str| {
        json!({ "id": id, "path": "a.txt", "line": 1, "diffSide": "RIGHT",
        "comments": { "totalCount": 51, "nodes": [{ "author": null, "body": "", "diffHunk": "" }] } })
    };
    let page = pull_request::page(
        &Played::new(&small_page(json!({
            "comments": { "totalCount": 100, "nodes": [] },
            "reviews": { "totalCount": 100, "nodes": [] },
            "reviewThreads": { "totalCount": 100, "nodes": [long("A"), long("B"),
                { "id": "C", "path": "a.txt", "line": 1, "comments": { "totalCount": 50, "nodes": [] } }] },
        }))),
        &acme(),
        7,
    )
    .unwrap();
    assert_eq!(
        page.notices,
        ["2 threads show only their first 50 comments: the rest are on GitHub."]
    );

    // The queue too.
    let mut queue: Value = serde_json::from_str(QUEUE).unwrap();
    queue["errors"] = json!([{ "message": "Checks are hidden" }]);
    let read = pull_request::queue(&Played::new(&queue.to_string()), &acme()).unwrap();
    assert_eq!(
        read.notices,
        ["GitHub left part of it out: Checks are hidden"]
    );
    assert!(
        pull_request::queue(&Played::new(QUEUE), &acme())
            .unwrap()
            .notices
            .is_empty()
    );
}

/// A program of the test's own standing for `gh`.
#[cfg(unix)]
fn fake_gh(folder: &std::path::Path, name: &str, body: &str) -> scry_core::pull_request::GhCli {
    use std::os::unix::fs::PermissionsExt;
    let path = folder.join(name);
    fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    scry_core::pull_request::GhCli::with_program(path)
}

#[cfg(unix)]
#[test]
fn gh_s_answers_are_told_apart() {
    let folder = tempfile::tempdir().unwrap();
    // Data and errors: gh fails, and the data is read all the same.
    let partial = fake_gh(
        folder.path(),
        "partial",
        "cat > /dev/null\necho '{\"data\":{\"x\":1},\"errors\":[{\"message\":\"No\"}]}'\necho 'gh: No' >&2\nexit 1",
    );
    assert_eq!(
        partial
            .graphql("github.com", "query{x}", &json!({}))
            .unwrap(),
        "{\"data\":{\"x\":1},\"errors\":[{\"message\":\"No\"}]}\n"
    );
    // Data null: a refusal.
    let refused = fake_gh(
        folder.path(),
        "refused",
        "cat > /dev/null\necho '{\"data\":null,\"errors\":[{\"message\":\"No\"}]}'\nexit 1",
    );
    assert!(matches!(
        refused.graphql("github.com", "query{x}", &json!({})),
        Err(HostError::Failed(_))
    ));
    // Not signed in, said for its host.
    let signed_out = fake_gh(
        folder.path(),
        "signed-out",
        "cat > /dev/null\necho 'To get started with GitHub CLI, please run:  gh auth login' >&2\nexit 4",
    );
    let error = signed_out
        .graphql("GHE.acme.test", "query{x}", &json!({}))
        .unwrap_err();
    assert!(matches!(&error, HostError::SignedOut(host) if host == "ghe.acme.test"));
    assert_eq!(
        error.to_string(),
        "gh is not signed in to ghe.acme.test. Run gh auth login --hostname ghe.acme.test in a terminal, then try again."
    );
    assert_eq!(
        HostError::SignedOut(String::from("github.com")).to_string(),
        "gh is not signed in to GitHub. Run gh auth login in a terminal, then try again."
    );
    // Past its time, it is stopped and said as no answer.
    let slow = fake_gh(folder.path(), "slow", "sleep 30").with_limit(Duration::from_millis(300));
    let started = std::time::Instant::now();
    assert!(matches!(
        slow.graphql("github.com", "query{x}", &json!({})),
        Err(HostError::NoAnswer(host)) if host == "github.com"
    ));
    assert!(started.elapsed() < Duration::from_secs(10));
    let connection = slow.connection();
    assert_eq!(
        connection.problem.as_deref(),
        Some("gh did not answer in time when asked for its accounts.")
    );
}

/// A gh too old to list its accounts is told to be updated; any other
/// complaint of gh is said as it is.
#[cfg(unix)]
#[test]
fn a_gh_too_old_to_list_its_accounts_is_said() {
    let folder = tempfile::tempdir().unwrap();
    let old = fake_gh(
        folder.path(),
        "old",
        "case \"$1\" in --version) echo 'gh version 1.9.0';; *) echo 'unknown flag: --json' >&2; exit 1;; esac",
    );
    let connection = old.connection();
    assert_eq!(connection.version, "1.9.0");
    assert_eq!(
        connection.problem.as_deref(),
        Some("This gh is too old to list its accounts: update it (brew upgrade gh).")
    );
    let broken = fake_gh(
        folder.path(),
        "broken",
        "echo 'could not read the configuration' >&2\nexit 1",
    );
    assert_eq!(
        broken.connection().problem.as_deref(),
        Some("could not read the configuration")
    );
}

/// curl is told first to leave the user's `~/.curlrc` alone.
#[cfg(unix)]
#[test]
fn curl_reads_no_configuration_of_the_user_s() {
    use scry_core::pull_request::TokenHost;
    use std::os::unix::fs::PermissionsExt;
    let folder = tempfile::tempdir().unwrap();
    let curl = folder.path().join("curl");
    let seen = folder.path().join("seen");
    fs::write(
        &curl,
        format!(
            "#!/bin/sh\necho \"$@\" > '{}'\ncat > /dev/null\nprintf '{{}}\\n401'\n",
            seen.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&curl, fs::Permissions::from_mode(0o755)).unwrap();
    let host = TokenHost::new([(String::from("github.com"), String::from("t"))]).with_curl(curl);
    assert!(matches!(
        host.graphql("github.com", "query{x}", &json!({})),
        Err(HostError::TokenRefused(name)) if name == "github.com"
    ));
    assert!(fs::read_to_string(&seen).unwrap().starts_with("-q "));
    assert_eq!(host.hosts(), ["github.com"]);
}

/// A merged pull request's commits are its own, though its base holds
/// them now; the base branch may even be gone.
#[test]
fn a_merged_pull_request_is_fetched_at_the_base_github_names() {
    let repos = Repos::new();
    repos.commit("github", "greet.txt", "hello\nworld\n", "start");
    let base = repos.git("github", &["rev-parse", "HEAD"]);
    repos.git("github", &["switch", "--quiet", "-c", "feature/greet"]);
    repos.commit("github", "greet.txt", "hello\ndear\nworld\n", "dear");
    let head = repos.git("github", &["rev-parse", "HEAD"]);
    repos.git("github", &["update-ref", "refs/pull/7/head", &head]);
    repos.git("github", &["switch", "--quiet", "main"]);
    repos.git(
        "github",
        &[
            "merge",
            "--quiet",
            "--no-ff",
            "-m",
            "Merge #7",
            "feature/greet",
        ],
    );
    repos.git("github", &["branch", "--quiet", "-D", "feature/greet"]);
    // The base branch renamed away.
    repos.git("github", &["branch", "--quiet", "-m", "main", "trunk"]);
    let github = repos.path("github").display().to_string();
    repos.git("mine", &["remote", "add", "origin", &github]);

    let git = repos.cli("mine");
    let page = pull_request::page(&Played::new(&page_answer(&head, &base)), &acme(), 7).unwrap();
    assert_eq!(page.listed.base, "main");
    let fetched = pull_request::fetch(&git, &acme(), &page).unwrap();
    assert_eq!(repos.git("mine", &["rev-parse", &fetched.base]), base);
    let review = Review::open(&git, &fetched.head, &fetched.base).unwrap();
    assert_eq!(review.commits.len(), 1);
}

/// A git that never ends a fetch.
struct Hanging(GitCli);

impl scry_core::git::Git for Hanging {
    fn output(&self, args: &[&str]) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
        self.0.output(args)
    }
    fn output_with_input(
        &self,
        args: &[&str],
        input: &[u8],
    ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
        self.0.output_with_input(args, input)
    }
    fn output_with_env(
        &self,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
        self.0.output_with_env(args, env)
    }
    fn output_within(
        &self,
        args: &[&str],
        _: &[(&str, &str)],
        limit: Duration,
    ) -> Result<Option<scry_core::git::GitOutput>, scry_core::git::GitError> {
        assert_eq!((args[0], limit), ("fetch", pull_request::FETCH_LIMIT));
        Ok(None)
    }
}

#[test]
fn a_fetch_that_hangs_is_stopped_and_said() {
    let repos = Repos::new();
    repos.git(
        "mine",
        &["remote", "add", "origin", "https://github.com/acme/app.git"],
    );
    let page = pull_request::page(&Played::new(&page_answer("aaa", "bbb")), &acme(), 7).unwrap();
    let error = pull_request::fetch(&Hanging(repos.cli("mine")), &acme(), &page).unwrap_err();
    assert_eq!(
        error.to_string(),
        "GitHub could not be read: git took more than 2 minutes to fetch pull request #7 from origin and was stopped. Try again, or run git fetch in a terminal to see why."
    );

    use scry_core::git::Git;
    // GitCli stops a git that takes too long (a shell script stands for
    // it, so on Unix only).
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let folder = tempfile::tempdir().unwrap();
        let slow = folder.path().join("git");
        fs::write(&slow, "#!/bin/sh\nsleep 30\n").unwrap();
        fs::set_permissions(&slow, fs::Permissions::from_mode(0o755)).unwrap();
        let git = GitCli::with_program(slow, folder.path().to_path_buf());
        assert!(
            git.output_within(&["fetch"], &[], Duration::from_millis(300))
                .unwrap()
                .is_none()
        );
    }
    let quick = repos.cli("mine");
    let ended = quick
        .output_within(
            &["remote"],
            &[("GIT_TERMINAL_PROMPT", "0")],
            Duration::from_secs(30),
        )
        .unwrap()
        .unwrap();
    assert_eq!(
        (ended.status, ended.stdout),
        (Some(0), b"origin\n".to_vec())
    );
}

/// `gh`'s hosts are read from its own configuration, and a remote on
/// none of them, nor on github.com, is no GitHub remote.
#[test]
fn the_hosts_gh_reaches_are_read_from_its_configuration() {
    let folder = tempfile::tempdir().unwrap();
    fs::write(
        folder.path().join("hosts.yml"),
        "ghe.acme.test:\n    user: ann\n",
    )
    .unwrap();
    let gh = scry_core::pull_request::GhCli::with_program(folder.path().join("gh"))
        .with_config(folder.path().to_path_buf());
    assert_eq!(gh.hosts(), ["ghe.acme.test"]);
    assert_eq!(Host::hosts(&gh), ["ghe.acme.test"]);
    let empty = tempfile::tempdir().unwrap();
    let none = scry_core::pull_request::GhCli::with_program(folder.path().join("gh"))
        .with_config(empty.path().to_path_buf());
    assert!(none.hosts().is_empty());

    let repos = Repos::new();
    repos.git(
        "mine",
        &[
            "remote",
            "add",
            "origin",
            "https://ghe.acme.test/acme/app.git",
        ],
    );
    let git = repos.cli("mine");
    assert_eq!(
        pull_request::remote(&git, &gh).unwrap().host,
        "ghe.acme.test"
    );
    // A played host reaches github.com alone.
    assert!(matches!(
        pull_request::remote(&git, &Played::new("")),
        Err(HostError::NoRemote)
    ));
    assert!(Played::new("").hosts().is_empty());
}

/// A git with no time limit of its own runs the command all the same.
#[test]
fn a_git_without_limits_runs_within_any() {
    struct Plain(GitCli);
    impl scry_core::git::Git for Plain {
        fn output(
            &self,
            args: &[&str],
        ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
            self.0.output(args)
        }
        fn output_with_input(
            &self,
            args: &[&str],
            input: &[u8],
        ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
            self.0.output_with_input(args, input)
        }
        fn output_with_env(
            &self,
            args: &[&str],
            env: &[(&str, &str)],
        ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
            self.0.output_with_env(args, env)
        }
    }
    let repos = Repos::new();
    repos.git(
        "mine",
        &["remote", "add", "origin", "https://github.com/acme/app.git"],
    );
    use scry_core::git::Git;
    let ended = Plain(repos.cli("mine"))
        .output_within(&["remote"], &[], Duration::from_millis(1))
        .unwrap()
        .unwrap();
    assert_eq!(ended.stdout, b"origin\n");
}

/// An SSH alias is read as SSH reads it; a name that would be an option
/// of `ssh` is none.
#[test]
fn an_ssh_alias_is_read_through_ssh() {
    assert_eq!(
        pull_request::ssh_hostname("Scry-Test-Alias.invalid").as_deref(),
        Some("scry-test-alias.invalid")
    );
    assert_eq!(pull_request::ssh_hostname("-oProxyCommand=true"), None);
}
