//! The review of a local branch, on real repositories in temporary
//! directories: the branches, the suggested base, the branch's commits,
//! what each range compares, what was read, and the lines a later commit
//! changes again.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use scry_core::branch_review::{
    self, CommitFiles, Later, Live, Range, Review, Ring, changed_later, later_on_changed_lines,
};
use scry_core::diff::{self, Comparison, FileDiff, Marks};
use scry_core::git::{Git, GitCli, GitError, GitOutput};
use scry_core::viewed::Viewed;
use tempfile::TempDir;

/// A throwaway repository whose git commands ignore the user's own
/// configuration (signing, hooks, default branch).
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

    /// Writes the file, stages it and commits.
    fn commit(&self, path: &str, content: &str, message: &str) {
        let file = self.path().join(path);
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(file, content).unwrap();
        self.git(&["add", "--", path]);
        self.git(&["commit", "--quiet", "-m", message]);
    }

    fn scry_git(&self) -> GitCli {
        GitCli::new(self.path())
            .with_env(
                "GIT_CONFIG_GLOBAL",
                &self.root.path().join("gitconfig").display().to_string(),
            )
            .with_env("GIT_CONFIG_NOSYSTEM", "1")
    }

    /// main with one commit, then `feature` with three commits on
    /// `cart.txt` and one on `notes.txt`, and one more commit on main.
    fn with_feature() -> Repo {
        let repo = Repo::new();
        repo.commit("cart.txt", "one\ntwo\nthree\n", "start");
        repo.git(&["checkout", "--quiet", "-b", "feature"]);
        repo.commit(
            "cart.txt",
            "one\ntwo\nthree\nfour\nfive\n",
            "add four and five",
        );
        repo.commit("notes.txt", "a note\n", "notes");
        repo.commit("cart.txt", "one\ntwo\nthree\nFOUR\nfive\n", "shout four");
        repo.git(&["checkout", "--quiet", "main"]);
        repo.commit("other.txt", "elsewhere\n", "main moves on");
        repo.git(&["checkout", "--quiet", "feature"]);
        repo
    }

    fn review(&self) -> Review {
        Review::open(&self.scry_git(), "feature", "main").unwrap()
    }
}

#[test]
fn branches_come_with_the_current_one_first() {
    let repo = Repo::with_feature();
    repo.git(&["branch", "another"]);
    let branches = branch_review::branches(&repo.scry_git()).unwrap();
    let names: Vec<(&str, bool)> = branches
        .iter()
        .map(|branch| (branch.name.as_str(), branch.current))
        .collect();
    assert_eq!(
        names,
        [("feature", true), ("another", false), ("main", false)]
    );
    assert!(branches.iter().all(|branch| !branch.remote));
}

#[test]
fn the_default_branch_is_the_suggested_base() {
    let repo = Repo::with_feature();
    let git = repo.scry_git();
    assert_eq!(
        branch_review::suggested_base(&git, "feature").as_deref(),
        Some("main")
    );
    // main itself tracks nothing here: git knows no base for it.
    assert_eq!(branch_review::suggested_base(&git, "main"), None);
}

#[test]
fn the_branch_checked_out_waits_with_its_own_commits() {
    let repo = Repo::with_feature();
    let git = repo.scry_git();
    let waiting = branch_review::waiting(&git).unwrap();
    assert_eq!(
        (
            waiting.branch.as_str(),
            waiting.base.as_str(),
            waiting.commits
        ),
        ("feature", "main", 3)
    );
    // main has no base here, and a detached HEAD is no branch.
    repo.git(&["checkout", "--quiet", "main"]);
    assert_eq!(branch_review::waiting(&git), None);
    repo.git(&["checkout", "--quiet", "--detach", "feature"]);
    assert_eq!(branch_review::waiting(&git), None);
    // A branch with nothing of its own has nothing to read.
    repo.git(&["checkout", "--quiet", "-b", "empty", "main"]);
    assert_eq!(branch_review::waiting(&git), None);
}

