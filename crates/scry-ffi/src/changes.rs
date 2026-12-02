//! The Changes window: what differs between two versions of a repository,
//! and one file's diff ready to draw (`scry_core::diff` does the reading).

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};

use scry_core::branch_review;
use scry_core::comments::{self, Comments};
use scry_core::diff::{self, Comparison, Marks};
use scry_core::file_blame::Target;
use scry_core::git::{GitCli, GitError};
use scry_core::history;
use scry_core::line_asks::LineStore;
use scry_core::noise;
use scry_core::operation;
use scry_core::overview;
use scry_core::syntax::Language;
use scry_core::viewed::{self, Viewed};

use crate::file_blame::FileBlame;
use crate::{ByteRange, ScryError, Span, failed, span};

/// What the window says it compares.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangesHeader {
    /// The repository folder's name.
    pub repository: String,
    pub root: String,
    /// "Not committed", "Staged", a branch or a commit.
    pub title: String,
    /// "Against HEAD".
    pub detail: String,
    /// "Not committed, against HEAD": the window's subtitle.
    pub sentence: String,
    /// The branch checked out, when the working copy or the index is read.
    pub branch: Option<String>,
    /// The two sides' names, for the bar above the file.
    pub old_label: String,
    pub new_label: String,
    /// The files come in groups (staged, not staged, untracked): only for
    /// the working copy.
    pub grouped: bool,
    /// The working copy or the index is read: the files can change while
    /// the window is open.
    pub live: bool,
    /// Opened by `git difftool`, which gives two files or two folders and
    /// nothing else: no history, no blame, no repository to read again.
    pub reduced: bool,
    /// One file alone, with no list to choose from.
    pub single_file: bool,
    /// The repository's git folder, to watch with `root` when `live`;
    /// empty without a repository.
    pub git_dir: String,
    /// A file's history can be opened from this window.
    pub has_history: bool,
    /// The commit a file's history goes back from; `None` for HEAD, with
    /// what is not committed before it.
    pub history_from: Option<String>,
    /// What follows each side's name in the bar above the file, in a
    /// review: "merge base 4d5e6f7", "commit 2 of 7". Empty otherwise.
    #[uniffi(default = "")]
    pub old_note: String,
    #[uniffi(default = "")]
    pub new_note: String,
    /// A range of a branch's review.
    #[uniffi(default = false)]
    pub review: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChangeState {
    Added,
    Modified,
    Deleted,
    Renamed,
    Untracked,
    TypeChanged,
    Conflicted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ChangeGroup {
    Staged,
    NotStaged,
    Untracked,
}

/// A file that differs.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct ChangesFile {
    /// Its place in the list `files` returned: what `file_diff` takes.
    pub index: u32,
    pub path: String,
    /// The path on the old side, for a renamed file.
    pub old_path: Option<String>,
    pub name: String,
    /// The folder, with a trailing slash; empty at the root.
    pub directory: String,
    pub state: ChangeState,
    pub binary: bool,
    /// A repository inside the repository.
    pub submodule: bool,
    /// Lines added and removed, when they are counted.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    pub group: Option<ChangeGroup>,
    /// Under not staged, with part of its changes staged.
    pub partly_staged: bool,
    /// What identifies the content of its two sides: another one means
    /// the file changed.
    pub content_id: String,
    pub viewed: ViewedState,
    /// Why the file is noise, which "Hide noise" leaves out of the list;
    /// `None` for a file to read.
    #[uniffi(default = None)]
    pub noise: Option<FileNoise>,
}

/// The kinds of noise, in the order they are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, uniffi::Enum)]
pub enum NoiseCategory {
    Lock,
    Generated,
    Vendored,
    TestData,
    /// Renamed, moved or given another mode, with the same content.
    Unchanged,
    Binary,
    /// One of the user's rules.
    Rule,
}

/// Why a file is noise.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct FileNoise {
    pub category: NoiseCategory,
    /// "lock file: known name", "your rule: *.md".
    pub reason: String,
}

/// One of the user's rules for this repository.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoiseRule {
    pub pattern: String,
    /// How many files of the last list it names.
    pub files: u32,
}

/// The patterns "Hide files like this one" offers for a file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct NoiseProposals {
    /// The one proposed first.
    pub first: String,
    /// The file alone.
    pub file: String,
    /// The folder it is in; `None` at the root.
    pub folder: Option<String>,
    /// Every file with its extension; `None` for a name without one.
    pub kind: Option<String>,
    /// ".md", with `kind`.
    pub extension: Option<String>,
}

/// Where a file stands with its "Viewed" mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum ViewedState {
    NotViewed,
    Viewed,
    /// Viewed, and changed since.
    ChangedSince,
}

/// A line of one side, as drawn: tabs expanded.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiffLine {
    pub text: String,
    /// Its width in columns of the monospaced font.
    pub columns: u32,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum DiffRowKind {
    Unchanged,
    Added,
    Removed,
    Changed,
}

/// A row of the split view: the old line beside the new one, either one
/// missing. Numbers start at 1.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct DiffRow {
    pub kind: DiffRowKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    /// The changed parts of each line, in UTF-8 bytes of its text.
    pub old_words: Vec<ByteRange>,
    pub new_words: Vec<ByteRange>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum UnifiedKind {
    Unchanged,
    Added,
    Removed,
}

/// A line of the unified view: in each block the removed lines, then the
/// added ones.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct UnifiedDiffLine {
    pub kind: UnifiedKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub words: Vec<ByteRange>,
}

/// A block of changed lines: what "next change" moves between.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct DiffChange {
    /// Its first row and its rows, in the split view.
    pub first_row: u32,
    pub row_count: u32,
    /// Its first line in the unified view, where it has `removed + added`
    /// lines.
    pub first_line: u32,
    pub added: u32,
    pub removed: u32,
}

/// A text file's diff, ready to draw in either layout.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TextDiffInfo {
    pub old_lines: Vec<DiffLine>,
    pub new_lines: Vec<DiffLine>,
    pub rows: Vec<DiffRow>,
    pub unified: Vec<UnifiedDiffLine>,
    pub changes: Vec<DiffChange>,
    /// The widest line of either side, in columns.
    pub longest_line: u32,
    pub added: u32,
    pub removed: u32,
    /// Each side's last line has no line ending.
    pub old_missing_final_newline: bool,
    pub new_missing_final_newline: bool,
    /// A large file, opened without syntax colours and word marks.
    pub large: bool,
    /// The language's name, when Scry has a grammar for the file.
    pub language: Option<String>,
}

/// One file's diff.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum FileDiffInfo {
    Text {
        diff: TextDiffInfo,
    },
    /// Sizes in bytes; `None` for a side the file is not on.
    Binary {
        old_size: Option<u64>,
        new_size: Option<u64>,
    },
    Submodule,
    /// Left with conflicts by a merge: the merge editor resolves it.
    Conflicted,
}

/// The commit that last touched a file.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LastCommit {
    pub id: String,
    /// The id cut to seven characters.
    pub short_id: String,
    pub subject: String,
    pub author: String,
    /// When it was written, in seconds since 1970.
    pub time: i64,
}

/// What the inspector says of a file beside its diff. Everything is
/// `None` without a repository.
#[derive(Debug, Clone, PartialEq, Eq, Default, uniffi::Record)]
pub struct FileFacts {
    /// Sizes in bytes; `None` for a side the file is not on.
    pub old_size: Option<u64>,
    pub new_size: Option<u64>,
    /// `None` for a file no commit holds yet.
    pub last_commit: Option<LastCommit>,
}

/// What waits in a repository, for the list of recent ones.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum RepositoryWaiting {
    /// A merge, rebase, cherry-pick or revert in progress, or files left
    /// with conflicts without one: `headline` says which, `unresolved`
    /// how many files still have conflicts.
    Resolving {
        headline: String,
        unresolved: u32,
    },
    /// Files not committed, untracked ones included.
    NotCommitted {
        files: u32,
    },
    Nothing,
    /// The folder is gone, or is no longer a repository.
    Missing,
}

