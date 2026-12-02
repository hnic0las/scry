//! One file's history for the Changes window: its points, and the file
//! at each one as a `ChangeSet` of a single file (`scry_core::history`
//! does the reading).

use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use scry_core::git::{Git, GitCli, GitError};
use scry_core::history::{self, Order, Pin, Point, PointKind};
use scry_core::overview;

use crate::ScryError;
use crate::changes::{ChangeSet, ChangesFile, ChangesHeader, Moving, listed_file};

/// What the history is of.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryHeader {
    /// The repository folder's name.
    pub repository: String,
    pub root: String,
    /// The file's path from the repository's root, as it was asked.
    pub path: String,
    pub name: String,
    /// The user's name in git, to say "You" for their commits; empty
    /// when it is not set.
    pub me: String,
    /// The history has what is not committed before its commits: it
    /// changes with the working copy, the index and HEAD.
    pub from_head: bool,
    /// The repository's git folder, to watch; empty when unknown.
    pub git_dir: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryPointKind {
    NotCommitted,
    Staged,
    Commit,
}

/// A point of the history, newest first.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryPoint {
    /// Its place in the list as read.
    pub index: u32,
    /// What names it whatever the list holds: what `point_changes`,
    /// `pinned_counts`, `commit_details` and a pin take. The list is
    /// read again as the repository changes, and places move.
    pub key: String,
    pub kind: HistoryPointKind,
    /// The commit's id; empty off a commit.
    pub id: String,
    pub short_id: String,
    pub subject: String,
    pub author: String,
    /// When the commit was written, in seconds since 1970.
    pub time: i64,
    /// The file's path at this point.
    pub path: String,
    /// The path before, when this point renamed the file.
    pub old_path: Option<String>,
    /// Lines this point added and removed; `None` when not counted.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// The commit is HEAD.
    pub head: bool,
}

/// The points loaded so far, and whether older commits are left.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct HistoryList {
    pub points: Vec<HistoryPoint>,
    pub more: bool,
}

/// The side held still in "Against a pin".
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum HistoryPin {
    WorkingCopy,
    /// A commit of the list, by its key.
    Point {
        key: String,
    },
}

/// What differs between a point and the pin.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Record)]
pub struct PointCounts {
    /// `None` when not counted: a binary file.
    pub added: Option<u32>,
    pub removed: Option<u32>,
    /// Nothing differs, or the point is the pin.
    pub same: bool,
}

/// The commit of a point, for the inspector.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct CommitDetails {
    pub id: String,
    pub subject: String,
    /// The message after its subject; empty without one.
    pub body: String,
    pub author: String,
    /// When the commit was written, in seconds since 1970.
    pub time: i64,
    /// Its parents' short ids, the first one first.
    pub parents: Vec<String>,
    /// The files it changed, against its first parent.
    pub files: Vec<ChangesFile>,
}

/// A pin, with the commit it names when it names one.
type Pinned = (Pin, Option<Point>);

struct Loaded {
    points: Vec<Point>,
    /// The name the commits are followed from.
    followed: String,
    /// How many of the points are commits.
    commits: usize,
    more: bool,
}

/// The history of one file of a repository.
#[derive(uniffi::Object)]
pub struct FileHistory {
    git: GitCli,
    root: PathBuf,
    path: String,
    /// The commit to go back from; `None` for HEAD and what is not
    /// committed.
    from: Option<String>,
    loaded: Mutex<Loaded>,
}

#[uniffi::export]
impl FileHistory {
    /// The history of the file at `file` (from the repository's root) in
    /// the repository holding `path`, going back from the commit `from`,
    /// or from what is not committed without one.
    #[uniffi::constructor]
    pub fn open(
        path: String,
        file: String,
        from: Option<String>,
    ) -> Result<Arc<FileHistory>, ScryError> {
        let probe = GitCli::discover(PathBuf::from(&path));
        let root = overview::root(&probe).map_err(|error| match error {
            GitError::Spawn(_) => ScryError::from(error),
            _ => ScryError::NotARepository {
                message: format!("{path} is not in a git repository."),
            },
        })?;
        Ok(Arc::new(FileHistory {
            git: GitCli::discover(root.clone()),
            root,
            loaded: Mutex::new(Loaded {
                points: Vec::new(),
                followed: file.clone(),
                commits: 0,
                more: false,
            }),
            path: file,
            from,
        }))
    }

