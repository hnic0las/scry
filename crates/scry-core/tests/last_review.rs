//! What is new since the last review of a branch, on real repositories:
//! a branch that grew, one rebased with a commit changed and a commit
//! added, and one whose earlier commits are gone.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

use scry_core::branch_review::Review;
use scry_core::git::GitCli;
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