/// What waits in the repository holding `path`: what its window would
/// open on. Runs git a few times: call it off the main thread.
#[uniffi::export]
pub fn repository_waiting(path: String) -> RepositoryWaiting {
    let folder = PathBuf::from(&path);
    if !folder.is_dir() {
        return RepositoryWaiting::Missing;
    }
    let Ok(root) = overview::root(&GitCli::discover(folder)) else {
        return RepositoryWaiting::Missing;
    };
    let git = GitCli::discover(root.clone());
    let current = operation::current(&git).ok().flatten();
    let unresolved = operation::conflicted_paths(&git).map_or(0, |paths| paths.len());
    if current.is_some() || unresolved > 0 {
        return RepositoryWaiting::Resolving {
            headline: current.map_or_else(
                || String::from("Conflicts left"),
                |operation| operation.headline(),
            ),
            unresolved: unresolved as u32,
        };
    }
    let files = Comparison::uncommitted(&git)
        .and_then(|comparison| diff::changed_files(&git, &root, &comparison, &[]))
        .map_or(0, |files| files.len());
    if files > 0 {
        RepositoryWaiting::NotCommitted {
            files: files as u32,
        }
    } else {
        RepositoryWaiting::Nothing
    }
}

/// Where the files come from.
enum Source {
    /// Two versions of a repository.
    Repository {
        git: GitCli,
        root: PathBuf,
        /// Empty when git could not tell: nothing is then marked viewed.
        git_dir: PathBuf,
        scope: diff::Scope,
        paths: Vec<String>,
        /// The review this is a range of, with the place of the range's
        /// last commit; `None` for the last commit of the branch.
        review: Option<(Arc<branch_review::Review>, Option<usize>)>,
    },
    /// Two files `git difftool` handed over; `name` is the file's path in
    /// the repository, when git gave it.
    Files {
        git: GitCli,
        old: PathBuf,
        new: PathBuf,
        name: String,
    },
    /// Two folders, from `git difftool --dir-diff`.
    Folders {
        git: GitCli,
        old: PathBuf,
        new: PathBuf,
    },
    /// One file at a point of its history.
    Point {
        git: GitCli,
        root: PathBuf,
        /// `None` when the point is the pin: nothing differs.
        sides: Mutex<Option<history::Sides>>,
        /// What the sides are read again from at each list, where what
        /// is not committed is one of them.
        moving: Option<Box<Moving>>,
        header: ChangesHeader,
    },
}

/// A point and what it is compared with, for sides that can move: an
/// untracked file gets added, a rename gets staged.
pub(crate) struct Moving {
    pub point: history::Point,
    pub pin: Option<history::Pin>,
    pub order: history::Order,
}

/// What differs between two versions of one repository, or between the
/// two files or folders of `git difftool`.
#[derive(uniffi::Object)]
pub struct ChangeSet {
    source: Source,
    /// The files as last listed: `file_diff` takes one by its index.
    files: Mutex<Vec<Listed>>,
    /// The text diff last read for Explain on lines, with its file's path
    /// and content: read again only when the file changes.
    explained: Mutex<Option<(String, diff::ContentId, Arc<diff::TextDiff>)>>,
    /// The repository's git folder, found once; `None` without one.
    git_dir: OnceLock<Option<PathBuf>>,
}

/// What Explain on lines needs of one file of the list.
pub(crate) struct Asked {
    pub store: LineStore,
    pub git_dir: PathBuf,
    /// The file's path in the version its lines are selected in.
    pub path: String,
    /// That version: the new side, or the old one of a deleted file.
    pub target: Target,
    pub old_side: bool,
    /// What the window compares, in its words.
    pub what: String,
    pub diff: Arc<diff::TextDiff>,
}

/// A file of the list, with its content's id when it was listed.
#[derive(Clone)]
struct Listed {
    file: diff::ChangedFile,
    id: diff::ContentId,
    noise: Option<noise::Noise>,
}

/// A git to compare files outside a repository with: where it runs does
/// not matter.
fn plain_git() -> GitCli {
    GitCli::discover(std::env::temp_dir())
}

fn diff_error(error: diff::DiffError) -> ScryError {
    match error {
        diff::DiffError::Git(error) => ScryError::from(error),
        other => failed(other),
    }
}

#[uniffi::export]
impl ChangeSet {
    /// What `git scry diff` compares in the repository holding `path`:
    /// everything not committed, or `revisions` (a commit, `a..b`,
    /// `a...b`), the index in place of the working copy with `staged`,
    /// limited to `paths` (from the repository's root) when there are
    /// some.
    #[uniffi::constructor]
    pub fn open(
        path: String,
        staged: bool,
        revisions: Option<String>,
        paths: Vec<String>,
    ) -> Result<Arc<ChangeSet>, ScryError> {
        let probe = GitCli::discover(PathBuf::from(&path));
        let root = overview::root(&probe).map_err(|error| match error {
            GitError::Spawn(_) => ScryError::from(error),
            _ => ScryError::NotARepository {
                message: format!("{path} is not in a git repository."),
            },
        })?;
        let git = GitCli::discover(root.clone());
        let scope =
            diff::Scope::of(&git, staged, revisions.as_deref()).map_err(|error| match error {
                diff::ScopeError::Git(error) => ScryError::from(error),
                refused => ScryError::Refused {
                    message: crate::sentence(&refused),
                },
            })?;
        Ok(Arc::new(ChangeSet {
            source: Source::Repository {
                git_dir: scry_core::asks::git_dir(&git).unwrap_or_default(),
                git,
                root,
                scope,
                paths,
                review: None,
            },
            files: Mutex::new(Vec::new()),
            explained: Mutex::new(None),
            git_dir: OnceLock::new(),
        }))
    }

    /// One commit of the repository holding `path`, against its parent:
    /// what "Show the Whole Commit" opens.
    #[uniffi::constructor]
    pub fn open_commit(path: String, commit: String) -> Result<Arc<ChangeSet>, ScryError> {
        let probe = GitCli::discover(PathBuf::from(&path));
        let root = overview::root(&probe)?;
        let git = GitCli::discover(root.clone());
        let scope = diff::Scope::commit(&git, &commit)?;
        Ok(Arc::new(ChangeSet {
            source: Source::Repository {
                git_dir: scry_core::asks::git_dir(&git).unwrap_or_default(),
                git,
                root,
                scope,
                paths: Vec::new(),
                review: None,
            },
            files: Mutex::new(Vec::new()),
            explained: Mutex::new(None),
            git_dir: OnceLock::new(),
        }))
    }

    /// The two files `git difftool` hands over, or its two folders with
    /// `--dir-diff`; `name` is the file's path in the repository
    /// (`$MERGED`), empty when git gave none.
    #[uniffi::constructor]
    pub fn open_difftool(old: String, new: String, name: String) -> Arc<ChangeSet> {
        let (old, new) = (PathBuf::from(old), PathBuf::from(new));
        let source = if old.is_dir() && new.is_dir() {
            Source::Folders {
                git: plain_git(),
                old,
                new,
            }
        } else {
            let name = if name.is_empty() {
                new.file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default()
            } else {
                name
            };
            Source::Files {
                git: plain_git(),
                old,
                new,
                name,
            }
        };
        Arc::new(ChangeSet {
            source,
            files: Mutex::new(Vec::new()),
            explained: Mutex::new(None),
            git_dir: OnceLock::new(),
        })
    }