    pub fn header(&self) -> HistoryHeader {
        let name = |path: &std::path::Path| {
            path.file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default()
        };
        HistoryHeader {
            repository: name(&self.root),
            root: self.root.display().to_string(),
            name: name(std::path::Path::new(&self.path)),
            path: self.path.clone(),
            me: self
                .git
                .run(&["config", "user.name"])
                .map(|name| name.trim().to_string())
                .unwrap_or_default(),
            from_head: self.from.is_none(),
            git_dir: scry_core::asks::git_dir(&self.git)
                .map(|dir| dir.display().to_string())
                .unwrap_or_default(),
        }
    }

    /// Reads the history from its newest point: what is not committed,
    /// then the first page of commits.
    pub fn start(&self) -> Result<HistoryList, ScryError> {
        self.read(history::PAGE, None)
    }

    /// Reads the history again after the repository changed, with as
    /// many commits as were loaded: the point on screen stays in the
    /// list.
    pub fn refresh(&self) -> Result<HistoryList, ScryError> {
        let (commits, oldest) = {
            let loaded = self.lock();
            let oldest = loaded.points.last().filter(|_| loaded.more);
            (loaded.commits, oldest.map(|point| point.id.clone()))
        };
        // New commits push the loaded ones down: a page more finds the
        // oldest one again.
        self.read(commits + history::PAGE, oldest.as_deref())
    }

    /// Adds the next page of older commits to the list.
    pub fn load_older(&self) -> Result<HistoryList, ScryError> {
        let (followed, skip) = {
            let loaded = self.lock();
            if !loaded.more {
                return Ok(list(&loaded));
            }
            (loaded.followed.clone(), loaded.commits)
        };
        let page = history::commits(
            &self.git,
            self.from.as_deref(),
            &followed,
            skip,
            history::PAGE,
        )?;
        let mut loaded = self.lock();
        // Another call may have added the same page meanwhile.
        if loaded.commits == skip {
            loaded.commits += page.points.len();
            loaded.points.extend(page.points);
            loaded.more = page.more;
        }
        Ok(list(&loaded))
    }

    /// How many commits touched the file, under all its names. Walks the
    /// whole history: call it off the main thread.
    pub fn count(&self) -> Result<u32, ScryError> {
        let followed = self.lock().followed.clone();
        Ok(history::count(&self.git, self.from.as_deref(), &followed)? as u32)
    }

    /// The file at the point `key` of the list, as a change of one
    /// file: against the point before it, or with `pin` against the
    /// pinned side.
    pub fn point_changes(
        &self,
        key: String,
        pin: Option<HistoryPin>,
    ) -> Result<Arc<ChangeSet>, ScryError> {
        let (point, pinned, order) = self.asked(&key, pin)?;
        let sides = history::sides(
            &self.git,
            &self.root,
            &point,
            pinned.as_ref().map(|pin| &pin.0),
            order,
        )?;
        let (old_label, new_label, sentence) = labels(&point, pinned.as_ref(), order);
        let header = self.header();
        let pin = pinned.as_ref().map(|pin| pin.0.clone());
        // A commit against a commit never changes; the rest is read
        // again with the list.
        let moving = (point.kind != PointKind::Commit
            || matches!(pin, Some(Pin::WorkingCopy { .. })))
        .then(|| Moving {
            point: point.clone(),
            pin,
            order,
        });
        Ok(ChangeSet::point(
            self.git.clone(),
            self.root.clone(),
            sides,
            moving,
            ChangesHeader {
                repository: header.repository,
                root: header.root,
                title: format!("History of {}", header.name),
                detail: sentence.clone(),
                sentence: format!("History of {} · {sentence}", header.name),
                branch: None,
                old_label,
                new_label,
                grouped: false,
                live: false,
                reduced: false,
                single_file: true,
                git_dir: String::new(),
                has_history: false,
                history_from: None,
                old_note: String::new(),
                new_note: String::new(),
                review: false,
            },
        ))
    }

