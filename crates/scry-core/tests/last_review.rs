//! What is new since the last review of a branch, on real repositories:
//! a branch that grew, one rebased with a commit changed and a commit
//! added, and one whose earlier commits are gone.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use scry_core::branch_review::{Live, OnGithub, Review};
use scry_core::git::{Git, GitCli, GitError, GitOutput};
use scry_core::last_review::{self, Read, Since, Store};
use tempfile::TempDir;

struct Repo {
    root: TempDir,
}

impl Repo {
    fn new() -> Repo {
        let root = tempfile::tempdir().unwrap();
        fs::write(root.path().join("gitconfig"), "").unwrap();
        fs::create_dir(root.path().join("repo")).unwrap();
        let repo = Repo { root };
        repo.git(&["init", "--quiet", "--initial-branch=main"]);
        repo
    }

    fn path(&self) -> PathBuf {
        self.root.path().join("repo")
    }

    fn git(&self, args: &[&str]) {
        let done = Command::new("git")
            .arg("-C")
            .arg(self.path())
            .args(args)
            .env("GIT_CONFIG_GLOBAL", self.root.path().join("gitconfig"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "Scry Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Scry Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env("GIT_EDITOR", "true")
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}");
    }

    fn commit(&self, path: &str, content: &str, message: &str) {
        let file = self.path().join(path);
        fs::write(file, content).unwrap();
        self.git(&["add", "--", path]);
        self.git(&["commit", "--quiet", "-m", message]);
    }

    fn cli(&self) -> GitCli {
        GitCli::new(self.path())
            .with_env(
                "GIT_CONFIG_GLOBAL",
                &self.root.path().join("gitconfig").display().to_string(),
            )
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
    }

    /// `main` with one file, and `topic` with three commits, each on a
    /// file of its own.
    fn branch() -> Repo {
        let repo = Repo::new();
        repo.commit("base.txt", "base\n", "base");
        repo.git(&["switch", "--quiet", "-c", "topic"]);
        repo.commit("a.txt", "a\n", "add a");
        repo.commit("b.txt", "b\n", "add b");
        repo.commit("c.txt", "c\n", "add c");
        repo
    }
}

#[test]
fn a_branch_that_grew_is_new_after_the_commit_reviewed() {
    let repo = Repo::branch();
    let git = repo.cli();
    let review = Review::open(&git, "topic", "main").unwrap();
    let record = last_review::record(&git, &review, 5);
    assert_eq!(record.tip, review.commits[2].id);
    assert_eq!(record.commits.len(), 3);
    assert!(record.commits.iter().all(|read| read.patch.len() == 40));

    // Nothing since.
    let standing = last_review::since(&git, &review, &record.tip, &record.commits);
    assert_eq!(standing.since, Since::Nothing { rebased: false });
    assert_eq!(standing.read, [true, true, true]);

    // Two more commits.
    repo.commit("d.txt", "d\n", "add d");
    repo.commit("e.txt", "e\n", "add e");
    let review = Review::open(&git, "topic", "main").unwrap();
    let standing = last_review::since(&git, &review, &record.tip, &record.commits);
    assert_eq!(
        standing.since,
        Since::From {
            first: 3,
            rebased: false
        }
    );
    assert_eq!(standing.read, [true, true, true, false, false]);

    // Reviewed before it had any commit: all of it is new.
    let standing = last_review::since(&git, &review, &review.merge_base, &[]);
    assert_eq!(
        standing.since,
        Since::From {
            first: 0,
            rebased: false
        }
    );
}

#[test]
fn a_rebased_branch_is_matched_by_what_its_commits_change() {
    let repo = Repo::branch();
    let git = repo.cli();
    let review = Review::open(&git, "topic", "main").unwrap();
    let record = last_review::record(&git, &review, 5);
    let earlier_tip = record.tip.clone();

    // main moves, and topic is rebased on it: same changes, new ids.
    repo.git(&["switch", "--quiet", "main"]);
    repo.commit("base.txt", "base\nmore\n", "more base");
    repo.git(&["switch", "--quiet", "topic"]);
    repo.git(&["rebase", "--quiet", "main"]);
    let rebased = Review::open(&git, "topic", "main").unwrap();
    assert!(
        rebased
            .commits
            .iter()
            .all(|commit| commit.id != earlier_tip)
    );
    let standing = last_review::since(&git, &rebased, &record.tip, &record.commits);
    assert_eq!(standing.since, Since::Nothing { rebased: true });

    // Without the commits kept, the repository still has the earlier
    // branch: the same answer, as for a review made on GitHub.
    let standing = last_review::since(&git, &rebased, &earlier_tip, &[]);
    assert_eq!(standing.since, Since::Nothing { rebased: true });
    assert_eq!(standing.read, [true, true, true]);

    // The last commit is changed and one is added: new from the third.
    fs::write(repo.path().join("c.txt"), "c, changed\n").unwrap();
    repo.git(&["commit", "--quiet", "--amend", "-am", "add c"]);
    repo.commit("d.txt", "d\n", "add d");
    let rewritten = Review::open(&git, "topic", "main").unwrap();
    let standing = last_review::since(&git, &rewritten, &record.tip, &record.commits);
    assert_eq!(
        standing.since,
        Since::From {
            first: 2,
            rebased: true
        }
    );
    assert_eq!(standing.read, [true, true, false, false]);
}

#[test]
fn a_review_whose_commits_are_gone_tells_nothing() {
    let repo = Repo::branch();
    let git = repo.cli();
    let review = Review::open(&git, "topic", "main").unwrap();
    let gone = "0123456789012345678901234567890123456789";
    let standing = last_review::since(&git, &review, gone, &[]);
    assert_eq!(standing.since, Since::Unknown);
    assert_eq!(standing.read, [false, false, false]);

    // Kept by id alone (no patch ids), a commit still there is read.
    let kept = [Read {
        id: review.commits[0].id.clone(),
        patch: String::new(),
    }];
    let standing = last_review::since(&git, &review, gone, &kept);
    assert_eq!(
        standing.since,
        Since::From {
            first: 1,
            rebased: true
        }
    );
}

#[test]
fn the_last_review_is_kept_per_review() {
    let repo = Repo::branch();
    let git = repo.cli();
    let review = Review::open(&git, "topic", "main").unwrap();
    let store = Store::new(&repo.path().join(".git"));
    assert_eq!(store.get("main...topic"), None);
    let record = last_review::record(&git, &review, 5);
    store.set("main...topic", record.clone()).unwrap();
    store.set("main...other", record.clone()).unwrap();
    assert_eq!(store.get("main...topic"), Some(record));
    store.forget("main...topic").unwrap();
    assert_eq!(store.get("main...topic"), None);
    assert!(store.get("main...other").is_some());
    store.forget("main...topic").unwrap();
}

/// A git whose `patch-id`, or whose `log` of patches, fails.
struct NoPatchIds {
    git: GitCli,
    log_fails: bool,
}

impl Git for NoPatchIds {
    fn output(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        if self.log_fails && args.contains(&"--patch") {
            return Ok(GitOutput {
                status: Some(128),
                stdout: Vec::new(),
                stderr: String::from("fatal: bad object"),
            });
        }
        self.git.output(args)
    }

