//! The review of a local branch against its base: which branches there
//! are, which base git suggests, the branch's own commits, and what each
//! range of them compares.
//!
//! The branch's commits are those on its first-parent line since it left
//! the base, oldest first. A range of them is one comparison of two
//! commits, so everything the Changes window does with a comparison
//! holds: the list of files, each file's rows, the "Viewed" marks.
//! Nothing here writes to the repository.

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, PoisonError, RwLock, RwLockReadGuard};

use crate::diff::{self, ChangedFile, Comparison, ContentId, Scope, TextDiff};
use crate::file_blame;
use crate::git::{Git, GitError};
use crate::pull_request::{self, HostError, Pending, Thread};
use crate::viewed::{self, AllViewed};

/// A branch a review can read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Branch {
    /// "feature/offline-sync", or "origin/main" for a remote-tracking one.
    pub name: String,
    /// The branch checked out.
    pub current: bool,
    pub remote: bool,
}

/// The local branches, the current one first, then the remote-tracking
/// ones; each group by name.
pub fn branches(git: &dyn Git) -> Result<Vec<Branch>, GitError> {
    let listed = git.run(&[
        "for-each-ref",
        "--format=%(HEAD)%09%(refname)%09%(symref)",
        "refs/heads",
        "refs/remotes",
    ])?;
    let mut branches: Vec<Branch> = listed
        .lines()
        .filter_map(|line| {
            let mut fields = line.splitn(3, '\t');
            let (head, name, symref) = (fields.next()?, fields.next()?, fields.next()?);
            // "origin/HEAD" names another branch: not one to review.
            if !symref.is_empty() {
                return None;
            }
            let (remote, name) = match name.strip_prefix("refs/heads/") {
                Some(name) => (false, name),
                None => (true, name.strip_prefix("refs/remotes/")?),
            };
            Some(Branch {
                name: name.to_string(),
                current: head == "*",
                remote,
            })
        })
        .collect();
    branches.sort_by(|a, b| (a.remote, !a.current, &a.name).cmp(&(b.remote, !b.current, &b.name)));
    Ok(branches)
}

/// The base git suggests for `branch`: the repository's default branch
/// (what `origin/HEAD` names, else `main` or `master`). Between the
/// local one and the remote's, the one `branch` left last: a local
/// `main` that was not pulled would count the remote's commits as the
/// branch's own. The local one when both are as close. For the default
/// branch itself, the branch it tracks: the review is then of what was
/// not pushed. `None` when git knows neither.
pub fn suggested_base(git: &dyn Git, branch: &str) -> Option<String> {
    let exists = |name: &str| {
        git.output(&[
            "rev-parse",
            "--verify",
            "--quiet",
            &format!("{name}^{{commit}}"),
        ])
        .is_ok_and(|output| output.status == Some(0))
    };
    let remote_default = git
        .output(&[
            "symbolic-ref",
            "--quiet",
            "--short",
            "refs/remotes/origin/HEAD",
        ])
        .ok()
        .filter(|output| output.status == Some(0))
        .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
        .filter(|name| !name.is_empty());
    // Each default branch as a pair: the local one, then the remote's.
    let mut pairs: Vec<[String; 2]> = Vec::new();
    if let Some(remote) = &remote_default
        && let Some((_, local)) = remote.split_once('/')
    {
        pairs.push([local.to_string(), remote.clone()]);
    }
    for name in ["main", "master"] {
        pairs.push([name.to_string(), format!("origin/{name}")]);
    }
    // How many commits `branch` has that `base` has not.
    let own = |base: &str| {
        git.run(&[
            "rev-list",
            "--count",
            "--end-of-options",
            &format!("{base}..{branch}"),
        ])
        .ok()
        .and_then(|count| count.trim().parse::<usize>().ok())
        .unwrap_or(usize::MAX)
    };
    for pair in &pairs {
        let there: Vec<&String> = pair
            .iter()
            .filter(|name| name.as_str() != branch && exists(name))
            .collect();
        // The first of the closest: the local one when both are as close.
        if let Some(base) = there.iter().min_by_key(|name| own(name)) {
            return Some((*base).clone());
        }
    }
    // The default branch itself: against what it tracks.
    git.output(&[
        "rev-parse",
        "--abbrev-ref",
        "--symbolic-full-name",
        &format!("{branch}@{{upstream}}"),
    ])
    .ok()
    .filter(|output| output.status == Some(0))
    .map(|output| String::from_utf8_lossy(&output.stdout).trim().to_string())
    .filter(|name| !name.is_empty() && name != branch)
}