    /// The commit of the point `index`, with its whole message and the
    /// files it changed; `None` for a point that is not a commit.
    pub fn commit_details(&self, key: String) -> Result<Option<CommitDetails>, ScryError> {
        let (point, _, _) = self.asked(&key, None)?;
        if point.kind != PointKind::Commit {
            return Ok(None);
        }
        let Some(commit) = history::commit(&self.git, &point.id)? else {
            return Ok(None);
        };
        let files = history::commit_files(&self.git, &self.root, &commit)?;
        Ok(Some(CommitDetails {
            files: files
                .iter()
                .enumerate()
                .map(|(index, file)| listed_file(index, file))
                .collect(),
            parents: commit
                .parents
                .iter()
                .map(|parent| parent.get(..7).unwrap_or(parent).to_string())
                .collect(),
            id: commit.id,
            subject: commit.subject,
            body: commit.body,
            author: commit.author,
            time: commit.time,
        }))
    }

    /// What differs between the point `index` and `pin`, for the list.
    pub fn pinned_counts(&self, key: String, pin: HistoryPin) -> Result<PointCounts, ScryError> {
        let (point, pinned, order) = self.asked(&key, Some(pin))?;
        let pin = pinned.as_ref().map(|pin| &pin.0);
        let file = history::point_file(&self.git, &self.root, &point, pin, order)?;
        Ok(match file {
            Some((_, file)) => PointCounts {
                added: file.added.map(|count| count as u32),
                removed: file.removed.map(|count| count as u32),
                same: false,
            },
            None => PointCounts {
                added: Some(0),
                removed: Some(0),
                same: true,
            },
        })
    }
}

impl FileHistory {
    /// Reads what is not committed, then the `limit` newest commits, or
    /// fewer: down to the commit `until` when it is among them.
    fn read(&self, limit: usize, until: Option<&str>) -> Result<HistoryList, ScryError> {
        let mut points = match self.from {
            None => history::uncommitted(&self.git, &self.root, &self.path)?,
            Some(_) => Vec::new(),
        };
        let followed = history::committed_path(&points, &self.path);
        let mut page = history::commits(&self.git, self.from.as_deref(), &followed, 0, limit)?;
        if let Some(until) = until
            && let Some(place) = page.points.iter().position(|point| point.id == until)
            && place + 1 < page.points.len()
        {
            page.points.truncate(place + 1);
            page.more = true;
        }
        let commits = page.points.len();
        points.extend(page.points);
        let mut loaded = self.lock();
        *loaded = Loaded {
            points,
            followed,
            commits,
            more: page.more,
        };
        Ok(list(&loaded))
    }

    fn lock(&self) -> MutexGuard<'_, Loaded> {
        // The list is replaced or extended whole: a panic elsewhere
        // leaves it usable.
        self.loaded
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn working_copy(&self) -> Pin {
        Pin::WorkingCopy {
            path: self.path.clone(),
        }
    }

    /// The point named `key`, the pin with the point it names, and
    /// where the point stands relative to it.
    fn asked(
        &self,
        key: &str,
        pin: Option<HistoryPin>,
    ) -> Result<(Point, Option<Pinned>, Order), ScryError> {
        let gone = || ScryError::Refused {
            message: String::from("This point is no longer in the history."),
        };
        let loaded = self.lock();
        let find = |key: &str| {
            loaded
                .points
                .iter()
                .position(|point| point_key(point) == key)
        };
        let index = find(key).ok_or_else(gone)?;
        let point = loaded.points[index].clone();
        let mut order = Order::Older;
        let pinned = match pin {
            None => None,
            Some(HistoryPin::WorkingCopy) => Some((self.working_copy(), None)),
            Some(HistoryPin::Point { key: pinned }) => {
                let pinned = find(&pinned).ok_or_else(gone)?;
                let at = loaded.points[pinned].clone();
                if index < pinned {
                    order = Order::Newer;
                }
                match at.kind {
                    PointKind::NotCommitted => Some((self.working_copy(), None)),
                    PointKind::Staged => {
                        return Err(ScryError::Refused {
                            message: String::from("What is staged cannot be pinned."),
                        });
                    }
                    PointKind::Commit => Some((
                        Pin::Commit {
                            id: at.id.clone(),
                            path: at.path.clone(),
                        },
                        Some(at),
                    )),
                }
            }
        };
        Ok((point, pinned, order))
    }
}