#[test]
fn the_default_branch_is_reviewed_against_what_it_tracks() {
    let repo = Repo::with_feature();
    repo.git(&["update-ref", "refs/remotes/origin/main", "main~1"]);
    repo.git(&["config", "branch.main.remote", "origin"]);
    repo.git(&["config", "branch.main.merge", "refs/heads/main"]);
    repo.git(&["config", "remote.origin.url", "nowhere"]);
    repo.git(&[
        "config",
        "remote.origin.fetch",
        "+refs/heads/*:refs/remotes/origin/*",
    ]);
    let git = repo.scry_git();
    assert_eq!(
        branch_review::suggested_base(&git, "main").as_deref(),
        Some("origin/main")
    );
    // A remote-tracking branch is listed, after the local ones.
    let branches = branch_review::branches(&git).unwrap();
    assert_eq!(
        branches
            .last()
            .map(|branch| (branch.name.as_str(), branch.remote)),
        Some(("origin/main", true))
    );
}

/// A default branch that tracks another remote's (a fork's `upstream`)
/// is reviewed against it; one that tracks itself has no base.
#[test]
fn the_default_branch_is_reviewed_against_another_remote_it_tracks() {
    let repo = Repo::with_feature();
    repo.git(&["update-ref", "refs/remotes/upstream/main", "main~1"]);
    repo.git(&["config", "remote.upstream.url", "nowhere"]);
    repo.git(&[
        "config",
        "remote.upstream.fetch",
        "+refs/heads/*:refs/remotes/upstream/*",
    ]);
    repo.git(&["config", "branch.main.remote", "upstream"]);
    repo.git(&["config", "branch.main.merge", "refs/heads/main"]);
    let git = repo.scry_git();
    assert_eq!(
        branch_review::suggested_base(&git, "main").as_deref(),
        Some("upstream/main")
    );

    repo.git(&["config", "branch.main.remote", "."]);
    assert_eq!(branch_review::suggested_base(&git, "main"), None);
}

#[test]
fn a_review_lists_the_branch_s_own_commits_oldest_first() {
    let repo = Repo::with_feature();
    let review = repo.review();
    let subjects: Vec<&str> = review.commits.iter().map(|c| c.subject.as_str()).collect();
    assert_eq!(subjects, ["add four and five", "notes", "shout four"]);
    assert!(review.commits.iter().all(|c| c.files == 1 && !c.merge));
    assert_eq!(review.commits[0].parent, review.merge_base);
    assert_eq!(review.commits[1].parent, review.commits[0].id);
    assert_eq!(review.commits[0].author, "Scry Test");

    let summary = review.summary(&repo.scry_git(), &repo.path()).unwrap();
    assert_eq!(summary.commits, 3);
    assert_eq!(summary.base_ahead, 1);
    assert_eq!(summary.authors, ["Scry Test"]);
    assert_eq!((summary.files, summary.added, summary.removed), (2, 3, 0));
}

#[test]
fn a_branch_with_no_commit_of_its_own_has_an_empty_review() {
    let repo = Repo::with_feature();
    let review = Review::open(&repo.scry_git(), "main", "main").unwrap();
    assert!(review.commits.is_empty());
    assert_eq!(
        review.scope(Range::Commit(3)).new_note,
        "all changes · 0 commits"
    );
}