/// A branch with commits of its own, waiting to be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub branch: String,
    pub base: String,
    /// Commits the branch has that the base has not.
    pub commits: usize,
}

/// The branch checked out, when git suggests a base for it and it has
/// commits the base has not: what a review would read. `None` on a
/// detached HEAD, with no base, or with nothing of its own.
pub fn waiting(git: &dyn Git) -> Option<Waiting> {
    let branch = git.run(&["branch", "--show-current"]).ok()?;
    let branch = branch.trim();
    if branch.is_empty() {
        return None;
    }
    let base = suggested_base(git, branch)?;
    let count = git
        .run(&[
            "rev-list",
            "--count",
            "--first-parent",
            "--end-of-options",
            &format!("{base}..{branch}"),
        ])
        .ok()?;
    let commits: usize = count.trim().parse().ok()?;
    (commits > 0).then(|| Waiting {
        branch: branch.to_string(),
        base,
        commits,
    })
}

/// One commit of the branch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub id: String,
    pub short_id: String,
    pub subject: String,
    pub author: String,
    /// Author time, in seconds since the Unix epoch.
    pub time: i64,
    /// What it is compared with: its first parent.
    pub parent: String,
    /// A merge: what it brought in is not a change of its own, so it is
    /// listed and cannot be read alone.
    pub merge: bool,
    /// How many files it changed against its first parent; 0 for a merge.
    pub files: usize,
}

/// Which commits of the branch are read, by their place in
/// `Review::commits`, from 0.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Range {
    /// The branch against its merge base with the base.
    All,
    /// One commit against its parent.
    Commit(usize),
    /// From the first commit to the last, both included.
    Commits(usize, usize),
}

impl Range {
    /// The same range with its ends in order; one commit when both ends
    /// are the same. A range that names a commit past the `count` there
    /// are is all changes: another commit is not shown in its place.
    pub fn within(self, count: usize) -> Range {
        match self {
            Range::Commit(at) if at < count => Range::Commit(at),
            Range::Commits(a, b) if a.max(b) < count => {
                if a == b {
                    Range::Commit(a)
                } else {
                    Range::Commits(a.min(b), a.max(b))
                }
            }
            // All changes, or a commit that is not there.
            _ => Range::All,
        }
    }

    /// The place of the last commit read; `None` for all of them.
    pub fn end(self) -> Option<usize> {
        match self {
            Range::All => None,
            Range::Commit(at) => Some(at),
            Range::Commits(_, end) => Some(end),
        }
    }
}

/// What the sheet says before a review starts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Summary {
    pub merge_base: String,
    /// The merge base's time, in seconds since the Unix epoch.
    pub merge_base_time: i64,
    /// Commits the base has that the branch has not: not reviewed.
    pub base_ahead: usize,
    pub commits: usize,
    /// Who wrote the commits, the one with the most first.
    pub authors: Vec<String>,
    pub files: usize,
    pub added: usize,
    pub removed: usize,
}

/// The pull request a review reads, when it reads one: its two ends
/// are then refs Scry fetched, and these are the words that name them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pull {
    pub number: u32,
    pub title: String,
    /// The branches' names on GitHub.
    pub head: String,
    pub base: String,
    pub url: String,
    /// What GitHub's API names it by, on which host, and the commit
    /// its branch was at when it was read: what a review is posted on.
    pub id: String,
    pub host: String,
    pub head_id: String,
    /// The user's login on GitHub, and whether they opened it: nobody
    /// approves their own pull request.
    pub viewer: String,
    pub mine: bool,
    /// Who opened it.
    pub author: String,
    /// The commit its base branch was at when it was read.
    pub base_id: String,
    /// What changes on GitHub while the review is open, as last read:
    /// every copy of the review sees it changed.
    pub github: Live<OnGithub>,
}