fn list(loaded: &Loaded) -> HistoryList {
    HistoryList {
        points: loaded
            .points
            .iter()
            .enumerate()
            .map(|(index, point)| HistoryPoint {
                index: index as u32,
                key: point_key(point),
                kind: match point.kind {
                    PointKind::NotCommitted => HistoryPointKind::NotCommitted,
                    PointKind::Staged => HistoryPointKind::Staged,
                    PointKind::Commit => HistoryPointKind::Commit,
                },
                id: point.id.clone(),
                short_id: point.short_id().to_string(),
                subject: point.subject.clone(),
                author: point.author.clone(),
                time: point.time,
                path: point.path.clone(),
                old_path: point.old_path.clone(),
                added: point.added.map(|count| count as u32),
                removed: point.removed.map(|count| count as u32),
                head: point.head,
            })
            .collect(),
        more: loaded.more,
    }
}

/// What names a point in the list whatever its place: its commit, or
/// what is not committed, or what is staged.
fn point_key(point: &Point) -> String {
    match point.kind {
        PointKind::NotCommitted => String::from("not-committed"),
        PointKind::Staged => String::from("staged"),
        PointKind::Commit => point.id.clone(),
    }
}

/// How the compare bar names a point: "9f8e7d6 Retry the upload".
fn name(point: &Point) -> String {
    match point.kind {
        PointKind::NotCommitted => String::from("Working copy"),
        PointKind::Staged => String::from("Index"),
        PointKind::Commit if point.head => format!("{} HEAD · {}", point.short_id(), point.subject),
        PointKind::Commit => format!("{} {}", point.short_id(), point.subject),
    }
}