#[test]
fn each_range_compares_two_commits_and_says_which() {
    let repo = Repo::with_feature();
    let review = repo.review();
    let (first, second, third) = (&review.commits[0], &review.commits[1], &review.commits[2]);

    let all = review.scope(Range::All);
    assert_eq!(
        all.comparison,
        Comparison::Commits {
            old: review.merge_base.clone(),
            new: third.id.clone()
        }
    );
    assert_eq!(all.key, "main...feature");
    assert_eq!(all.title, "Review · feature");
    assert_eq!(all.detail, "Against main · 3 commits");
    assert_eq!(
        (all.old_label.as_str(), all.new_label.as_str()),
        ("main", "feature")
    );
    assert_eq!(
        all.old_note,
        format!("merge base {}", review.merge_base_short)
    );
    assert_eq!(all.new_note, "all changes · 3 commits");

    let one = review.scope(Range::Commit(1));
    assert_eq!(
        one.comparison,
        Comparison::Commits {
            old: first.id.clone(),
            new: second.id.clone()
        }
    );
    assert_eq!(one.key, format!("{}..{}", first.id, second.id));
    assert_eq!(one.old_note, "parent");
    assert_eq!(one.new_label, second.short_id);
    assert_eq!(one.new_note, "notes · commit 2 of 3");

    // The ends in any order.
    let range = review.scope(Range::Commits(2, 1));
    assert_eq!(
        range.comparison,
        Comparison::Commits {
            old: first.id.clone(),
            new: third.id.clone()
        }
    );
    assert_eq!(range.old_note, "before commit 2");
    assert_eq!(range.new_note, "commits 2 to 3 of 3");
    assert_eq!(Range::Commits(2, 2).within(3), Range::Commit(2));
    assert_eq!(Range::Commits(2, 0).within(3), Range::Commits(0, 2));
    assert_eq!(Range::Commit(2).within(3), Range::Commit(2));
    // A commit that is not there is not another one: all changes.
    assert_eq!(Range::Commit(3).within(3), Range::All);
    assert_eq!(Range::Commits(1, 3).within(3), Range::All);
    assert_eq!(Range::Commits(3, 1).within(3), Range::All);
    assert_eq!(Range::Commits(3, 3).within(3), Range::All);
    assert_eq!(Range::Commit(0).within(0), Range::All);
    assert_eq!(Range::All.within(3), Range::All);
    assert_eq!(
        review.comparison(Range::Commit(9)),
        review.comparison(Range::All)
    );
    assert_eq!(review.key(Range::Commits(9, 1)), "main...feature");
    assert_eq!(Range::Commits(0, 1).end(), Some(1));
    assert_eq!(Range::All.end(), None);
}

#[test]
fn stepping_goes_from_commit_to_commit_and_skips_merges() {
    let repo = Repo::with_feature();
    repo.git(&["merge", "--quiet", "--no-edit", "main"]);
    repo.commit("notes.txt", "a note\nand more\n", "more notes");
    let review = repo.review();
    let merges: Vec<bool> = review.commits.iter().map(|c| c.merge).collect();
    // The commits made before the merge stay the branch's own; the merge
    // is listed with no file and is never stepped onto.
    assert_eq!(merges, [false, false, false, true, false]);
    assert_eq!(review.commits[3].files, 0);
    assert_eq!(review.step(Range::Commit(2), true), Some(4));
    assert_eq!(review.step(Range::Commit(4), false), Some(2));
    assert_eq!(review.step(Range::All, false), Some(4));

    let plain = Repo::with_feature().review();
    assert_eq!(plain.step(Range::All, true), Some(0));
    assert_eq!(plain.step(Range::All, false), Some(2));
    assert_eq!(plain.step(Range::Commit(0), true), Some(1));
    assert_eq!(plain.step(Range::Commits(0, 1), true), Some(2));
    assert_eq!(plain.step(Range::Commits(1, 2), false), Some(0));
    assert_eq!(plain.step(Range::Commit(2), true), None);
}

/// Marks every file of `range` viewed, as the window does.
fn view(repo: &Repo, review: &Review, range: Range) {
    let git = repo.scry_git();
    let comparison = review.comparison(range);
    let git_dir = repo.path().join(".git");
    let mut marks = Viewed::load(&git_dir, &review.key(range));
    for file in diff::changed_files(&git, &repo.path(), &comparison, &[]).unwrap() {
        let id = diff::content_id(&git, &repo.path(), &comparison, &file);
        marks.set(&file.path, Some(&id), None).unwrap();
    }
}

#[test]
fn a_commit_is_read_when_its_files_are_viewed() {
    let repo = Repo::with_feature();
    let review = repo.review();
    let git = repo.scry_git();
    let git_dir = repo.path().join(".git");
    let mut cache = CommitFiles::default();
    let read = |cache: &mut CommitFiles| branch_review::progress(&git, &git_dir, &review, cache);

    let nothing = read(&mut cache);
    assert_eq!(nothing.commits, [Ring::Empty, Ring::Empty, Ring::Empty]);
    assert!(nothing.viewed_by_commits.is_empty());

    // notes.txt is touched by the second commit only: viewed there, it
    // is viewed in all changes. cart.txt still has two commits to read.
    view(&repo, &review, Range::Commit(1));
    let one = read(&mut cache);
    assert_eq!(one.commits, [Ring::Empty, Ring::Full, Ring::Empty]);
    assert_eq!(one.viewed_by_commits, ["notes.txt"]);

    view(&repo, &review, Range::Commit(0));
    assert_eq!(read(&mut cache).viewed_by_commits, ["notes.txt"]);
    view(&repo, &review, Range::Commit(2));
    let all = read(&mut cache);
    assert_eq!(all.commits, [Ring::Full, Ring::Full, Ring::Full]);
    assert_eq!(all.viewed_by_commits, ["cart.txt", "notes.txt"]);
}