/// What GitHub says of a pull request that changes while its review is
/// open: a reply, a resolution, a review submitted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OnGithub {
    /// The commit the user's last review on GitHub was made at, and
    /// when, in seconds since 1970.
    pub reviewed: Option<(String, i64)>,
    /// The review the user started on GitHub and has not submitted:
    /// while it waits, nothing is posted from Scry.
    pub pending: Option<Pending>,
    /// The threads written on its lines.
    pub threads: Vec<Thread>,
}

impl OnGithub {
    /// The thread `id`, changed by `change`; `None` when there is none.
    pub fn change_thread(&mut self, id: &str, change: impl FnOnce(&mut Thread)) -> Option<Thread> {
        let thread = self.threads.iter_mut().find(|thread| thread.id == id)?;
        change(thread);
        Some(thread.clone())
    }
}

/// A value every copy of what holds it reads as it is now, and which
/// can be changed through a shared reference.
#[derive(Debug, Default)]
pub struct Live<T>(RwLock<T>);

impl<T> Live<T> {
    pub fn new(value: T) -> Live<T> {
        Live(RwLock::new(value))
    }

    /// The value as it is now; it does not change while this is held.
    pub fn read(&self) -> RwLockReadGuard<'_, T> {
        self.0.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// Changes the value, and gives what `change` gives.
    pub fn change<R>(&self, change: impl FnOnce(&mut T) -> R) -> R {
        change(&mut self.0.write().unwrap_or_else(PoisonError::into_inner))
    }
}

impl<T: Clone> Clone for Live<T> {
    fn clone(&self) -> Live<T> {
        Live::new(self.read().clone())
    }
}

impl<T: PartialEq> PartialEq for Live<T> {
    fn eq(&self, other: &Live<T>) -> bool {
        std::ptr::eq(self, other) || *self.read() == *other.read()
    }
}

impl<T: Eq> Eq for Live<T> {}

impl Pull {
    /// Whether a review or a reply can be posted on it; otherwise why
    /// not, for the user.
    pub fn takes_posts(&self) -> Result<(), HostError> {
        match self.github.read().pending {
            Some(_) => Err(HostError::Unsent(String::from(
                pull_request::PENDING_REVIEW,
            ))),
            None => Ok(()),
        }
    }
}

/// A branch read against a base.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Review {
    /// What git reads: a branch's name, or a ref.
    pub branch: String,
    pub base: String,
    /// `None` for a local branch.
    pub pull: Option<Arc<Pull>>,
    /// The commit the branch left the base at.
    pub merge_base: String,
    pub merge_base_short: String,
    /// The branch's own commits, oldest first.
    pub commits: Vec<Commit>,
}

/// Separates the fields of a commit in `git log`'s output, and starts
/// each commit.
const FIELD: char = '\u{1f}';
const RECORD: char = '\u{1e}';