    pub fn header(&self) -> ChangesHeader {
        match &self.source {
            Source::Repository {
                root,
                scope,
                git_dir,
                review,
                ..
            } => ChangesHeader {
                old_note: scope.old_note.clone(),
                new_note: scope.new_note.clone(),
                review: review.is_some(),
                git_dir: git_dir.display().to_string(),
                repository: root
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                root: root.display().to_string(),
                title: scope.title.clone(),
                detail: scope.detail.clone(),
                sentence: match review {
                    Some((review, _)) => match &review.pull {
                        Some(pull) => format!(
                            "Pull request #{}, {} into {}",
                            pull.number, pull.head, pull.base
                        ),
                        None => {
                            format!("Review of {} against {}", review.branch, review.base)
                        }
                    },
                    None => scope.sentence(),
                },
                branch: scope.branch.clone(),
                old_label: scope.old_label.clone(),
                new_label: scope.new_label.clone(),
                grouped: matches!(scope.comparison, Comparison::WorkingCopy { .. }),
                live: !matches!(scope.comparison, Comparison::Commits { .. }),
                reduced: false,
                single_file: false,
                has_history: true,
                history_from: match &scope.comparison {
                    Comparison::Commits { new, .. } => Some(new.clone()),
                    _ => None,
                },
            },
            Source::Point { header, .. } => header.clone(),
            Source::Files { old, new, name, .. } => ChangesHeader {
                repository: Path::new(name)
                    .file_name()
                    .map(|name| name.to_string_lossy().into_owned())
                    .unwrap_or_else(|| name.clone()),
                root: String::new(),
                title: name.clone(),
                detail: String::from("git difftool · two files"),
                sentence: String::from("git difftool · two files"),
                branch: None,
                // The two paths as git gave them.
                old_label: old.display().to_string(),
                new_label: new.display().to_string(),
                grouped: false,
                live: false,
                reduced: true,
                single_file: true,
                git_dir: String::new(),
                has_history: false,
                history_from: None,
                old_note: String::new(),
                new_note: String::new(),
                review: false,
            },
            Source::Folders { .. } => ChangesHeader {
                repository: String::from("git difftool"),
                root: String::new(),
                title: String::from("git difftool"),
                detail: String::from("Two folders, from --dir-diff"),
                sentence: String::from("git difftool · two folders"),
                branch: None,
                old_label: String::from("Before"),
                new_label: String::from("After"),
                grouped: false,
                live: false,
                reduced: true,
                single_file: false,
                git_dir: String::new(),
                has_history: false,
                history_from: None,
                old_note: String::new(),
                new_note: String::new(),
                review: false,
            },
        }
    }

    /// The files that differ, read again.
    pub fn files(&self) -> Result<Vec<ChangesFile>, ScryError> {
        let files = match &self.source {
            Source::Repository {
                git,
                root,
                scope,
                paths,
                ..
            } => diff::changed_files(git, root, &scope.comparison, paths)?,
            Source::Files {
                git,
                old,
                new,
                name,
            } => {
                // One entry, with the counts of its own diff.
                let read = diff::plain_files(git, old, new, Marks::Auto).map_err(diff_error)?;
                let mut file = diff::ChangedFile {
                    path: name.clone(),
                    old_path: None,
                    name: Path::new(name)
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| name.clone()),
                    directory: match name.rfind('/') {
                        Some(slash) => name[..=slash].to_string(),
                        None => String::new(),
                    },
                    state: diff::FileState::Modified,
                    binary: false,
                    submodule: false,
                    added: None,
                    removed: None,
                    group: None,
                    partly_staged: false,
                    old_id: None,
                    new_id: None,
                };
                match read {
                    diff::FileDiff::Text(text) => {
                        let (added, removed) = text.counts();
                        file.added = Some(added);
                        file.removed = Some(removed);
                    }
                    diff::FileDiff::Binary { .. } => file.binary = true,
                    diff::FileDiff::Submodule | diff::FileDiff::Conflicted => {}
                }
                vec![file]
            }
            Source::Folders { git, old, new } => {
                diff::folder_files(git, old, new).map_err(diff_error)?
            }
            Source::Point {
                git,
                root,
                sides,
                moving,
                ..
            } => {
                let mut sides = unpoisoned(sides);
                if let Some(moving) = moving {
                    *sides = history::sides(
                        git,
                        root,
                        &moving.point,
                        moving.pin.as_ref(),
                        moving.order,
                    )?;
                }
                match &*sides {
                    Some(sides) => history::sides_file(git, root, sides)?.into_iter().collect(),
                    None => Vec::new(),
                }
            }
        };
        let marks = self.marks();
        let mut found = match &self.source {
            Source::Repository {
                git, root, scope, ..
            } => noise::classify(
                git,
                root,
                &scope.comparison,
                &files,
                self.rules()
                    .as_ref()
                    .map_or(&[][..], |rules| rules.patterns()),
            ),
            _ => vec![None; files.len()],
        }
        .into_iter();
        let listed: Vec<Listed> = files
            .into_iter()
            .map(|file| {
                let id = match &self.source {
                    Source::Repository {
                        git, root, scope, ..
                    } => diff::content_id(git, root, &scope.comparison, &file),
                    Source::Point {
                        git, root, sides, ..
                    } => match &*unpoisoned(sides) {
                        Some(sides) => history::sides_content_id(git, root, sides, &file),
                        None => diff::ContentId::default(),
                    },
                    _ => diff::ContentId::default(),
                };
                Listed {
                    file,
                    id,
                    noise: found.next().flatten(),
                }
            })
            .collect();
        let infos = listed
            .iter()
            .enumerate()
            .map(|(index, listed)| {
                let state = marks.as_ref().map_or(viewed::State::NotViewed, |marks| {
                    marks.state(&listed.file.path, &listed.id)
                });
                changed_file(index, listed, state)
            })
            .collect();
        *self.lock() = listed;
        Ok(infos)
    }

    /// Marks the file at `index` of the last list viewed, with the
    /// content it had when listed, or removes its mark.
    pub fn set_viewed(&self, index: u32, viewed: bool) -> Result<(), ScryError> {
        let Some(mut marks) = self.marks() else {
            return Err(ScryError::Refused {
                message: String::from("Files cannot be marked viewed in this window."),
            });
        };
        let listed = self.lock().clone();
        let Some(file) = listed.get(index as usize) else {
            return Err(ScryError::Refused {
                message: String::from("This file is no longer in the list."),
            });
        };
        // With paths asked, the list is not the whole change: the marks
        // of the files left out are kept.
        let whole = matches!(&self.source, Source::Repository { paths, .. } if paths.is_empty());
        let paths: Vec<&str> = listed
            .iter()
            .map(|listed| listed.file.path.as_str())
            .collect();
        marks
            .set(
                &file.file.path,
                viewed.then_some(&file.id),
                whole.then_some(paths.as_slice()),
            )
            .map_err(failed)
    }

    /// The diff of the file at `index` of the last list. A large file
    /// comes without colours and word marks unless `all_marks` asks for
    /// them.
    pub fn file_diff(&self, index: u32, all_marks: bool) -> Result<FileDiffInfo, ScryError> {
        let Some(file) = self
            .lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
        else {
            return Err(ScryError::Refused {
                message: String::from("This file is no longer in the list."),
            });
        };
        let marks = if all_marks {
            Marks::Always
        } else {
            Marks::Auto
        };
        let read = self.read(&file, marks)?;
        Ok(file_diff(read, Path::new(&file.path)))
    }
}

impl ChangeSet {
    /// A range of `review` in the repository at `root`: `end` is the
    /// place of the range's last commit, `None` for all changes.
    pub(crate) fn of_review(
        git: GitCli,
        root: PathBuf,
        git_dir: PathBuf,
        review: Arc<branch_review::Review>,
        range: branch_review::Range,
    ) -> Arc<ChangeSet> {
        Arc::new(ChangeSet {
            source: Source::Repository {
                git_dir,
                git,
                root,
                scope: review.scope(range),
                paths: Vec::new(),
                review: Some((review.clone(), range.within(review.commits.len()).end())),
            },
            files: Mutex::new(Vec::new()),
            explained: Mutex::new(None),
            git_dir: OnceLock::new(),
        })
    }
}

/// Lines of the file on screen that a later commit of the reviewed
/// branch changes or removes again.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct LaterLines {
    /// The first line, from 1, on the new side.
    pub first: u32,
    pub count: u32,
    /// The place of that commit among the review's, from 0.
    pub commit: u32,
    pub short_id: String,
}