/// A git that counts the runs that list a commit's files, and fails
/// them when told to.
struct Listing {
    git: GitCli,
    runs: Cell<usize>,
    fails: Cell<bool>,
}

impl Listing {
    fn lists(args: &[&str]) -> bool {
        matches!(args.first(), Some(&"diff") | Some(&"diff-tree")) && !args.contains(&"-c")
    }

    fn answer(&self, args: &[&str]) -> Option<GitOutput> {
        if !Listing::lists(args) {
            return None;
        }
        self.runs.set(self.runs.get() + 1);
        self.fails.get().then(|| GitOutput {
            status: Some(128),
            stdout: Vec::new(),
            stderr: String::from("fatal: out of memory"),
        })
    }
}

impl Git for Listing {
    fn output(&self, args: &[&str]) -> Result<GitOutput, GitError> {
        match self.answer(args) {
            Some(failed) => Ok(failed),
            None => self.git.output(args),
        }
    }

    fn output_with_input(&self, args: &[&str], input: &[u8]) -> Result<GitOutput, GitError> {
        match self.answer(args) {
            Some(failed) => Ok(failed),
            None => self.git.output_with_input(args, input),
        }
    }

    fn output_with_env(&self, args: &[&str], env: &[(&str, &str)]) -> Result<GitOutput, GitError> {
        self.git.output_with_env(args, env)
    }
}

/// The files of every commit are listed by one run of git, once; a
/// listing that failed is asked again, not kept as "no files".
#[test]
fn the_commits_files_are_listed_at_once_and_a_failure_is_not_kept() {
    let repo = Repo::with_feature();
    repo.git(&["commit", "--quiet", "--allow-empty", "-m", "nothing"]);
    let review = repo.review();
    for at in 0..3 {
        view(&repo, &review, Range::Commit(at));
    }
    let git = Listing {
        git: repo.scry_git(),
        runs: Cell::new(0),
        fails: Cell::new(true),
    };
    let git_dir = repo.path().join(".git");
    let mut cache = CommitFiles::default();

    let failed = branch_review::progress(&git, &git_dir, &review, &mut cache);
    assert_eq!(failed.commits, [Ring::Empty; 4]);
    assert!(failed.viewed_by_commits.is_empty());
    assert_eq!(git.runs.get(), 1);

    git.fails.set(false);
    let read = branch_review::progress(&git, &git_dir, &review, &mut cache);
    assert_eq!(
        read.commits,
        [Ring::Full, Ring::Full, Ring::Full, Ring::Empty]
    );
    assert_eq!(read.viewed_by_commits, ["cart.txt", "notes.txt"]);
    assert_eq!(git.runs.get(), 2);

    // A commit does not change: nothing is listed again.
    branch_review::progress(&git, &git_dir, &review, &mut cache);
    assert_eq!(git.runs.get(), 2);
}

#[test]
fn a_commit_with_some_files_viewed_is_partly_read_and_a_rename_is_followed() {
    let repo = Repo::new();
    repo.commit("start.txt", "start\n", "start");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    let long = "a line of the file\n".repeat(20);
    fs::write(repo.path().join("old.txt"), &long).unwrap();
    fs::write(repo.path().join("side.txt"), "side\n").unwrap();
    repo.git(&["add", "old.txt", "side.txt"]);
    repo.git(&["commit", "--quiet", "-m", "two files"]);
    repo.git(&["mv", "old.txt", "new.txt"]);
    repo.git(&["commit", "--quiet", "-m", "rename"]);
    let review = repo.review();
    let git = repo.scry_git();
    let git_dir = repo.path().join(".git");

    // Only old.txt of the first commit, then the rename.
    let first = review.comparison(Range::Commit(0));
    let files = diff::changed_files(&git, &repo.path(), &first, &[]).unwrap();
    let old = files.iter().find(|file| file.path == "old.txt").unwrap();
    let id = diff::content_id(&git, &repo.path(), &first, old);
    Viewed::load(&git_dir, &review.key(Range::Commit(0)))
        .set("old.txt", Some(&id), None)
        .unwrap();
    view(&repo, &review, Range::Commit(1));

    let progress = branch_review::progress(&git, &git_dir, &review, &mut CommitFiles::default());
    assert_eq!(progress.commits, [Ring::Part, Ring::Full]);
    // Under its new name; side.txt was never viewed.
    assert_eq!(progress.viewed_by_commits, ["new.txt"]);
}