impl Review {
    /// Reads `branch` against `base`: its merge base with it and its own
    /// commits.
    pub fn open(git: &dyn Git, branch: &str, base: &str) -> Result<Review, GitError> {
        let merge_base = git.run(&["merge-base", "--end-of-options", base, branch])?;
        let merge_base = merge_base.trim().to_string();
        let range = format!("{merge_base}..{branch}");
        let listed = git.run(&[
            "log",
            "--first-parent",
            "--reverse",
            "--diff-merges=first-parent",
            // As the list of a commit's files pairs them: a rename is
            // one file there, and one here.
            "--find-renames",
            "--name-only",
            "--format=%x1e%H%x1f%h%x1f%P%x1f%an%x1f%at%x1f%s",
            "--end-of-options",
            &range,
        ])?;
        let commits = listed
            .split(RECORD)
            .filter_map(|record| {
                let (header, files) = record.split_once('\n').unwrap_or((record, ""));
                let mut fields = header.splitn(6, FIELD);
                let id = fields.next().filter(|id| !id.is_empty())?;
                let short_id = fields.next()?;
                let parents: Vec<&str> = fields.next()?.split(' ').collect();
                let author = fields.next()?;
                let time = fields.next()?.parse().unwrap_or(0);
                let subject = fields.next()?;
                let merge = parents.len() > 1;
                Some(Commit {
                    id: id.to_string(),
                    short_id: short_id.to_string(),
                    subject: subject.to_string(),
                    author: author.to_string(),
                    time,
                    parent: parents.first().unwrap_or(&"").to_string(),
                    merge,
                    files: if merge {
                        0
                    } else {
                        files.lines().filter(|line| !line.is_empty()).count()
                    },
                })
            })
            .collect::<Vec<Commit>>();
        let mut commits = commits;
        // A commit with no parent is compared with nothing: the empty
        // tree, which git can read where it cannot read no name at all.
        if commits.iter().any(|commit| commit.parent.is_empty()) {
            let nothing = diff::empty_tree(git)?;
            for commit in &mut commits {
                if commit.parent.is_empty() {
                    commit.parent = nothing.clone();
                }
            }
        }
        Ok(Review {
            branch: branch.to_string(),
            base: base.to_string(),
            pull: None,
            merge_base_short: diff::short_id(git, &merge_base),
            merge_base,
            commits,
        })
    }

    /// The same review, of the pull request `pull`.
    pub fn of_pull(mut self, pull: Pull) -> Review {
        self.pull = Some(Arc::new(pull));
        self
    }

    /// The branch's last commit as it was read, or its merge base when
    /// it has none. The branch's name may have moved since.
    pub fn tip(&self) -> &str {
        self.commits
            .last()
            .map_or(&self.merge_base, |commit| &commit.id)
    }

    /// The branch's name as the window says it: the pull request's own
    /// on GitHub, not the ref it was fetched under.
    pub fn branch_name(&self) -> &str {
        self.pull.as_ref().map_or(&self.branch, |pull| &pull.head)
    }

    pub fn base_name(&self) -> &str {
        self.pull.as_ref().map_or(&self.base, |pull| &pull.base)
    }

    /// What the sheet says of this review.
    pub fn summary(&self, git: &dyn Git, root: &Path) -> Result<Summary, GitError> {
        let time = git.run(&["log", "-1", "--format=%at", &self.merge_base])?;
        let ahead = git.run(&[
            "rev-list",
            "--count",
            "--end-of-options",
            &format!("{}..{}", self.tip(), self.base),
        ])?;
        let files = diff::changed_files(git, root, &self.comparison(Range::All), &[])?;
        let mut authors: Vec<(String, usize)> = Vec::new();
        for commit in &self.commits {
            match authors.iter_mut().find(|(name, _)| *name == commit.author) {
                Some((_, count)) => *count += 1,
                None => authors.push((commit.author.clone(), 1)),
            }
        }
        authors.sort_by_key(|author| std::cmp::Reverse(author.1));
        Ok(Summary {
            merge_base: self.merge_base_short.clone(),
            merge_base_time: time.trim().parse().unwrap_or(0),
            base_ahead: ahead.trim().parse().unwrap_or(0),
            commits: self.commits.len(),
            authors: authors.into_iter().map(|(name, _)| name).collect(),
            files: files.len(),
            added: files.iter().filter_map(|file| file.added).sum(),
            removed: files.iter().filter_map(|file| file.removed).sum(),
        })
    }

    /// The two commits `range` compares. All changes end at the last
    /// commit read, not at the branch's name: the list of commits and
    /// what they change are of the same moment.
    pub fn comparison(&self, range: Range) -> Comparison {
        let ends = match range.within(self.commits.len()) {
            Range::All => None,
            Range::Commit(at) => Some((at, at)),
            Range::Commits(first, end) => Some((first, end)),
        };
        match ends {
            Some((first, end)) => Comparison::Commits {
                old: self.commits[first].parent.clone(),
                new: self.commits[end].id.clone(),
            },
            None => Comparison::Commits {
                old: self.merge_base.clone(),
                new: self.tip().to_string(),
            },
        }
    }