#[uniffi::export]
impl ChangeSet {
    /// In a review's range that stops before the branch's last commit:
    /// the lines the file at `index` adds or changes that a later commit
    /// changes again. Empty everywhere else.
    pub fn changed_later(&self, index: u32) -> Vec<LaterLines> {
        let Source::Repository {
            git,
            review: Some((review, Some(end))),
            ..
        } = &self.source
        else {
            return Vec::new();
        };
        let Some(file) = self
            .lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
        else {
            return Vec::new();
        };
        if file.state == diff::FileState::Deleted {
            return Vec::new();
        }
        let later = branch_review::changed_later(git, review, *end, &file.path);
        if later.is_empty() {
            return Vec::new();
        }
        let Ok(diff::FileDiff::Text(text)) = self.read(&file, Marks::Auto) else {
            return Vec::new();
        };
        branch_review::later_on_changed_lines(&later, &text)
            .into_iter()
            .map(|run| LaterLines {
                first: run.first as u32,
                count: run.count as u32,
                commit: run.commit as u32,
                short_id: review
                    .commits
                    .get(run.commit)
                    .map(|commit| commit.short_id.clone())
                    .unwrap_or_default(),
            })
            .collect()
    }
}

/// A private comment of the review, as it was written.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct LineComment {
    pub id: String,
    pub path: String,
    /// On the old side of the change.
    pub old_side: bool,
    /// The lines it was written on, from 1.
    pub first: u32,
    pub last: u32,
    /// Their text then.
    pub on: Vec<String>,
    /// Markdown.
    pub text: String,
    /// When it was written, in milliseconds since 1970.
    pub created: u64,
    pub edited: Option<u64>,
    pub done: bool,
    /// The agent whose finding it was kept from ("claude-code 2.1.330");
    /// `None` when the user wrote it.
    #[uniffi(default = None)]
    pub from: Option<String>,
}

/// A comment where it shows in the file on screen.
#[derive(Debug, Clone, PartialEq, Eq, Hash, uniffi::Record)]
pub struct PlacedComment {
    pub comment: LineComment,
    /// The lines it shows under, from 1, on its side.
    pub first: u32,
    pub last: u32,
    /// Its lines are not found again: it shows where they were.
    pub outdated: bool,
}

pub(crate) fn line_comment(comment: &comments::Comment) -> LineComment {
    LineComment {
        id: comment.id.clone(),
        path: comment.path.clone(),
        old_side: comment.side == comments::Side::Old,
        first: comment.first as u32,
        last: comment.last as u32,
        on: comment.on.clone(),
        text: comment.text.clone(),
        created: comment.created,
        edited: comment.edited,
        done: comment.done,
        from: comment.from.clone(),
    }
}

pub(crate) fn millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_millis() as u64)
}

impl ChangeSet {
    /// The comments of the review this change is a range of, read
    /// again; `None` outside a review.
    fn comments(&self) -> Option<Comments> {
        match &self.source {
            Source::Repository {
                git_dir,
                review: Some((review, _)),
                ..
            } if !git_dir.as_os_str().is_empty() => Some(Comments::load(
                git_dir,
                &review.key(branch_review::Range::All),
            )),
            _ => None,
        }
    }

    /// The pull request this change is a range of; `None` outside one.
    pub(crate) fn pull(&self) -> Option<Arc<branch_review::Pull>> {
        match &self.source {
            Source::Repository {
                review: Some((review, _)),
                ..
            } => review.pull.clone(),
            _ => None,
        }
    }

    /// All the changes of the review this change is a range of, read
    /// apart from it; `None` outside a review.
    pub(crate) fn all_changes(&self) -> Option<Arc<ChangeSet>> {
        match &self.source {
            Source::Repository {
                git,
                root,
                git_dir,
                review: Some((review, _)),
                ..
            } => Some(ChangeSet::of_review(
                git.clone(),
                root.clone(),
                git_dir.clone(),
                review.clone(),
                branch_review::Range::All,
            )),
            _ => None,
        }
    }

    /// What the agent's review needs: `None` outside a review.
    pub(crate) fn reviewed(&self) -> Option<crate::agent_review::Reviewed> {
        match &self.source {
            Source::Repository {
                git,
                git_dir,
                scope,
                review: Some((review, _)),
                ..
            } if !git_dir.as_os_str().is_empty() => Some(crate::agent_review::Reviewed {
                git: git.clone(),
                git_dir: git_dir.clone(),
                review: review.clone(),
                comparison: scope.comparison.clone(),
            }),
            _ => None,
        }
    }

    /// The file at `index` of the last list.
    pub(crate) fn listed_file(&self, index: u32) -> Option<diff::ChangedFile> {
        self.lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
    }

    pub(crate) fn read_file(
        &self,
        file: &diff::ChangedFile,
        marks: Marks,
    ) -> Result<diff::FileDiff, ScryError> {
        self.read(file, marks)
    }

    pub(crate) fn changed_comments(&self) -> Result<Comments, ScryError> {
        self.comments().ok_or_else(|| ScryError::Refused {
            message: String::from("Comments are written in the review of a branch."),
        })
    }
}

#[uniffi::export]
impl ChangeSet {
    /// Whether comments can be written on this change: it is a range of
    /// a branch's review.
    pub fn keeps_comments(&self) -> bool {
        self.comments().is_some()
    }

    /// Every comment of the review, in the order they were written.
    pub fn review_comments(&self) -> Vec<LineComment> {
        self.comments()
            .map(|comments| comments.all().iter().map(line_comment).collect())
            .unwrap_or_default()
    }

    /// The comments on the file at `index` of the last list, each where
    /// it shows in the file as this range has it.
    pub fn file_comments(&self, index: u32) -> Vec<PlacedComment> {
        let Some(comments) = self.comments() else {
            return Vec::new();
        };
        let Some(file) = self
            .lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
        else {
            return Vec::new();
        };
        if comments.on(&file.path).next().is_none() {
            return Vec::new();
        }
        let Ok(diff::FileDiff::Text(text)) = self.read(&file, Marks::Auto) else {
            return Vec::new();
        };
        comments
            .on(&file.path)
            .map(|comment| {
                let lines = match comment.side {
                    comments::Side::Old => &text.old_lines,
                    comments::Side::New => &text.new_lines,
                };
                let (first, last, outdated) = match comment.place(lines) {
                    comments::Place::At { first, last } => (first, last, false),
                    comments::Place::Outdated { first, last } => (first, last, true),
                };
                PlacedComment {
                    comment: line_comment(comment),
                    first: first as u32,
                    last: last as u32,
                    outdated,
                }
            })
            .collect()
    }

    /// Writes a comment on lines `first..=last` (from 1) of one side of
    /// the file at `index`, and gives its id.
    pub fn add_comment(
        &self,
        index: u32,
        old_side: bool,
        first: u32,
        last: u32,
        text: String,
    ) -> Result<String, ScryError> {
        let mut comments = self.changed_comments()?;
        let gone = || ScryError::Refused {
            message: String::from("These lines are no longer in the file."),
        };
        let file = self
            .lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
            .ok_or_else(gone)?;
        let diff::FileDiff::Text(diff) = self.read(&file, Marks::Auto)? else {
            return Err(ScryError::Refused {
                message: String::from("Comments are written on the lines of a text file."),
            });
        };
        let lines = if old_side {
            &diff.old_lines
        } else {
            &diff.new_lines
        };
        let (first, last) = (first as usize, last as usize);
        if first == 0 || last < first || last > lines.len() {
            return Err(gone());
        }
        if text.trim().is_empty() {
            return Err(ScryError::Refused {
                message: String::from("The comment is empty."),
            });
        }
        comments
            .add(
                &file.path,
                if old_side {
                    comments::Side::Old
                } else {
                    comments::Side::New
                },
                first,
                lines[first - 1..last].to_vec(),
                &text,
                millis(),
            )
            .map_err(|error| failed(format!("The comment could not be kept: {error}")))
    }