#[test]
fn lines_a_later_commit_changes_again_are_found() {
    let repo = Repo::with_feature();
    let review = repo.review();
    let git = repo.scry_git();

    // The first commit adds lines 4 and 5; the third rewrites line 4.
    let later = changed_later(&git, &review, 0, "cart.txt");
    assert_eq!(
        later,
        [Later {
            first: 4,
            count: 1,
            commit: 2
        }]
    );
    // Nothing comes after the last commit, and notes.txt is not touched
    // again.
    assert!(changed_later(&git, &review, 2, "cart.txt").is_empty());
    assert!(changed_later(&git, &review, 1, "notes.txt").is_empty());
    assert!(changed_later(&git, &review, 0, "no such file").is_empty());
}

#[test]
fn only_lines_the_range_changed_are_marked_as_changed_again() {
    let repo = Repo::new();
    repo.commit("a.txt", "one\ntwo\nthree\nfour\n", "start");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.commit("a.txt", "one\nTWO\nTHREE\nfour\n", "shout two and three");
    repo.commit("a.txt", "ONE\nTWO!\nTHREE!\nfour\n", "shout one, insist");
    repo.commit("a.txt", "ONE\nTWO!\nTHREE!\n", "drop four");
    let review = repo.review();
    let git = repo.scry_git();

    let later = changed_later(&git, &review, 0, "a.txt");
    // Line 1 and lines 2 to 3 go in the second commit, line 4 in the
    // third: git may give 1 to 3 as one run or several.
    let by_line: Vec<(usize, usize)> = later
        .iter()
        .flat_map(|run| (run.first..run.first + run.count).map(|line| (line, run.commit)))
        .collect();
    assert_eq!(by_line, [(1, 1), (2, 1), (3, 1), (4, 2)]);

    let comparison = review.comparison(Range::Commit(0));
    let files = diff::changed_files(&git, &repo.path(), &comparison, &[]).unwrap();
    let FileDiff::Text(text) =
        diff::file_diff(&git, &repo.path(), &comparison, &files[0], Marks::Auto).unwrap()
    else {
        panic!("a text file");
    };
    // The first commit changed lines 2 and 3 only: lines 1 and 4 are
    // changed later, but were not this commit's.
    assert_eq!(
        later_on_changed_lines(&later, &text),
        [Later {
            first: 2,
            count: 2,
            commit: 1
        }]
    );
    // Lines next to each other that two commits change again are two
    // runs, each with its commit.
    let apart = [
        Later {
            first: 2,
            count: 1,
            commit: 1,
        },
        Later {
            first: 3,
            count: 1,
            commit: 2,
        },
    ];
    assert_eq!(later_on_changed_lines(&apart, &text), apart);
}

/// The summary names the author with the most commits first, whoever
/// wrote the first one.
#[test]
fn the_author_with_the_most_commits_comes_first() {
    let repo = Repo::new();
    repo.commit("a.txt", "one\n", "start");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.commit("a.txt", "one\ntwo\n", "by the test");
    for (count, content) in ["three", "four"].into_iter().enumerate() {
        fs::write(repo.path().join("b.txt"), content).unwrap();
        repo.git(&["add", "--", "b.txt"]);
        repo.git(&[
            "commit",
            "--quiet",
            "--author",
            "Ann <ann@example.com>",
            "-m",
            &format!("by Ann {count}"),
        ]);
    }
    let summary = repo
        .review()
        .summary(&repo.scry_git(), &repo.path())
        .unwrap();
    assert_eq!(summary.authors, ["Ann", "Scry Test"]);
}