    /// Under which name the "Viewed" marks of `range` are kept. All
    /// changes are kept by the two branches' names, as `git scry diff
    /// base...branch` keeps them, so they hold when the branch moves; a
    /// commit or a range by its two commits.
    pub fn key(&self, range: Range) -> String {
        match range.within(self.commits.len()) {
            Range::All => format!("{}...{}", self.base, self.branch),
            Range::Commit(at) => self.ends_key(at, at),
            Range::Commits(first, end) => self.ends_key(first, end),
        }
    }

    fn ends_key(&self, first: usize, end: usize) -> String {
        format!("{}..{}", self.commits[first].parent, self.commits[end].id)
    }

    /// `range` with the words that name it in the window.
    pub fn scope(&self, range: Range) -> Scope {
        let range = range.within(self.commits.len());
        let total = self.commits.len();
        let commits = if total == 1 {
            String::from("1 commit")
        } else {
            format!("{total} commits")
        };
        let (old_label, old_note, new_label, new_note) = match range {
            Range::All => (
                self.base_name().to_string(),
                format!("merge base {}", self.merge_base_short),
                self.branch_name().to_string(),
                format!("all changes · {commits}"),
            ),
            Range::Commit(at) => {
                let commit = &self.commits[at];
                (
                    short(&commit.parent),
                    String::from("parent"),
                    commit.short_id.clone(),
                    format!("{} · commit {} of {total}", commit.subject, at + 1),
                )
            }
            Range::Commits(first, end) => (
                short(&self.commits[first].parent),
                format!("before commit {}", first + 1),
                self.commits[end].short_id.clone(),
                format!("commits {} to {} of {total}", first + 1, end + 1),
            ),
        };
        Scope {
            comparison: self.comparison(range),
            key: self.key(range),
            title: match &self.pull {
                Some(pull) => format!("#{} · {}", pull.number, pull.title),
                None => format!("Review · {}", self.branch),
            },
            detail: match &self.pull {
                Some(pull) => format!("{} into {} · {commits}", pull.head, pull.base),
                None => format!("Against {} · {commits}", self.base),
            },
            branch: None,
            old_label,
            new_label,
            old_note,
            new_note,
        }
    }

    /// The next commit that can be read alone after `range`'s end, or the
    /// one before its start; from all changes, the first or the last.
    pub fn step(&self, range: Range, forward: bool) -> Option<usize> {
        let readable = |at: &usize| !self.commits[*at].merge;
        match (range.within(self.commits.len()), forward) {
            (Range::All, true) => (0..self.commits.len()).find(readable),
            (Range::All, false) => (0..self.commits.len()).rev().find(readable),
            (Range::Commit(at), true) | (Range::Commits(_, at), true) => {
                (at + 1..self.commits.len()).find(readable)
            }
            (Range::Commit(at), false) | (Range::Commits(at, _), false) => {
                (0..at).rev().find(readable)
            }
        }
    }
}

/// The first characters of an id, when git is not asked.
fn short(id: &str) -> String {
    id.get(..7).unwrap_or(id).to_string()
}

/// How much of a commit, or of all changes, was read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ring {
    /// No file viewed.
    Empty,
    Part,
    /// Every file viewed: it is read.
    Full,
}

/// The files each commit changed, with their content ids: read once per
/// commit, since a commit does not change.
#[derive(Debug, Default)]
pub struct CommitFiles {
    files: HashMap<String, Vec<(ChangedFile, ContentId)>>,
    /// For a merge, the files it left unlike each of its parents.
    merged: HashMap<String, Vec<String>>,
}

impl CommitFiles {
    /// The files the merge `commit` wrote itself: those that are like
    /// none of its parents, as a conflict resolved by hand is. Every
    /// file, when git cannot tell.
    fn merged(&mut self, git: &dyn Git, commit: &Commit) -> Option<&[String]> {
        if !self.merged.contains_key(&commit.id) {
            let listed = git
                .run(&[
                    "diff-tree",
                    "-c",
                    "-r",
                    "--no-commit-id",
                    "--name-only",
                    "-z",
                    "--end-of-options",
                    &commit.id,
                ])
                .ok()?;
            let paths = listed
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(str::to_string)
                .collect();
            self.merged.insert(commit.id.clone(), paths);
        }
        self.merged.get(&commit.id).map(Vec::as_slice)
    }