    fn output_with_input(&self, args: &[&str], input: &[u8]) -> Result<GitOutput, GitError> {
        if args.first() == Some(&"patch-id") {
            return Ok(GitOutput {
                status: Some(128),
                stdout: Vec::new(),
                stderr: String::from("fatal: patch-id failed"),
            });
        }
        self.git.output_with_input(args, input)
    }

    fn output_with_env(&self, args: &[&str], env: &[(&str, &str)]) -> Result<GitOutput, GitError> {
        self.git.output_with_env(args, env)
    }
}

/// When git cannot tell what the commits change, a rewritten branch is
/// not "nothing new": nothing is known.
#[test]
fn a_rebased_branch_whose_patches_cannot_be_read_tells_nothing() {
    let repo = Repo::branch();
    let git = repo.cli();
    let review = Review::open(&git, "topic", "main").unwrap();
    let record = last_review::record(&git, &review, 5);
    repo.git(&["switch", "--quiet", "main"]);
    repo.commit("base.txt", "base\nmore\n", "more base");
    repo.git(&["switch", "--quiet", "topic"]);
    repo.git(&["rebase", "--quiet", "main"]);
    let rebased = Review::open(&git, "topic", "main").unwrap();

    for log_fails in [false, true] {
        let failing = NoPatchIds {
            git: repo.cli(),
            log_fails,
        };
        assert_eq!(last_review::patch_ids(&failing, "main..topic"), None);
        let standing = last_review::since(&failing, &rebased, &record.tip, &record.commits);
        assert_eq!(standing.since, Since::Unknown, "log fails: {log_fails}");
        assert_eq!(standing.read, [false, false, false]);
        // Recorded without them, the commits are kept by id alone.
        let kept = last_review::record(&failing, &rebased, 6);
        assert_eq!(kept.commits.len(), 3);
        assert!(kept.commits.iter().all(|read| read.patch.is_empty()));
        assert_eq!(kept.tip, rebased.tip());
    }
    // A range with no commit has no patch, which is known.
    assert_eq!(
        last_review::patch_ids(&git, "topic..topic"),
        Some(Default::default())
    );
    assert_eq!(
        last_review::patch_ids(&git, "main..topic").unwrap().len(),
        3
    );
}

/// The last review is the later of the one marked in Scry and the one
/// given on GitHub; at the same second, Scry's, which knows the commits
/// read then. Neither: there was none.
#[test]
fn the_last_review_is_the_later_of_scry_s_and_github_s() {
    use scry_core::branch_review::{Pull, Range};
    use std::sync::Arc;

    let repo = Repo::branch();
    let git = repo.cli();
    let git_dir = repo.path().join(".git");
    let mut review = Review::open(&git, "topic", "main").unwrap();
    let first = review.commits[0].id.clone();
    let pull = |reviewed: Option<(String, i64)>| Pull {
        number: 7,
        title: String::from("Topic"),
        head: String::from("topic"),
        base: String::from("main"),
        url: String::new(),
        id: String::new(),
        host: String::from("github.com"),
        head_id: String::new(),
        viewer: String::from("me"),
        mine: false,
        author: String::from("them"),
        base_id: String::new(),
        github: Live::new(OnGithub {
            reviewed,
            pending: None,
            threads: Vec::new(),
        }),
    };

    assert_eq!(last_review::last(&git, Some(&git_dir), &review), None);

    // Marked in Scry at 1000 s, on the whole branch.
    let mut marked = last_review::record(&git, &review, 1_000_000);
    Store::new(&git_dir)
        .set(&review.key(Range::All), marked.clone())
        .unwrap();
    let scry = last_review::last(&git, Some(&git_dir), &review).unwrap();
    assert_eq!((scry.at, scry.on_github), (1000, false));
    assert_eq!(scry.standing.since, Since::Nothing { rebased: false });
    // Without its git folder, Scry's is not known.
    assert_eq!(last_review::last(&git, None, &review), None);

    // Given on GitHub later, on the first commit: GitHub's counts.
    review.pull = Some(Arc::new(pull(Some((first.clone(), 1001)))));
    let github = last_review::last(&git, Some(&git_dir), &review).unwrap();
    assert_eq!((github.at, github.on_github), (1001, true));
    assert_eq!(
        github.standing.since,
        Since::From {
            first: 1,
            rebased: false
        }
    );
    assert_eq!(
        last_review::last(&git, None, &review).unwrap().at,
        1001,
        "GitHub's alone"
    );

    // At the same second, or later, Scry's counts.
    for at in [1_001_000, 1_001_999, 2_000_000] {
        marked.at = at;
        Store::new(&git_dir)
            .set(&review.key(Range::All), marked.clone())
            .unwrap();
        let both = last_review::last(&git, Some(&git_dir), &review).unwrap();
        assert_eq!((both.at, both.on_github), ((at / 1000) as i64, false));
    }
}