/// The old side's name, the new side's, and what the comparison shows.
fn labels(point: &Point, pin: Option<&Pinned>, order: Order) -> (String, String, String) {
    let Some((pin, at)) = pin else {
        return match point.kind {
            PointKind::NotCommitted => (
                String::from("Index"),
                String::from("Working copy"),
                String::from("what is not staged"),
            ),
            PointKind::Staged => (
                String::from("HEAD"),
                String::from("Index"),
                String::from("what is staged"),
            ),
            PointKind::Commit => (
                match &point.parent {
                    Some(parent) => format!("{} parent", parent.get(..7).unwrap_or(parent)),
                    None => String::from("nothing: the first commit"),
                },
                name(point),
                String::from("what this commit changed"),
            ),
        };
    };
    let pinned = match (pin, at) {
        (Pin::Commit { .. }, Some(at)) => format!("Pinned: {}", name(at)),
        _ => String::from("Pinned: Working copy"),
    };
    // The older side comes first, whatever is pinned.
    let pin_is_new = match pin {
        Pin::WorkingCopy { .. } => true,
        Pin::Commit { .. } => point.kind == PointKind::Commit && order == Order::Older,
    };
    if pin_is_new {
        (
            name(point),
            pinned,
            String::from("everything since this point"),
        )
    } else {
        (
            pinned,
            name(point),
            String::from("everything since the pin"),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::changes::ChangeState;
    use std::fs;

    fn git(dir: &std::path::Path, args: &[&str]) {
        crate::test_repo::git(dir, args);
    }

    /// The inspector gets a point's commit with its message, its parent
    /// and every file it changed; a point that is not a commit has none.
    #[test]
    fn a_point_gives_its_commit_for_the_inspector() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet", "--initial-branch=main"]);
        fs::write(root.join("a.txt"), "one\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "--quiet", "-m", "Start"]);
        fs::write(root.join("a.txt"), "one\ntwo\n").unwrap();
        fs::write(root.join("b.txt"), "b\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "--quiet", "-m", "Add two\n\nAnd a file."]);
        fs::write(root.join("a.txt"), "one\ntwo\nthree\n").unwrap();

        let path = root.display().to_string();
        let history = FileHistory::open(path, String::from("a.txt"), None).unwrap();
        let list = history.start().unwrap();
        let key = |at: usize| list.points[at].key.clone();
        assert_eq!(key(0), "not-committed");
        assert_eq!(key(1), list.points[1].id);
        assert_eq!(history.commit_details(key(0)).unwrap(), None);
        let commit = history.commit_details(key(1)).unwrap().unwrap();
        assert_eq!(commit.id, list.points[1].id);
        assert_eq!(
            (commit.subject.as_str(), commit.body.as_str()),
            ("Add two", "And a file.")
        );
        assert_eq!(commit.author, "Scry Test");
        assert_eq!(commit.time, list.points[1].time);
        assert_eq!(commit.parents, [list.points[2].short_id.clone()]);
        let files: Vec<_> = commit
            .files
            .iter()
            .map(|file| (file.index, file.path.as_str(), file.state, file.added))
            .collect();
        assert_eq!(
            files,
            [
                (0, "a.txt", ChangeState::Modified, Some(1)),
                (1, "b.txt", ChangeState::Added, Some(1)),
            ]
        );
        let first = history.commit_details(key(2)).unwrap().unwrap();
        assert!(first.parents.is_empty() && first.body.is_empty());
        assert_eq!(first.files.len(), 1);
        assert!(history.commit_details(String::from("0000000")).is_err());
    }

    /// The window reads a history again when the repository changes: the
    /// file of a point that is not committed tells that its content
    /// changed, and the list keeps the pages it had.
    #[test]
    fn a_history_read_again_follows_the_repository() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet", "--initial-branch=main"]);
        for number in 0..history::PAGE + 2 {
            fs::write(root.join("a.txt"), format!("{number}\n")).unwrap();
            git(root, &["add", "."]);
            git(root, &["commit", "--quiet", "-m", "Next"]);
        }
        fs::write(root.join("a.txt"), "edited\n").unwrap();

        let path = root.display().to_string();
        let history = FileHistory::open(path, String::from("a.txt"), None).unwrap();
        assert!(history.header().git_dir.ends_with(".git"));
        let first = history.start().unwrap();
        assert!(first.more);
        let oldest = first.points.last().unwrap().id.clone();
        // Read again, the list ends where it ended.
        fs::write(root.join("b.txt"), "b\n").unwrap();
        let again = history.refresh().unwrap();
        assert_eq!(again, first);
        let list = history.load_older().unwrap();
        assert_eq!((list.points.len(), list.more), (history::PAGE + 3, false));
        assert_ne!(list.points.last().unwrap().id, oldest);

        // What is not committed is read again from the same change.
        let changes = history
            .point_changes(String::from("not-committed"), None)
            .unwrap();
        let before = changes.files().unwrap();
        assert_eq!(changes.files().unwrap(), before);
        fs::write(root.join("a.txt"), "edited again\n").unwrap();
        let after = changes.files().unwrap();
        assert_ne!(after[0].content_id, before[0].content_id);
        git(root, &["add", "."]);
        // A commit against its parent has nothing to read again.
        let commit = history
            .point_changes(list.points[1].key.clone(), None)
            .unwrap();
        let committed = commit.files().unwrap();
        assert!(!committed[0].content_id.is_empty());

        git(root, &["commit", "--quiet", "-m", "Edit"]);
        let list = history.refresh().unwrap();
        assert_eq!(list.points.last().unwrap().subject, "Next");
        assert_eq!((list.points.len(), list.more), (history::PAGE + 3, false));
        assert_eq!(list.points[0].subject, "Edit");
        assert!(list.points[0].head);
        assert_eq!(commit.files().unwrap(), committed);
    }

    /// The window gets the points of a file, the file at each one as a
    /// change of one file with both sides named, and the counts against
    /// a pin.
    #[test]
    fn a_history_gives_its_points_and_the_file_at_each() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet", "--initial-branch=main"]);
        fs::write(root.join("a.txt"), "one\ntwo\nthree\nfour\n").unwrap();
        git(root, &["add", "."]);
        git(root, &["commit", "--quiet", "-m", "Start"]);
        fs::write(root.join("a.txt"), "one\ntwo\nthree\nfour\nfive\n").unwrap();
        git(root, &["commit", "--quiet", "-am", "Add five"]);
        fs::write(root.join("a.txt"), "one\ntwo\nthree\nfour\nfive\nsix\n").unwrap();

        let path = root.display().to_string();
        let history = FileHistory::open(path.clone(), String::from("a.txt"), None).unwrap();
        let header = history.header();
        assert_eq!((header.name.as_str(), header.from_head), ("a.txt", true));
        let list = history.start().unwrap();
        assert!(!list.more);
        let seen: Vec<_> = list
            .points
            .iter()
            .map(|point| (point.index, point.kind, point.subject.as_str(), point.head))
            .collect();
        assert_eq!(
            seen,
            [
                (0, HistoryPointKind::NotCommitted, "", false),
                (1, HistoryPointKind::Commit, "Add five", true),
                (2, HistoryPointKind::Commit, "Start", false),
            ]
        );
        assert_eq!(history.count().unwrap(), 2);
        assert_eq!(history.load_older().unwrap().points.len(), 3);

        let key = |at: usize| list.points[at].key.clone();
        // Each change: the commit against its parent.
        let changes = history.point_changes(key(1), None).unwrap();
        let shown = changes.header();
        assert!(shown.single_file && !shown.has_history && !shown.live);
        assert!(shown.old_label.ends_with(" parent"));
        assert!(shown.new_label.ends_with("HEAD · Add five"));
        assert_eq!(
            shown.sentence,
            "History of a.txt · what this commit changed"
        );
        let files = changes.files().unwrap();
        assert_eq!(files.len(), 1);
        assert_eq!((files[0].added, files[0].removed), (Some(1), Some(0)));
        assert!(matches!(
            changes.file_diff(0, false).unwrap(),
            crate::FileDiffInfo::Text { .. }
        ));
        let first = history.point_changes(key(2), None).unwrap().header();
        assert_eq!(first.old_label, "nothing: the first commit");

        // Against the newest commit, pinned: the older side first.
        let pin = HistoryPin::Point { key: key(1) };
        let pinned = history.point_changes(key(2), Some(pin.clone())).unwrap();
        assert!(pinned.header().new_label.starts_with("Pinned: "));
        assert_eq!(pinned.files().unwrap()[0].added, Some(1));
        let newer = history.point_changes(key(0), Some(pin.clone())).unwrap();
        assert!(newer.header().old_label.starts_with("Pinned: "));
        assert_eq!(newer.header().new_label, "Working copy");
        // The pin itself has nothing to show.
        let itself = history.point_changes(key(1), Some(pin.clone())).unwrap();
        assert!(itself.files().unwrap().is_empty());
        assert!(history.pinned_counts(key(1), pin).unwrap().same);
        let counts = history
            .pinned_counts(key(2), HistoryPin::WorkingCopy)
            .unwrap();
        assert_eq!(
            (counts.added, counts.removed, counts.same),
            (Some(2), Some(0), false)
        );
        assert!(history.point_changes(String::from("9"), None).is_err());
        // What is staged is no pin.
        let staged = HistoryPin::Point {
            key: String::from("staged"),
        };
        assert!(history.point_changes(key(1), Some(staged)).is_err());
        // A pinned point that is gone is said so.
        let gone = HistoryPin::Point {
            key: String::from("0000000"),
        };
        assert!(history.pinned_counts(key(1), gone).is_err());

        // From a commit: no point for what is not committed.
        let from = FileHistory::open(
            path.clone(),
            String::from("a.txt"),
            Some(String::from("HEAD~1")),
        );
        let list = from.unwrap().start().unwrap();
        assert_eq!(list.points.len(), 1);
        assert_eq!(list.points[0].subject, "Start");

        // The whole commit.
        let commit = ChangeSet::open_commit(path, list.points[0].id.clone()).unwrap();
        assert!(commit.header().title.starts_with("Commit "));
        assert!(commit.header().history_from.is_some());
        assert_eq!(commit.files().unwrap().len(), 1);
    }

    /// A commit lands while a point is asked for: the point named is
    /// the one shown, not the one now at its place (P2#5).
    #[test]
    fn a_point_is_the_same_after_the_list_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        git(root, &["init", "--quiet", "--initial-branch=main"]);
        for subject in ["Start", "Second"] {
            fs::write(root.join("a.txt"), format!("{subject}\n")).unwrap();
            git(root, &["add", "."]);
            git(root, &["commit", "--quiet", "-m", subject]);
        }
        let path = root.display().to_string();
        let history = FileHistory::open(path, String::from("a.txt"), None).unwrap();
        let list = history.start().unwrap();
        let second = list.points[0].clone();
        assert_eq!(second.subject, "Second");

        fs::write(root.join("a.txt"), "Third\n").unwrap();
        git(root, &["commit", "--quiet", "-am", "Third"]);
        let again = history.refresh().unwrap();
        assert_eq!(again.points[0].subject, "Third");

        let details = history.commit_details(second.key.clone()).unwrap().unwrap();
        assert_eq!(details.subject, "Second");
        let changes = history.point_changes(second.key, None).unwrap();
        assert!(changes.header().new_label.ends_with("Second"));
    }
}