    /// Reads the files of those of `commits` not read yet, in one run
    /// of git. A commit git could not read is not kept: it is asked
    /// again next time.
    fn read(&mut self, git: &dyn Git, commits: &[Commit]) {
        let asked: Vec<&Commit> = commits
            .iter()
            .filter(|commit| !commit.merge && !self.files.contains_key(&commit.id))
            .collect();
        if asked.is_empty() {
            return;
        }
        // "<commit> <parent>" compares the commit with that parent; a
        // commit alone, with --root, is the first one.
        let input: String = asked
            .iter()
            .map(|commit| match commit.parent.as_str() {
                "" => format!("{}\n", commit.id),
                parent => format!("{} {parent}\n", commit.id),
            })
            .collect();
        let Ok(listed) = git.run_with_input(
            &[
                "diff-tree",
                "--stdin",
                "--root",
                "-r",
                "--find-renames",
                "--raw",
                "--no-abbrev",
                "-z",
            ],
            input.as_bytes(),
        ) else {
            return;
        };
        // A commit that changes nothing is not named at all.
        for commit in &asked {
            self.files.entry(commit.id.clone()).or_default();
        }
        for (id, files) in split_by_commit(&listed) {
            if let Some(kept) = self.files.get_mut(id) {
                *kept = files
                    .into_iter()
                    .map(|file| {
                        // A commit's sides are blobs: their ids are its
                        // content, as the Changes window reads it.
                        let id = ContentId {
                            old: file.old_id.clone().unwrap_or_default(),
                            new: file.new_id.clone().unwrap_or_default(),
                        };
                        (file, id)
                    })
                    .collect();
            }
        }
    }
}

/// The output of `git diff-tree --stdin --raw -z`, by commit: each
/// commit's id, then its records as [`diff::parse_changes`] reads them.
fn split_by_commit(text: &str) -> Vec<(&str, Vec<ChangedFile>)> {
    let tokens: Vec<&str> = text.split('\0').collect();
    let mut blocks: Vec<(&str, Vec<ChangedFile>)> = Vec::new();
    let mut at = 0;
    while at < tokens.len() {
        let id = tokens[at];
        at += 1;
        if id.is_empty() {
            continue;
        }
        let from = at;
        // A record, then one path, or two for a rename or a copy.
        while let Some(record) = tokens.get(at).filter(|token| token.starts_with(':')) {
            let status = record.rsplit(' ').next().unwrap_or("");
            at += if status.starts_with(['R', 'C']) { 3 } else { 2 };
        }
        let end = at.min(tokens.len());
        blocks.push((id, diff::parse_changes(&tokens[from..end].join("\0"))));
    }
    blocks
}

/// What was read of a review, from the "Viewed" marks kept for each of
/// its commits.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Progress {
    /// One ring per commit, in the review's order; `Empty` for a merge.
    pub commits: Vec<Ring>,
    /// The files of all changes, by their path at the branch's end, that
    /// were viewed in every commit that touched them: viewed in all
    /// changes too, with nothing read twice. A file a merge wrote itself
    /// is not among them: a merge is not read alone.
    pub viewed_by_commits: Vec<String>,
}