    pub fn edit_comment(&self, id: String, text: String) -> Result<(), ScryError> {
        if text.trim().is_empty() {
            return Err(ScryError::Refused {
                message: String::from("The comment is empty."),
            });
        }
        self.changed_comments()?
            .edit(&id, &text, millis())
            .map_err(|error| failed(format!("The comment could not be kept: {error}")))
    }

    pub fn delete_comment(&self, id: String) -> Result<(), ScryError> {
        self.changed_comments()?
            .delete(&id)
            .map_err(|error| failed(format!("The comment could not be deleted: {error}")))?;
        // A finding it was kept from is a proposal again, to keep or
        // dismiss.
        if let Some(reviewed) = self.reviewed() {
            let _ = reviewed.store().unkeep(&reviewed.key(), &id);
            // What was asked of the agent about it goes with it: an
            // ask still waiting would be answered for nobody.
            let advice = scry_core::advice::AdviceStore::new(&reviewed.git_dir);
            for kind in [
                scry_core::advice::Kind::Opinion,
                scry_core::advice::Kind::Plan,
            ] {
                let _ = advice.forget(&reviewed.key(), kind, &id);
            }
        }
        Ok(())
    }

    pub fn set_comment_done(&self, id: String, done: bool) -> Result<(), ScryError> {
        self.changed_comments()?
            .set_done(&id, done)
            .map_err(|error| failed(format!("The comment could not be kept: {error}")))
    }
}

#[uniffi::export]
impl ChangeSet {
    /// Whether noise rules can be kept for this change: it is read from
    /// a repository.
    pub fn keeps_noise_rules(&self) -> bool {
        self.rules().is_some()
    }

    /// The user's rules for this repository, each with how many files of
    /// the last list it names.
    pub fn noise_rules(&self) -> Vec<NoiseRule> {
        let Some(rules) = self.rules() else {
            return Vec::new();
        };
        let listed = self.lock();
        rules
            .patterns()
            .iter()
            .map(|pattern| NoiseRule {
                pattern: pattern.clone(),
                files: listed
                    .iter()
                    .filter(|listed| noise::matches(pattern, &listed.file.path))
                    .count() as u32,
            })
            .collect()
    }

    /// The files of the last list `pattern` names, by path.
    pub fn noise_matches(&self, pattern: String) -> Vec<String> {
        self.lock()
            .iter()
            .filter(|listed| {
                !noise::always_read(&listed.file) && noise::matches(&pattern, &listed.file.path)
            })
            .map(|listed| listed.file.path.clone())
            .collect()
    }

    /// The patterns to offer for the file at `path`.
    pub fn noise_proposals(&self, path: String) -> NoiseProposals {
        let proposals = noise::Proposals::of(&path);
        NoiseProposals {
            first: proposals.first().to_string(),
            file: proposals.file,
            folder: proposals.folder,
            kind: proposals.kind.as_ref().map(|(pattern, _)| pattern.clone()),
            extension: proposals.kind.map(|(_, extension)| extension),
        }
    }

    /// Adds a rule for this repository; the next list follows it.
    pub fn add_noise_rule(&self, pattern: String) -> Result<(), ScryError> {
        let Some(mut rules) = self.rules() else {
            return Err(ScryError::Refused {
                message: String::from("Rules need a git repository to be kept in."),
            });
        };
        rules.add(&pattern).map_err(failed)
    }

    pub fn remove_noise_rule(&self, pattern: String) -> Result<(), ScryError> {
        let Some(mut rules) = self.rules() else {
            return Ok(());
        };
        rules.remove(&pattern).map_err(failed)
    }
}

#[uniffi::export]
impl ChangeSet {
    /// The sizes and the last commit of the file at `index` of the last
    /// list: slower than the list, so asked for the open file only.
    pub fn file_facts(&self, index: u32) -> FileFacts {
        let Some(file) = self
            .lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
        else {
            return FileFacts::default();
        };
        let Source::Repository {
            git, root, scope, ..
        } = &self.source
        else {
            return FileFacts::default();
        };
        if file.submodule || file.state == diff::FileState::Conflicted {
            return FileFacts::default();
        }
        let (old_size, new_size) = diff::sizes(git, root, &scope.comparison, &file);
        // Where the file is to be found in a commit: a file renamed and
        // not committed still has its old name there, and a file a
        // commit deleted is in the older one.
        let deleted = file.state == diff::FileState::Deleted;
        let (from, path) = match &scope.comparison {
            Comparison::Commits { old, .. } if deleted => (Some(old.as_str()), &file.path),
            Comparison::Commits { new, .. } => (Some(new.as_str()), &file.path),
            _ => (None, file.old_path.as_ref().unwrap_or(&file.path)),
        };
        let last_commit = history::commits(git, from, path, 0, 1)
            .ok()
            .and_then(|page| page.points.into_iter().next())
            .map(|point| LastCommit {
                short_id: point.short_id().to_string(),
                id: point.id,
                subject: point.subject,
                author: point.author,
                time: point.time,
            });
        FileFacts {
            old_size,
            new_size,
            last_commit,
        }
    }

    /// The blame of the new side of the file at `index` of the last
    /// list, not read yet. Refused where there is nothing to blame: no
    /// repository (`git difftool`), or a file with no new side.
    pub fn blame(&self, index: u32) -> Result<Arc<FileBlame>, ScryError> {
        let nothing = || ScryError::Refused {
            message: String::from("There is no history to read for this file."),
        };
        let file = self
            .lock()
            .get(index as usize)
            .map(|listed| listed.file.clone())
            .ok_or_else(nothing)?;
        if file.state == diff::FileState::Deleted {
            return Err(nothing());
        }
        let (git, target, path) = self.side(&file).ok_or_else(nothing)?;
        Ok(FileBlame::new(git.clone(), target, path))
    }
}

impl ChangeSet {
    /// One file at a point of its history, read as `sides` says.
    pub(crate) fn point(
        git: GitCli,
        root: PathBuf,
        sides: Option<history::Sides>,
        moving: Option<Moving>,
        header: ChangesHeader,
    ) -> Arc<ChangeSet> {
        Arc::new(ChangeSet {
            source: Source::Point {
                git,
                root,
                sides: Mutex::new(sides),
                moving: moving.map(Box::new),
                header,
            },
            files: Mutex::new(Vec::new()),
            explained: Mutex::new(None),
            git_dir: OnceLock::new(),
        })
    }

    /// The diff of `file`, a file of the last list.
    fn read(&self, file: &diff::ChangedFile, marks: Marks) -> Result<diff::FileDiff, ScryError> {
        match &self.source {
            Source::Repository {
                git, root, scope, ..
            } => diff::file_diff(git, root, &scope.comparison, file, marks),
            Source::Files { git, old, new, .. } => diff::plain_files(git, old, new, marks),
            Source::Folders { git, old, new } => diff::folder_file_diff(git, old, new, file, marks),
            Source::Point {
                git, root, sides, ..
            } => match unpoisoned(sides).clone() {
                Some(sides) => history::sides_diff(git, root, &sides, file, marks),
                None => {
                    return Err(ScryError::Refused {
                        message: String::from("This file is no longer in the list."),
                    });
                }
            },
        }
        .map_err(diff_error)
    }

    /// The version of `file` whose lines the window numbers, blames and
    /// lets the user select, with its path there: the new side, or the
    /// old one of a deleted file. `None` without a repository.
    fn side(&self, file: &diff::ChangedFile) -> Option<(&GitCli, Target, String)> {
        let deleted = file.state == diff::FileState::Deleted;
        let of = |comparison: &Comparison| match (deleted, comparison) {
            (false, comparison) => Target::of(comparison),
            (true, Comparison::WorkingCopy { base } | Comparison::Staged { base }) => {
                Target::Commit(base.clone())
            }
            (true, Comparison::Unstaged) => Target::Index,
            (true, Comparison::Commits { old, .. }) => Target::Commit(old.clone()),
        };
        let path = match (deleted, &file.old_path) {
            (true, Some(old_path)) => old_path.clone(),
            _ => file.path.clone(),
        };
        match &self.source {
            Source::Repository { git, scope, .. } => Some((git, of(&scope.comparison), path)),
            Source::Point { git, sides, .. } => match unpoisoned(sides).clone()? {
                history::Sides::Compared { comparison, .. } => Some((git, of(&comparison), path)),
                history::Sides::Blobs {
                    new: None,
                    new_path,
                    ..
                } => Some((git, Target::WorkingCopy, new_path.clone())),
                history::Sides::Blobs {
                    new: Some(blob),
                    new_path,
                    ..
                } => {
                    // `commit:path`: the commit is what comes before the
                    // path.
                    let commit = blob
                        .strip_suffix(new_path.as_str())
                        .and_then(|commit| commit.strip_suffix(':'))?;
                    Some((git, Target::Commit(commit.to_string()), new_path.clone()))
                }
            },
            _ => None,
        }
    }