/// A local default branch that was not pulled is not the base: the
/// remote's commits would read as the branch's own. The local one is,
/// when the branch left it last, or when both are as close.
#[test]
fn a_stale_local_default_branch_is_not_the_suggested_base() {
    let repo = Repo::new();
    repo.commit("f.txt", "1\n", "M1");
    // The remote moved on by two commits; main was not pulled.
    repo.git(&["checkout", "--quiet", "-b", "theirs"]);
    repo.commit("g.txt", "2\n", "M2");
    repo.commit("h.txt", "3\n", "M3");
    repo.git(&["update-ref", "refs/remotes/origin/main", "theirs"]);
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/main",
    ]);
    repo.git(&["checkout", "--quiet", "-b", "feature", "origin/main"]);
    repo.git(&["branch", "--quiet", "-D", "theirs"]);
    repo.commit("x.txt", "x\n", "F1");
    let git = repo.scry_git();

    let base = branch_review::suggested_base(&git, "feature").unwrap();
    assert_eq!(base, "origin/main");
    let review = Review::open(&git, "feature", &base).unwrap();
    let subjects: Vec<&str> = review
        .commits
        .iter()
        .map(|commit| commit.subject.as_str())
        .collect();
    assert_eq!(subjects, ["F1"]);
    let waiting = branch_review::waiting(&git).unwrap();
    assert_eq!((waiting.base.as_str(), waiting.commits), ("origin/main", 1));

    // A branch cut from the local main, which has a commit not pushed.
    repo.git(&["checkout", "--quiet", "main"]);
    repo.commit("local.txt", "mine\n", "L1");
    repo.git(&["checkout", "--quiet", "-b", "mine"]);
    repo.commit("y.txt", "y\n", "F2");
    assert_eq!(
        branch_review::suggested_base(&git, "mine").as_deref(),
        Some("main")
    );

    // No remote HEAD: `main` and `origin/main` are still a pair.
    repo.git(&["symbolic-ref", "--delete", "refs/remotes/origin/HEAD"]);
    assert_eq!(
        branch_review::suggested_base(&git, "feature").as_deref(),
        Some("origin/main")
    );
    // Both at the same commit: the local one.
    repo.git(&["update-ref", "refs/remotes/origin/main", "main"]);
    assert_eq!(
        branch_review::suggested_base(&git, "mine").as_deref(),
        Some("main")
    );
    // Without a local one, the remote's.
    repo.git(&["checkout", "--quiet", "--detach"]);
    repo.git(&["branch", "--quiet", "-D", "main"]);
    assert_eq!(
        branch_review::suggested_base(&git, "mine").as_deref(),
        Some("origin/main")
    );
}

