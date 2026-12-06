//! Where Scry keeps what belongs to a review, on a real repository with
//! a linked worktree: every worktree sees the same comments, rules,
//! last reviews and asks to the agent, and removing a worktree loses
//! none of them. Two writers at once lose nothing.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use scry_core::advice::AdviceStore;
use scry_core::agent_review::ReviewStore;
use scry_core::asks;
use scry_core::comments::{Comments, Side};
use scry_core::git::GitCli;
use scry_core::last_review::{self, Record};
use scry_core::line_asks::LineStore;
use scry_core::noise::Rules;
use tempfile::TempDir;

fn git(root: &Path, dir: &Path, args: &[&str]) {
    let done = Command::new("git")
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_CONFIG_GLOBAL", root.join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Scry Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Scry Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(
        done.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&done.stderr)
    );
}

/// A repository with a commit, and a linked worktree of the branch
/// `topic` beside it. Gives the two git folders, as Scry finds them.
fn repository_and_worktree() -> (TempDir, PathBuf, PathBuf) {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("gitconfig"), "").unwrap();
    let main = root.path().join("repo");
    fs::create_dir(&main).unwrap();
    git(
        root.path(),
        &main,
        &["init", "--quiet", "--initial-branch=main"],
    );
    fs::write(main.join("a.txt"), "one\n").unwrap();
    git(root.path(), &main, &["add", "a.txt"]);
    git(root.path(), &main, &["commit", "--quiet", "-m", "start"]);
    let worktree = root.path().join("wt");
    git(
        root.path(),
        &main,
        &[
            "worktree",
            "add",
            "--quiet",
            "-b",
            "topic",
            worktree.to_str().unwrap(),
        ],
    );
    let dir = |path: &Path| {
        asks::git_dir(
            &GitCli::new(path.to_path_buf())
                .with_env(
                    "GIT_CONFIG_GLOBAL",
                    &root.path().join("gitconfig").display().to_string(),
                )
                .with_env("GIT_CONFIG_NOSYSTEM", "1"),
        )
        .unwrap()
    };
    let (main_dir, worktree_dir) = (dir(&main), dir(&worktree));
    assert_ne!(main_dir, worktree_dir);
    (root, main_dir, worktree_dir)
}

/// Where the folder `scry/<name>` of a git folder is, whatever way the
/// path to that git folder is written: Windows writes the same folder
/// as `C:/…` from git and `\\?\C:\…` once resolved.
fn place(folder: &Path) -> PathBuf {
    let git_dir = folder.parent().unwrap().parent().unwrap();
    fs::canonicalize(git_dir)
        .unwrap()
        .join(folder.strip_prefix(git_dir).unwrap())
}

#[test]
fn a_review_s_records_are_the_same_from_every_worktree() {
    let (root, main, worktree) = repository_and_worktree();
    let review = "main...topic";

    // Written from the worktree.
    let mut comments = Comments::load(&worktree, review);
    let id = comments
        .add("a.txt", Side::New, 1, vec![String::from("one")], "Why?", 1)
        .unwrap();
    Rules::load(&worktree).add("*.lock").unwrap();
    last_review::Store::new(&worktree)
        .set(
            review,
            Record {
                tip: String::from("abc"),
                at: 5,
                commits: Vec::new(),
            },
        )
        .unwrap();
    ReviewStore::new(&worktree)
        .dismiss(review, &[String::from("F1")])
        .unwrap();
    assert_eq!(
        place(ReviewStore::new(&worktree).folder()),
        place(ReviewStore::new(&main).folder())
    );
    assert_eq!(
        place(AdviceStore::new(&worktree).folder()),
        place(AdviceStore::new(&main).folder())
    );

    // Read from the main folder.
    assert_eq!(Comments::load(&main, review).all()[0].id, id);
    assert_eq!(Rules::load(&main).patterns(), ["*.lock"]);
    assert_eq!(
        last_review::Store::new(&main).get(review).unwrap().tip,
        "abc"
    );
    assert!(
        ReviewStore::new(&main)
            .asked(review)
            .dismissed
            .contains("F1")
    );
    assert!(main.join("scry/comments.json").is_file());

    // What belongs to the working copy stays the worktree's own.
    assert_ne!(
        LineStore::new(&worktree).folder(),
        LineStore::new(&main).folder()
    );

    // The worktree removed, nothing is lost.
    git(
        root.path(),
        main.parent().unwrap(),
        &[
            "worktree",
            "remove",
            "--force",
            root.path().join("wt").to_str().unwrap(),
        ],
    );
    assert_eq!(Comments::load(&main, review).all().len(), 1);
}

/// Two windows, each with the comments it read, write at once: every
/// comment is kept.
#[test]
fn two_writers_at_once_keep_every_comment() {
    let folder = tempfile::tempdir().unwrap();
    let writers: Vec<_> = (0..2)
        .map(|writer| {
            let dir = folder.path().to_path_buf();
            std::thread::spawn(move || {
                let mut comments = Comments::load(&dir, "main...topic");
                for item in 0..200u64 {
                    comments
                        .add(
                            "a.txt",
                            Side::New,
                            1,
                            vec![String::from("one")],
                            "x",
                            writer * 1_000 + item,
                        )
                        .unwrap();
                }
            })
        })
        .collect();
    for writer in writers {
        writer.join().unwrap();
    }
    assert_eq!(
        Comments::load(folder.path(), "main...topic").all().len(),
        400
    );
}

/// A write that fails changes nothing in memory either.
#[test]
fn a_write_that_fails_changes_nothing() {
    let folder = tempfile::tempdir().unwrap();
    let mut comments = Comments::load(folder.path(), "main...topic");
    comments
        .add("a.txt", Side::New, 1, vec![String::from("one")], "x", 1)
        .unwrap();
    fs::write(folder.path().join("scry/comments.json"), "{ cut").unwrap();
    assert!(
        comments
            .add("a.txt", Side::New, 1, vec![String::from("one")], "y", 2)
            .is_err()
    );
    assert_eq!(comments.all().len(), 1);
    assert_eq!(
        fs::read_to_string(folder.path().join("scry/comments.json")).unwrap(),
        "{ cut"
    );
}