/// Reads the marks of each commit of `review` in the repository whose
/// git folder is `git_dir`.
pub fn progress(
    git: &dyn Git,
    git_dir: &Path,
    review: &Review,
    cache: &mut CommitFiles,
) -> Progress {
    let mut rings = Vec::with_capacity(review.commits.len());
    // Nothing tells what a merge wrote, or a commit changed: no file is
    // then known to be read.
    let mut unknown = false;
    cache.read(git, &review.commits);
    let marks = AllViewed::load(git_dir);
    // A file's path now, with whether every commit that touched it so
    // far was viewed.
    let mut followed: HashMap<String, bool> = HashMap::new();
    for (at, commit) in review.commits.iter().enumerate() {
        if commit.merge {
            rings.push(Ring::Empty);
            match cache.merged(git, commit) {
                Some(written) => {
                    for path in written {
                        followed.insert(path.clone(), false);
                    }
                }
                None => unknown = true,
            }
            continue;
        }
        let Some(files) = cache.files.get(&commit.id) else {
            rings.push(Ring::Empty);
            unknown = true;
            continue;
        };
        let scope = review.key(Range::Commit(at));
        let mut viewed = 0;
        for (file, id) in files {
            let seen = marks.state(&scope, &file.path, id) == viewed::State::Viewed;
            viewed += usize::from(seen);
            let before = file
                .old_path
                .as_ref()
                .and_then(|old| followed.remove(old))
                .or_else(|| followed.get(&file.path).copied())
                .unwrap_or(true);
            followed.insert(file.path.clone(), before && seen);
        }
        rings.push(match viewed {
            0 => Ring::Empty,
            count if count == files.len() => Ring::Full,
            _ => Ring::Part,
        });
    }
    let mut viewed_by_commits: Vec<String> = followed
        .into_iter()
        .filter(|(_, viewed)| *viewed && !unknown)
        .map(|(path, _)| path)
        .collect();
    viewed_by_commits.sort();
    Progress {
        commits: rings,
        viewed_by_commits,
    }
}

/// Lines of the new side of a range that a later commit of the branch
/// changes or removes again.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Later {
    /// The first line, from 1, on the new side.
    pub first: usize,
    pub count: usize,
    /// The place in `Review::commits` of the commit that changes them.
    pub commit: usize,
}

/// The lines of `path`, as the commit at `end` of the review holds it,
/// that a later commit of the branch changes or removes: each run of
/// lines with the first commit that does. Empty for the branch's last
/// commit, and when git cannot follow the file.
pub fn changed_later(git: &dyn Git, review: &Review, end: usize, path: &str) -> Vec<Later> {
    let (Some(from), Some(tip)) = (review.commits.get(end), review.commits.last()) else {
        return Vec::new();
    };
    if from.id == tip.id {
        return Vec::new();
    }
    let places: HashMap<&str, usize> = review
        .commits
        .iter()
        .enumerate()
        .map(|(at, commit)| (commit.id.as_str(), at))
        .collect();
    // Backwards, git names for each line the last commit that still has
    // it: the next one on the branch changed it.
    let range = format!("{}..{}", from.id, tip.id);
    let mut parser = file_blame::Parser::new();
    let mut found: Vec<Later> = Vec::new();
    let mut feed = |line: &str| {
        if let Some(lines) = parser.feed(line)
            && let Some(last) = lines.commit.and_then(|at| parser.commits().get(at))
            && let Some(&kept_until) = places.get(last.id.as_str())
            && kept_until + 1 < review.commits.len()
        {
            found.push(Later {
                first: lines.first,
                count: lines.count,
                commit: kept_until + 1,
            });
        }
        true
    };
    let read = git.lines(
        &[
            "blame",
            "--incremental",
            "--reverse",
            "--first-parent",
            &range,
            "--",
            path,
        ],
        &[],
        &mut feed,
    );
    if read.is_err() {
        return Vec::new();
    }
    found.sort_by_key(|later| later.first);
    found
}

/// Of `later`, the lines that `diff` adds or changes, in runs: what the
/// file area dims, each run with the commit that changes it again.
pub fn later_on_changed_lines(later: &[Later], diff: &TextDiff) -> Vec<Later> {
    let mut changed = vec![false; diff.new_lines.len() + 1];
    for row in &diff.rows {
        if let (diff::RowKind::Added | diff::RowKind::Changed, Some(new)) = (row.kind, row.new)
            && let Some(slot) = changed.get_mut(new)
        {
            *slot = true;
        }
    }
    let mut runs: Vec<Later> = Vec::new();
    for entry in later {
        for line in entry.first..entry.first + entry.count {
            if !changed.get(line).copied().unwrap_or(false) {
                continue;
            }
            match runs.last_mut() {
                Some(run) if run.commit == entry.commit && run.first + run.count == line => {
                    run.count += 1;
                }
                _ => runs.push(Later {
                    first: line,
                    count: 1,
                    commit: entry.commit,
                }),
            }
        }
    }
    runs
}