/// A merge is not read alone: a file it wrote itself, as a conflict
/// resolved by hand is, is not viewed in all changes because the other
/// commits were. What a merge only brought in changes nothing.
#[test]
fn a_file_a_merge_wrote_is_not_viewed_by_the_other_commits() {
    let repo = Repo::with_feature();
    repo.git(&["checkout", "--quiet", "main"]);
    repo.commit("cart.txt", "ONE\ntwo\nthree\n", "shout one");
    repo.git(&["checkout", "--quiet", "feature"]);
    let git_dir = repo.path().join(".git");
    let git = repo.scry_git();
    let read = |review: &Review| {
        branch_review::progress(&git, &git_dir, review, &mut CommitFiles::default())
    };

    // A merge with no conflict: git wrote cart.txt from both sides, and
    // other.txt came from main alone.
    repo.git(&["merge", "--quiet", "--no-edit", "main"]);
    let review = repo.review();
    assert!(review.commits[3].merge);
    for at in 0..3 {
        view(&repo, &review, Range::Commit(at));
    }
    let progress = read(&review);
    assert_eq!(
        progress.commits,
        [Ring::Full, Ring::Full, Ring::Full, Ring::Empty]
    );
    assert_eq!(progress.viewed_by_commits, ["notes.txt"]);

    // Without the merge, both files are read.
    repo.git(&["reset", "--quiet", "--hard", "HEAD~1"]);
    let review = repo.review();
    assert_eq!(read(&review).viewed_by_commits, ["cart.txt", "notes.txt"]);

    // A conflict resolved with a third text, in a file whose commits
    // were all viewed.
    repo.git(&["checkout", "--quiet", "main"]);
    repo.commit("notes.txt", "their note\n", "their note");
    repo.git(&["checkout", "--quiet", "feature"]);
    let merged = Command::new("git")
        .arg("-C")
        .arg(repo.path())
        .args(["merge", "--quiet", "--no-edit", "main"])
        .env("GIT_CONFIG_GLOBAL", repo.root.path().join("gitconfig"))
        .env("GIT_CONFIG_NOSYSTEM", "1")
        // Without it, git stops before merging on a machine whose name
        // gives it no email to guess, and leaves no merge to commit.
        .env("GIT_AUTHOR_NAME", "Scry Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Scry Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .unwrap();
    assert!(!merged.status.success());
    fs::write(repo.path().join("notes.txt"), "a third note\n").unwrap();
    fs::write(
        repo.path().join("cart.txt"),
        "ONE\ntwo\nthree\nFOUR\nfive\n",
    )
    .unwrap();
    repo.git(&["add", "notes.txt", "cart.txt"]);
    repo.git(&["commit", "--quiet", "--no-edit"]);
    let review = repo.review();
    assert!(review.commits[3].merge);
    assert!(read(&review).viewed_by_commits.is_empty());
}

/// A commit with no parent on the branch's line (a history merged in
/// from elsewhere) is compared with nothing, and can be read.
#[test]
fn a_commit_with_no_parent_is_read_against_nothing() {
    let repo = Repo::new();
    repo.commit("main.txt", "main\n", "start");
    repo.git(&["checkout", "--quiet", "--orphan", "feature"]);
    repo.git(&["rm", "--quiet", "-rf", "."]);
    repo.commit("elsewhere.txt", "one\ntwo\n", "from elsewhere");
    repo.git(&[
        "merge",
        "--quiet",
        "--no-edit",
        "--allow-unrelated-histories",
        "main",
    ]);
    let git = repo.scry_git();
    let review = repo.review();
    assert_eq!(review.commits.len(), 2);
    let root = &review.commits[0];
    assert_eq!(root.subject, "from elsewhere");
    assert_eq!(root.files, 1);
    let nothing = git
        .run(&["hash-object", "-t", "tree", "/dev/null"])
        .unwrap();
    assert_eq!(root.parent, nothing.trim());

    let comparison = review.comparison(Range::Commit(0));
    let files = diff::changed_files(&git, &repo.path(), &comparison, &[]).unwrap();
    assert_eq!(files.len(), 1);
    assert_eq!(
        (files[0].path.as_str(), files[0].added),
        ("elsewhere.txt", Some(2))
    );
    let scope = review.scope(Range::Commit(0));
    assert_eq!(scope.old_label, &nothing.trim()[..7]);
    let progress = branch_review::progress(
        &git,
        &repo.path().join(".git"),
        &review,
        &mut CommitFiles::default(),
    );
    assert_eq!(progress.commits, [Ring::Empty, Ring::Empty]);
}

/// All changes end at the last commit the review read: a commit made
/// since is in neither the list nor the files, until the review is
/// opened again.
#[test]
fn all_changes_end_at_the_last_commit_read() {
    let repo = Repo::with_feature();
    let git = repo.scry_git();
    let review = repo.review();
    let tip = review.commits[2].id.clone();
    assert_eq!(review.tip(), tip);
    repo.commit("late.txt", "late\n", "late");
    repo.git(&["checkout", "--quiet", "main"]);
    repo.commit("more.txt", "more\n", "main moves again");

    assert_eq!(
        review.comparison(Range::All),
        Comparison::Commits {
            old: review.merge_base.clone(),
            new: tip
        }
    );
    let files = diff::changed_files(&git, &repo.path(), &review.comparison(Range::All), &[]);
    let paths: Vec<String> = files.unwrap().into_iter().map(|file| file.path).collect();
    assert_eq!(paths, ["cart.txt", "notes.txt"]);
    // The marks are still kept by the branches' names.
    assert_eq!(review.key(Range::All), "main...feature");
    // What the base has that the branch had not, then.
    let summary = review.summary(&git, &repo.path()).unwrap();
    assert_eq!(
        (summary.commits, summary.files, summary.base_ahead),
        (3, 2, 2)
    );

    // A branch with nothing of its own ends where it left the base.
    let empty = Review::open(&git, "main", "main").unwrap();
    assert_eq!(empty.tip(), empty.merge_base);
}

/// A name that starts with a dash is a revision, not an option; and the
/// user's `log.showSignature` does not reach what Scry reads.
#[test]
fn names_and_settings_do_not_change_what_git_is_asked() {
    let repo = Repo::with_feature();
    repo.git(&["update-ref", "refs/heads/-x", "feature"]);
    repo.git(&["config", "log.showSignature", "true"]);
    let git = repo.scry_git();
    let comparison = Comparison::Commits {
        old: String::from("main"),
        new: String::from("-x"),
    };
    let files = diff::changed_files(&git, &repo.path(), &comparison, &[]).unwrap();
    assert_eq!(files.len(), 3);
    let cart = files.iter().find(|file| file.path == "cart.txt").unwrap();
    assert!(matches!(
        diff::file_diff(&git, &repo.path(), &comparison, cart, Marks::Auto),
        Ok(FileDiff::Text(_))
    ));
    let review = Review::open(&git, "-x", "main").unwrap();
    assert_eq!(review.commits.len(), 3);
    assert_eq!(
        git.run(&["config", "--get", "log.showSignature"])
            .unwrap()
            .trim(),
        "false"
    );
}

/// Names git would quote (a space, a quote, an accent, a tab) are one
/// file each, under their own name, in the commit's count, its list and
/// what was read.
#[test]
fn odd_file_names_are_counted_and_followed() {
    let repo = Repo::new();
    repo.commit("start.txt", "start\n", "start");
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    let mut names = vec!["a b.txt", "caf\u{e9}.txt"];
    // Windows refuses a quote or a tab in a file name.
    if cfg!(unix) {
        names.extend(["say \"hi\".txt", "tab\there.txt"]);
    }
    for name in names.iter() {
        fs::write(repo.path().join(name), "text\n").unwrap();
    }
    repo.git(&["add", "--all"]);
    repo.git(&["commit", "--quiet", "-m", "odd names"]);
    let git = repo.scry_git();
    let review = repo.review();
    assert_eq!(review.commits[0].files, names.len());

    let comparison = review.comparison(Range::Commit(0));
    let files = diff::changed_files(&git, &repo.path(), &comparison, &[]).unwrap();
    let mut listed: Vec<&str> = files.iter().map(|file| file.path.as_str()).collect();
    listed.sort_unstable();
    let mut expected = names;
    expected.sort_unstable();
    assert_eq!(listed, expected);

    view(&repo, &review, Range::Commit(0));
    let progress = branch_review::progress(
        &git,
        &repo.path().join(".git"),
        &review,
        &mut CommitFiles::default(),
    );
    assert_eq!(progress.commits, [Ring::Full]);
    assert_eq!(progress.viewed_by_commits, expected);
}

/// The default branch is the one the remote's HEAD names, whatever its
/// name: its local branch, or the remote's when that one is closer.
#[test]
fn the_remote_s_head_names_the_default_branch() {
    let repo = Repo::new();
    repo.commit("f.txt", "1\n", "T1");
    repo.git(&["branch", "--quiet", "-m", "trunk"]);
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "trunk"]);
    repo.git(&[
        "symbolic-ref",
        "refs/remotes/origin/HEAD",
        "refs/remotes/origin/trunk",
    ]);
    repo.git(&["checkout", "--quiet", "-b", "feature"]);
    repo.commit("x.txt", "x\n", "F1");
    let git = repo.scry_git();
    assert_eq!(
        branch_review::suggested_base(&git, "feature").as_deref(),
        Some("trunk")
    );
    repo.git(&["update-ref", "refs/remotes/origin/trunk", "feature"]);
    repo.commit("y.txt", "y\n", "F2");
    assert_eq!(
        branch_review::suggested_base(&git, "feature").as_deref(),
        Some("origin/trunk")
    );
}

#[test]
fn a_live_value_is_equal_by_what_it_holds_and_to_itself() {
    let one = Live::new(vec![1]);
    assert_eq!(one, one);
    assert_eq!(one, Live::new(vec![1]));
    assert_ne!(one, Live::new(vec![2]));
    // A copy holds its own value: changing it leaves the first as it was.
    let copy = one.clone();
    copy.change(|value| value.push(2));
    assert_ne!(one, copy);
    assert_eq!(*one.read(), vec![1]);
}