    /// What Explain on lines needs of the file at `index` of the last
    /// list; `None` where lines cannot be asked about: no repository
    /// (`git difftool`), or a file with no text to show.
    pub(crate) fn asked(&self, index: u32) -> Option<Asked> {
        let listed = self.lock().get(index as usize).cloned()?;
        let file = &listed.file;
        let (git, target, path) = self.side(file)?;
        let git_dir = self
            .git_dir
            .get_or_init(|| match &self.source {
                Source::Repository { git_dir, .. } if !git_dir.as_os_str().is_empty() => {
                    Some(git_dir.clone())
                }
                _ => scry_core::asks::git_dir(git).ok(),
            })
            .clone()?;
        let mut cached = self
            .explained
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let read = match cached.as_ref() {
            Some((cached_path, id, read)) if *cached_path == file.path && *id == listed.id => {
                read.clone()
            }
            _ => {
                let diff::FileDiff::Text(read) = self.read(file, Marks::Auto).ok()? else {
                    return None;
                };
                let read = Arc::new(read);
                *cached = Some((file.path.clone(), listed.id.clone(), read.clone()));
                read
            }
        };
        Some(Asked {
            store: LineStore::new(&git_dir),
            git_dir,
            path,
            target,
            old_side: file.state == diff::FileState::Deleted,
            what: self.header().sentence,
            diff: read,
        })
    }

    /// This change's "Viewed" marks, read again; `None` without a
    /// repository.
    fn marks(&self) -> Option<Viewed> {
        match &self.source {
            Source::Repository { git_dir, scope, .. } if !git_dir.as_os_str().is_empty() => {
                Some(Viewed::load(git_dir, &scope.key))
            }
            _ => None,
        }
    }

    /// The user's noise rules for this repository, read again; `None`
    /// without a repository to keep them in.
    fn rules(&self) -> Option<noise::Rules> {
        match &self.source {
            Source::Repository { git_dir, .. } if !git_dir.as_os_str().is_empty() => {
                Some(noise::Rules::load(git_dir))
            }
            _ => None,
        }
    }

    fn lock(&self) -> MutexGuard<'_, Vec<Listed>> {
        // The list is replaced whole: a panic elsewhere leaves it usable.
        self.files
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }
}

/// A lock on a value that is replaced whole: a panic elsewhere leaves it
/// usable.
fn unpoisoned<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn changed_file(index: usize, listed: &Listed, state: viewed::State) -> ChangesFile {
    ChangesFile {
        content_id: format!("{}>{}", listed.id.old, listed.id.new),
        viewed: match state {
            viewed::State::NotViewed => ViewedState::NotViewed,
            viewed::State::Viewed => ViewedState::Viewed,
            viewed::State::ChangedSince => ViewedState::ChangedSince,
        },
        noise: listed.noise.as_ref().map(|noise| FileNoise {
            category: match noise.category {
                noise::Category::Lock => NoiseCategory::Lock,
                noise::Category::Generated => NoiseCategory::Generated,
                noise::Category::Vendored => NoiseCategory::Vendored,
                noise::Category::TestData => NoiseCategory::TestData,
                noise::Category::Unchanged => NoiseCategory::Unchanged,
                noise::Category::Binary => NoiseCategory::Binary,
                noise::Category::Rule => NoiseCategory::Rule,
            },
            reason: noise.reason.clone(),
        }),
        ..listed_file(index, &listed.file)
    }
}

/// A file as a list shows it, outside a change: with no "Viewed" mark
/// and no content id.
pub(crate) fn listed_file(index: usize, file: &diff::ChangedFile) -> ChangesFile {
    ChangesFile {
        content_id: String::new(),
        viewed: ViewedState::NotViewed,
        noise: None,
        index: index as u32,
        path: file.path.clone(),
        old_path: file.old_path.clone(),
        name: file.name.clone(),
        directory: file.directory.clone(),
        state: match file.state {
            diff::FileState::Added => ChangeState::Added,
            diff::FileState::Modified => ChangeState::Modified,
            diff::FileState::Deleted => ChangeState::Deleted,
            diff::FileState::Renamed => ChangeState::Renamed,
            diff::FileState::Untracked => ChangeState::Untracked,
            diff::FileState::TypeChanged => ChangeState::TypeChanged,
            diff::FileState::Conflicted => ChangeState::Conflicted,
        },
        binary: file.binary,
        submodule: file.submodule,
        added: file.added.map(|count| count as u32),
        removed: file.removed.map(|count| count as u32),
        group: file.group.map(|group| match group {
            diff::Group::Staged => ChangeGroup::Staged,
            diff::Group::NotStaged => ChangeGroup::NotStaged,
            diff::Group::Untracked => ChangeGroup::Untracked,
        }),
        partly_staged: file.partly_staged,
    }
}

fn ranges(words: Vec<std::ops::Range<usize>>) -> Vec<ByteRange> {
    words
        .into_iter()
        .map(|range| ByteRange {
            start: range.start as u32,
            end: range.end as u32,
        })
        .collect()
}

fn number(number: Option<usize>) -> Option<u32> {
    number.map(|number| number as u32)
}

fn file_diff(read: diff::FileDiff, path: &Path) -> FileDiffInfo {
    let text = match read {
        diff::FileDiff::Text(text) => text,
        diff::FileDiff::Binary { old_size, new_size } => {
            return FileDiffInfo::Binary { old_size, new_size };
        }
        diff::FileDiff::Submodule => return FileDiffInfo::Submodule,
        diff::FileDiff::Conflicted => return FileDiffInfo::Conflicted,
    };
    let (added, removed) = text.counts();
    let shown = text.shown(path);
    let lines = |lines: Vec<diff::ShownLine>| -> Vec<DiffLine> {
        lines
            .into_iter()
            .map(|line| DiffLine {
                text: line.text,
                columns: line.columns as u32,
                spans: line.spans.into_iter().map(span).collect(),
            })
            .collect()
    };
    FileDiffInfo::Text {
        diff: TextDiffInfo {
            old_lines: lines(shown.old_lines),
            new_lines: lines(shown.new_lines),
            rows: shown
                .rows
                .into_iter()
                .map(|row| DiffRow {
                    kind: match row.kind {
                        diff::RowKind::Unchanged => DiffRowKind::Unchanged,
                        diff::RowKind::Added => DiffRowKind::Added,
                        diff::RowKind::Removed => DiffRowKind::Removed,
                        diff::RowKind::Changed => DiffRowKind::Changed,
                    },
                    old: number(row.old),
                    new: number(row.new),
                    old_words: ranges(row.old_words),
                    new_words: ranges(row.new_words),
                })
                .collect(),
            unified: shown
                .unified
                .into_iter()
                .map(|line| UnifiedDiffLine {
                    kind: match line.kind {
                        diff::LineKind::Unchanged => UnifiedKind::Unchanged,
                        diff::LineKind::Added => UnifiedKind::Added,
                        diff::LineKind::Removed => UnifiedKind::Removed,
                    },
                    old: number(line.old),
                    new: number(line.new),
                    words: ranges(line.words),
                })
                .collect(),
            changes: shown
                .changes
                .into_iter()
                .map(|change| DiffChange {
                    first_row: change.first_row as u32,
                    row_count: change.row_count as u32,
                    first_line: change.first_line as u32,
                    added: change.added as u32,
                    removed: change.removed as u32,
                })
                .collect(),
            longest_line: shown.longest_line as u32,
            added: added as u32,
            removed: removed as u32,
            old_missing_final_newline: text.old_missing_final_newline,
            new_missing_final_newline: text.new_missing_final_newline,
            large: text.marks_skipped,
            language: Language::from_path(path).map(|language| language.name().to_string()),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use std::process::Command;

    /// A repository with one commit, in a folder of its own.
    fn repository(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, content) in files {
            fs::write(dir.path().join(path), content).unwrap();
        }
        for args in [
            &["init", "--quiet", "--initial-branch=main"][..],
            &["add", "."],
            &[
                "-c",
                "user.name=Scry Test",
                "-c",
                "user.email=test@example.com",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "--quiet",
                "-m",
                "base",
            ],
        ] {
            let status = Command::new("git")
                .current_dir(dir.path())
                .args(args)
                .status();
            assert!(status.unwrap().success(), "git {args:?}");
        }
        dir
    }

    /// A change's noise comes with its reason; a rule added for the
    /// repository names more of it at the next list, and is kept under
    /// the git folder.
    #[test]
    fn a_change_set_tells_noise_and_keeps_the_user_s_rules() {
        let dir = repository(&[("a.rs", "fn main() {}\n")]);
        fs::write(dir.path().join("a.rs"), "fn main() { run() }\n").unwrap();
        fs::write(dir.path().join("Cargo.lock"), "version = 4\n").unwrap();
        fs::write(dir.path().join("NOTES.md"), "# Notes\n").unwrap();

        let path = dir.path().display().to_string();
        let changes = ChangeSet::open(path, false, None, Vec::new()).unwrap();
        let noise = |files: &[ChangesFile], path: &str| {
            files
                .iter()
                .find(|file| file.path == path)
                .and_then(|file| file.noise.clone())
        };
        let files = changes.files().unwrap();
        assert_eq!(
            noise(&files, "Cargo.lock"),
            Some(FileNoise {
                category: NoiseCategory::Lock,
                reason: String::from("lock file: known name"),
            })
        );
        assert_eq!(noise(&files, "a.rs"), None);
        assert_eq!(noise(&files, "NOTES.md"), None);
        assert!(changes.keeps_noise_rules());
        assert!(changes.noise_rules().is_empty());

        let proposals = changes.noise_proposals(String::from("NOTES.md"));
        assert_eq!(proposals.first, "/NOTES.md");
        assert_eq!(proposals.extension.as_deref(), Some(".md"));
        let kind = proposals.kind.unwrap();
        assert_eq!(kind, "*.md");
        assert_eq!(changes.noise_matches(kind.clone()), ["NOTES.md"]);

        changes.add_noise_rule(kind).unwrap();
        let files = changes.files().unwrap();
        assert_eq!(
            noise(&files, "NOTES.md").map(|noise| noise.reason),
            Some(String::from("your rule: *.md"))
        );
        assert_eq!(
            changes.noise_rules(),
            [NoiseRule {
                pattern: String::from("*.md"),
                files: 1
            }]
        );
        assert!(dir.path().join(".git/scry/noise.json").exists());

        changes.remove_noise_rule(String::from("*.md")).unwrap();
        assert_eq!(noise(&changes.files().unwrap(), "NOTES.md"), None);
    }

    /// The window gets, from any folder of the repository, what is
    /// compared in words, the files with their place in the list, and a
    /// file's diff ready to draw in both layouts.
    #[test]
    fn a_change_set_lists_files_and_gives_a_diff_ready_to_draw() {
        let dir = repository(&[("a.rs", "fn main() {\n\tlet a = 1;\n}\n")]);
        fs::write(dir.path().join("a.rs"), "fn main() {\n\tlet a = 2;\n}\n").unwrap();
        fs::write(dir.path().join("new.txt"), "x\n").unwrap();
        fs::create_dir(dir.path().join("sub")).unwrap();

        let path = dir.path().join("sub").display().to_string();
        let changes = ChangeSet::open(path, false, None, Vec::new()).unwrap();
        let header = changes.header();
        assert_eq!(header.sentence, "Not committed, against HEAD");
        assert_eq!(header.branch.as_deref(), Some("main"));
        assert_eq!(
            (header.old_label.as_str(), header.new_label.as_str()),
            ("HEAD", "Working copy")
        );
        assert!(header.grouped && header.live);
        assert!(!header.reduced && !header.single_file);

        let files = changes.files().unwrap();
        let seen: Vec<_> = files
            .iter()
            .map(|file| (file.index, file.path.as_str(), file.state, file.group))
            .collect();
        assert_eq!(
            seen,
            [
                (
                    0,
                    "a.rs",
                    ChangeState::Modified,
                    Some(ChangeGroup::NotStaged)
                ),
                (
                    1,
                    "new.txt",
                    ChangeState::Untracked,
                    Some(ChangeGroup::Untracked)
                ),
            ]
        );
        assert_eq!((files[0].added, files[0].removed), (Some(1), Some(1)));

        let FileDiffInfo::Text { diff } = changes.file_diff(0, false).unwrap() else {
            panic!("not a text diff");
        };
        assert_eq!((diff.added, diff.removed), (1, 1));
        assert_eq!(diff.language.as_deref(), Some("Rust"));
        assert_eq!(diff.new_lines[1].text, "    let a = 2;");
        assert_eq!(diff.rows[1].kind, DiffRowKind::Changed);
        let word = &diff.rows[1].new_words[0];
        assert_eq!(
            &diff.new_lines[1].text[word.start as usize..word.end as usize],
            "2"
        );
        assert!(!diff.new_lines[1].spans.is_empty());
        let kinds: Vec<_> = diff.unified.iter().map(|line| line.kind).collect();
        assert_eq!(
            kinds,
            [
                UnifiedKind::Unchanged,
                UnifiedKind::Removed,
                UnifiedKind::Added,
                UnifiedKind::Unchanged
            ]
        );
        assert_eq!(diff.changes.len(), 1);
        assert_eq!(
            (diff.changes[0].first_row, diff.changes[0].first_line),
            (1, 1)
        );
    }

    /// A file marked viewed stays so until its content changes, then is
    /// "changed since viewed"; the marks live under the git folder, per
    /// scope, and a window on two files has none.
    #[test]
    fn a_file_says_its_sizes_and_its_last_commit() {
        let dir = repository(&[("a.rs", "one\n")]);
        fs::write(dir.path().join("a.rs"), "one\ntwo\n").unwrap();
        fs::write(dir.path().join("new.rs"), "x\n").unwrap();
        let changes =
            ChangeSet::open(dir.path().display().to_string(), false, None, Vec::new()).unwrap();
        let files = changes.files().unwrap();
        let index = |name: &str| files.iter().find(|file| file.path == name).unwrap().index;

        let facts = changes.file_facts(index("a.rs"));
        assert_eq!((facts.old_size, facts.new_size), (Some(4), Some(8)));
        let commit = facts.last_commit.unwrap();
        assert_eq!(commit.short_id.len(), 7);
        assert!(commit.id.starts_with(&commit.short_id) && commit.time > 0);

        // A file no commit holds has a size and no commit.
        let facts = changes.file_facts(index("new.rs"));
        assert_eq!((facts.old_size, facts.new_size), (None, Some(2)));
        assert_eq!(facts.last_commit, None);
        assert_eq!(changes.file_facts(99), FileFacts::default());
    }

    #[test]
    fn a_file_is_marked_viewed_until_it_changes() {
        let dir = repository(&[("a.rs", "one\n"), ("b.rs", "one\n")]);
        fs::write(dir.path().join("a.rs"), "two\n").unwrap();
        fs::write(dir.path().join("b.rs"), "two\n").unwrap();
        let path = dir.path().display().to_string();
        let changes = ChangeSet::open(path.clone(), false, None, Vec::new()).unwrap();
        assert!(changes.header().git_dir.ends_with(".git"));
        let files = changes.files().unwrap();
        assert_eq!(files[0].viewed, ViewedState::NotViewed);

        changes.set_viewed(0, true).unwrap();
        let viewed = changes.files().unwrap();
        assert_eq!(viewed[0].viewed, ViewedState::Viewed);
        assert_eq!(viewed[1].viewed, ViewedState::NotViewed);
        assert_eq!(viewed[0].content_id, files[0].content_id);
        assert!(dir.path().join(".git/scry/viewed.json").is_file());
        // Nothing is written to the working folder.
        assert_eq!(viewed.len(), 2);

        // Another window on the same change reads the mark; another
        // scope does not.
        let other = ChangeSet::open(path.clone(), false, None, Vec::new()).unwrap();
        assert_eq!(other.files().unwrap()[0].viewed, ViewedState::Viewed);
        let against = ChangeSet::open(path, false, Some(String::from("HEAD")), Vec::new()).unwrap();
        assert_eq!(against.files().unwrap()[0].viewed, ViewedState::NotViewed);

        fs::write(dir.path().join("a.rs"), "three\n").unwrap();
        let changed = changes.files().unwrap();
        assert_eq!(changed[0].viewed, ViewedState::ChangedSince);
        assert_ne!(changed[0].content_id, files[0].content_id);
        changes.set_viewed(0, true).unwrap();
        assert_eq!(changes.files().unwrap()[0].viewed, ViewedState::Viewed);
        changes.set_viewed(0, false).unwrap();
        assert_eq!(changes.files().unwrap()[0].viewed, ViewedState::NotViewed);
        assert!(matches!(
            changes.set_viewed(9, true),
            Err(ScryError::Refused { .. })
        ));

        let two = ChangeSet::open_difftool(
            dir.path().join("a.rs").display().to_string(),
            dir.path().join("b.rs").display().to_string(),
            String::new(),
        );
        two.files().unwrap();
        assert!(two.header().git_dir.is_empty());
        assert!(matches!(
            two.set_viewed(0, true),
            Err(ScryError::Refused { .. })
        ));
    }

    /// A range has no groups and cannot change under the window; a file
    /// asked by an index the list no longer has and `--staged` with a
    /// range are refused with a sentence to show.
    #[test]
    fn a_change_set_refuses_what_it_cannot_read() {
        let dir = repository(&[("a.txt", "one\n")]);
        let path = dir.path().display().to_string();
        let range = ChangeSet::open(
            path.clone(),
            false,
            Some(String::from("HEAD..HEAD")),
            Vec::new(),
        )
        .unwrap();
        let header = range.header();
        assert!(!header.grouped && !header.live);
        assert_eq!(header.sentence, "HEAD, against HEAD");
        assert!(range.files().unwrap().is_empty());
        assert!(matches!(
            range.file_diff(0, false),
            Err(ScryError::Refused { .. })
        ));

        let staged = ChangeSet::open(path, true, Some(String::from("a..b")), Vec::new());
        match staged {
            Err(ScryError::Refused { message }) => {
                assert_eq!(message, "--staged takes one commit, not a range");
            }
            _ => panic!("--staged with a range was accepted"),
        }
    }

    /// `git difftool` gives two files: the window gets one file under the
    /// name git gave, compared by the two paths as they came, with no
    /// repository behind it. With `--dir-diff` it gives two folders, and
    /// the files that differ are listed.
    #[test]
    fn a_difftool_change_set_reads_two_files_or_two_folders() {
        let dir = tempfile::tempdir().unwrap();
        let path = |name: &str| dir.path().join(name).display().to_string();
        fs::write(dir.path().join("old.rs"), "let a = 1;\n").unwrap();
        fs::write(dir.path().join("new.rs"), "let a = 2;\nlet b = 3;\n").unwrap();

        let files =
            ChangeSet::open_difftool(path("old.rs"), path("new.rs"), String::from("src/a.rs"));
        let header = files.header();
        assert!(header.reduced && header.single_file && !header.live && !header.grouped);
        assert_eq!(header.title, "src/a.rs");
        assert_eq!(header.repository, "a.rs");
        assert_eq!(header.old_label, path("old.rs"));
        let list = files.files().unwrap();
        assert_eq!(list.len(), 1);
        assert_eq!(
            (list[0].name.as_str(), list[0].directory.as_str()),
            ("a.rs", "src/")
        );
        assert_eq!((list[0].added, list[0].removed), (Some(2), Some(1)));
        let FileDiffInfo::Text { diff } = files.file_diff(0, false).unwrap() else {
            panic!("not a text diff");
        };
        // Coloured by the name git gave, not by the temporary file's.
        assert_eq!(diff.language.as_deref(), Some("Rust"));
        assert_eq!((diff.added, diff.removed), (2, 1));

        // Without a name, the new file's own.
        let unnamed = ChangeSet::open_difftool(path("old.rs"), path("new.rs"), String::new());
        assert_eq!(unnamed.header().title, "new.rs");

        for folder in ["left", "right"] {
            fs::create_dir(dir.path().join(folder)).unwrap();
        }
        fs::write(dir.path().join("left/a.txt"), "one\n").unwrap();
        fs::write(dir.path().join("right/a.txt"), "two\n").unwrap();
        fs::write(dir.path().join("right/b.txt"), "new\n").unwrap();
        let folders = ChangeSet::open_difftool(path("left"), path("right"), String::new());
        let header = folders.header();
        assert!(header.reduced && !header.single_file);
        assert_eq!(
            (header.old_label.as_str(), header.new_label.as_str()),
            ("Before", "After")
        );
        let list = folders.files().unwrap();
        let seen: Vec<_> = list
            .iter()
            .map(|file| (file.path.as_str(), file.state))
            .collect();
        assert_eq!(
            seen,
            [
                ("a.txt", ChangeState::Modified),
                ("b.txt", ChangeState::Added)
            ]
        );
        assert!(matches!(
            folders.file_diff(1, false).unwrap(),
            FileDiffInfo::Text { .. }
        ));
    }

    /// The list of recent repositories says what waits in each: files
    /// not committed, a merge that stopped on conflicts, nothing; and a
    /// folder that is gone, or is not a repository, is told apart.
    #[test]
    fn a_repository_says_what_waits_in_it() {
        let dir = repository(&[("a.txt", "base\n")]);
        let path = dir.path().display().to_string();
        assert_eq!(repository_waiting(path.clone()), RepositoryWaiting::Nothing);

        fs::write(dir.path().join("a.txt"), "changed\n").unwrap();
        fs::write(dir.path().join("new.txt"), "x\n").unwrap();
        assert_eq!(
            repository_waiting(path.clone()),
            RepositoryWaiting::NotCommitted { files: 2 }
        );

        let git = |args: &[&str]| {
            Command::new("git")
                .current_dir(dir.path())
                .args([
                    "-c",
                    "user.name=Scry Test",
                    "-c",
                    "user.email=test@example.com",
                ])
                .args(["-c", "commit.gpgsign=false"])
                .args(args)
                .output()
                .unwrap()
                .status
                .success()
        };
        fs::remove_file(dir.path().join("new.txt")).unwrap();
        assert!(git(&["switch", "--quiet", "-c", "feature"]));
        assert!(git(&["commit", "--quiet", "-am", "feature"]));
        assert!(git(&["switch", "--quiet", "main"]));
        fs::write(dir.path().join("a.txt"), "main\n").unwrap();
        assert!(git(&["commit", "--quiet", "-am", "main"]));
        assert!(!git(&["merge", "--quiet", "feature"]));
        match repository_waiting(path) {
            RepositoryWaiting::Resolving {
                headline,
                unresolved,
            } => {
                assert_eq!(unresolved, 1);
                assert!(headline.contains("feature"), "{headline}");
            }
            other => panic!("{other:?}"),
        }

        let gone = dir.path().join("no-such-folder").display().to_string();
        assert_eq!(repository_waiting(gone), RepositoryWaiting::Missing);
    }
}
