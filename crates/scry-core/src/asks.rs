//! Asks waiting for an agent, watched from outside the app: `git scry
//! wait` prints each new ask of the repository, and Scry's Claude Code
//! plugin runs it as a monitor, so the user's session answers it (vault
//! spec "Explain through a watching agent").
//!
//! The asks and answers themselves are kept with the review
//! ([`crate::records::Store`]) for conflicts and, for lines selected in
//! the Changes window, outside any operation
//! ([`crate::line_asks::LineStore`]); here is what watching them needs: reading
//! the stop only when they changed, telling a new ask from one already
//! printed, the line printed, and the presence files that tell the app a
//! watcher is there.

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::advice::{self, AdviceStore};
use crate::agent_review::ReviewStore;
use crate::git::{Git, GitError};
use crate::line_asks::LineStore;
use crate::records::{Ask, AskKind, OpenAsk, Store};

/// How often a watcher says it is still there.
pub const BEAT: Duration = Duration::from_secs(10);
/// How long after its last beat a watcher still counts: three beats
/// missed, it is gone (quit, killed, its session closed).
pub const GONE_AFTER: Duration = Duration::from_secs(30);

/// The repository's git folder (each linked worktree has its own).
pub fn git_dir(git: &dyn Git) -> Result<PathBuf, GitError> {
    let dir = git.run(&["rev-parse", "--absolute-git-dir"])?;
    Ok(PathBuf::from(dir.trim_end()))
}

/// The line `git scry wait` prints for an ask, which the plugin's agent
/// reads: `Scry asks: explain src/Large.swift c12`, the path quoted as a
/// JSON string when it holds a space, a quote or a control character.
pub fn line(open: &OpenAsk) -> String {
    let plain = !open.path.is_empty()
        && !open.path.chars().any(|character| {
            character.is_whitespace() || character.is_control() || "\"'\\".contains(character)
        });
    let path = match plain {
        true => open.path.clone(),
        false => serde_json::to_string(&open.path).unwrap_or_default(),
    };
    format!(
        "Scry asks: {} {} {}",
        open.ask.kind.word(),
        path,
        open.ask.conflict
    )
}

/// What a watcher saw of the asks and answers files last time, so it reads
/// the stop (three `git` runs) only when one of them changed.
type Signature = BTreeSet<(PathBuf, Option<SystemTime>, u64)>;

/// One watcher's view of a repository's asks.
pub struct Watch {
    reviews: PathBuf,
    /// The asks about lines of the Changes window.
    lines: LineStore,
    /// The reviews of a branch asked of the agent.
    reviews_asked: ReviewStore,
    /// The opinions and plans asked about comments of a review.
    advice: AdviceStore,
    seen: Option<Signature>,
    /// The asks already printed, by stop folder, file, kind, conflict and
    /// time: the same ask is printed once, an ask made again is printed
    /// again.
    printed: BTreeSet<(PathBuf, String, &'static str, String, u64)>,
    /// The folder of the presence files, and of the claims.
    watchers: PathBuf,
    claims: PathBuf,
    /// This watcher's presence id, when it claims the asks it prints.
    id: Option<String>,
    /// The asks another watcher claimed, with who: taken over when that
    /// watcher is gone.
    deferred: Vec<String>,
}

/// A folder of asks of the agent, besides a merge's: each says what of
/// it waits, in the words `git scry wait` prints.
trait AskSource {
    fn folder(&self) -> &Path;
    /// The asks waiting at `now`, in milliseconds since 1970: one asked
    /// longer ago than the app waits for it is not.
    fn waiting(&self, now: u64) -> Vec<OpenAsk>;
}

/// The ask `id` of `kind`, about `path`, made at `at`.
fn open_ask(path: String, id: String, kind: AskKind, at: u64) -> OpenAsk {
    OpenAsk {
        path,
        ask: Ask {
            conflict: id,
            kind,
            at,
            edited: None,
        },
    }
}

/// A review of a branch: its file is the review's two branches, its id
/// starts with R.
impl AskSource for ReviewStore {
    fn folder(&self) -> &Path {
        ReviewStore::folder(self)
    }

    fn waiting(&self, now: u64) -> Vec<OpenAsk> {
        self.open_asks()
            .into_iter()
            .filter(|(_, ask)| !ask.expired(now))
            .map(|(review, ask)| open_ask(review, ask.id, AskKind::Review, ask.at))
            .collect()
    }
}

/// An opinion or a plan on a comment: its file is the review's two
/// branches, its id starts with O or P.
impl AskSource for AdviceStore {
    fn folder(&self) -> &Path {
        AdviceStore::folder(self)
    }

    fn waiting(&self, now: u64) -> Vec<OpenAsk> {
        self.open_asks()
            .into_iter()
            .filter(|(_, ask)| !ask.expired(now))
            .map(|(review, ask)| {
                let kind = match ask.kind {
                    advice::Kind::Opinion => AskKind::Opinion,
                    advice::Kind::Plan => AskKind::Plan,
                };
                open_ask(review, ask.id, kind, ask.at)
            })
            .collect()
    }
}

/// Lines of the Changes window: an Explain like the others, told apart
/// by its id. They wait as long as they are not answered.
impl AskSource for LineStore {
    fn folder(&self) -> &Path {
        LineStore::folder(self)
    }

    fn waiting(&self, _: u64) -> Vec<OpenAsk> {
        self.open_asks()
            .into_iter()
            .map(|(path, ask)| open_ask(path, ask.id, AskKind::Explain, ask.at))
            .collect()
    }
}

/// How long a claim is kept after its ask is no longer open, and how
/// long one just made may read as empty.
const CLAIM_KEPT: Duration = Duration::from_secs(60);
const CLAIM_BEING_WRITTEN: Duration = Duration::from_secs(5);

impl Watch {
    /// Watches the asks of the repository whose git folder is `git_dir`.
    pub fn new(git_dir: &Path) -> Watch {
        Watch {
            reviews: git_dir.join("scry").join("review"),
            lines: LineStore::new(git_dir),
            reviews_asked: ReviewStore::new(git_dir),
            advice: AdviceStore::new(git_dir),
            seen: None,
            printed: BTreeSet::new(),
            watchers: watchers(git_dir),
            claims: git_dir.join("scry").join("claims"),
            id: None,
            deferred: Vec::new(),
        }
    }

    /// The same watch, which claims each ask before returning it, as the
    /// watcher whose presence id is `id`: with several Claude Code
    /// sessions watching one repository, an ask is returned to one of
    /// them only. An ask claimed by a watcher that is gone is taken over.
    pub fn claiming(mut self, id: &str) -> Watch {
        self.id = Some(id.to_string());
        self
    }

    /// The asks of the stop `git` is at that this watch has not returned
    /// yet, oldest first; the first call returns the ones already waiting.
    pub fn poll(&mut self, git: &dyn Git) -> Result<Vec<OpenAsk>, GitError> {
        self.poll_at(git, SystemTime::now())
    }

    /// The same at `now`. A review, an opinion or a plan asked longer ago
    /// than the app waits for it is not returned: a session opened the
    /// next day does not start on what was asked the day before.
    pub fn poll_at(&mut self, git: &dyn Git, now: SystemTime) -> Result<Vec<OpenAsk>, GitError> {
        let now = now
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_millis() as u64);
        let signature = self.signature();
        // An ask left to a watcher that is gone since is read again.
        let orphaned = self
            .deferred
            .iter()
            .any(|claimer| !alive(&self.watchers, claimer));
        if self.seen.as_ref() == Some(&signature) && !orphaned {
            return Ok(Vec::new());
        }
        // Whether asks were made in `folder`; `None` for the stops'.
        let any_ask = |folder: Option<&Path>| {
            signature.iter().any(|(file, _, _)| {
                let apart = [
                    self.lines.folder(),
                    self.reviews_asked.folder(),
                    self.advice.folder(),
                ];
                let here = match folder {
                    Some(folder) => file.parent() == Some(folder),
                    None => !file.parent().is_some_and(|parent| apart.contains(&parent)),
                };
                here && file
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.starts_with("asks-"))
            })
        };
        let mut open = Vec::new();
        // The stop is read (three `git` runs) only when a conflict was
        // asked about.
        if any_ask(None) {
            let store = Store::open(git)?;
            let folder = store.folder().to_path_buf();
            open.extend(
                store
                    .open_asks()
                    .into_iter()
                    .map(|open| (folder.clone(), open)),
            );
        }
        let sources: [&dyn AskSource; 3] = [&self.reviews_asked, &self.advice, &self.lines];
        for source in sources {
            if any_ask(Some(source.folder())) {
                let folder = source.folder().to_path_buf();
                open.extend(
                    source
                        .waiting(now)
                        .into_iter()
                        .map(|open| (folder.clone(), open)),
                );
            }
        }
        self.seen = Some(signature);
        open.sort_by(|a, b| (a.1.ask.at, &a.1.path).cmp(&(b.1.ask.at, &b.1.path)));
        self.deferred.clear();
        let mut new = Vec::new();
        let mut claimed = BTreeSet::new();
        for (folder, open) in open {
            let key = (
                folder,
                open.path.clone(),
                open.ask.kind.word(),
                open.ask.conflict.clone(),
                open.ask.at,
            );
            let name = claim_name(&key);
            claimed.insert(name.clone());
            if self.printed.contains(&key) || !self.claim(&name) {
                continue;
            }
            self.printed.insert(key);
            new.push(open);
        }
        self.forget_claims(&claimed);
        Ok(new)
    }

    /// Whether the ask whose claim is `name` is this watcher's to return:
    /// always when it does not claim; else when it claims it first, or
    /// after a watcher that is gone.
    fn claim(&mut self, name: &str) -> bool {
        let Some(id) = self.id.clone() else {
            return true;
        };
        let file = self.claims.join(name);
        let make = || -> bool {
            fs::create_dir_all(&self.claims).is_ok()
                && fs::File::options()
                    .write(true)
                    .create_new(true)
                    .open(&file)
                    .and_then(|mut made| io::Write::write_all(&mut made, id.as_bytes()))
                    .is_ok()
        };
        if make() {
            return true;
        }
        let claimer = fs::read_to_string(&file).unwrap_or_default();
        let claimer = claimer.trim();
        if claimer == id {
            return true;
        }
        // A claim just made may not say whose it is yet.
        let young = claimer.is_empty()
            && fs::metadata(&file)
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|made| made.elapsed().is_ok_and(|age| age < CLAIM_BEING_WRITTEN));
        if young || alive(&self.watchers, claimer) {
            self.deferred.push(claimer.to_string());
            return false;
        }
        // Its watcher is gone. Renaming takes the claim from one watcher
        // only, when several see it gone together.
        let taken = self.claims.join(format!("{name}.taken-{id}"));
        if fs::rename(&file, &taken).is_ok() {
            // Another watcher may have taken it and claimed in between:
            // what was renamed is then its live claim, which goes back.
            let held = fs::read_to_string(&taken).unwrap_or_default();
            if held.trim() != claimer {
                let _ = fs::hard_link(&taken, &file);
                let _ = fs::remove_file(&taken);
                self.deferred.push(held.trim().to_string());
                return false;
            }
            let _ = fs::remove_file(&taken);
            if make() {
                return true;
            }
        }
        let claimer = fs::read_to_string(&file).unwrap_or_default();
        self.deferred.push(claimer.trim().to_string());
        false
    }

    /// Removes the claims of asks no longer open, once old enough that
    /// no watcher is about to read the ask they are for.
    fn forget_claims(&self, open: &BTreeSet<String>) {
        if self.id.is_none() {
            return;
        }
        for entry in fs::read_dir(&self.claims).into_iter().flatten().flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let old = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .is_ok_and(|made| made.elapsed().is_ok_and(|age| age > CLAIM_KEPT));
            if old && !open.contains(&name) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Every asks and answers file of every stop and of the lines, with
    /// its modification time and size.
    fn signature(&self) -> Signature {
        let stops = fs::read_dir(&self.reviews)
            .into_iter()
            .flatten()
            .filter_map(|stop| Some(stop.ok()?.path()));
        stops
            .chain([
                self.lines.folder().to_path_buf(),
                self.reviews_asked.folder().to_path_buf(),
                self.advice.folder().to_path_buf(),
            ])
            .filter_map(|folder| fs::read_dir(folder).ok())
            .flatten()
            .filter_map(|entry| {
                let entry = entry.ok()?;
                let name = entry.file_name().into_string().ok()?;
                if !(name.starts_with("asks-") || name.starts_with("answers-")) {
                    return None;
                }
                let metadata = entry.metadata().ok()?;
                Some((entry.path(), metadata.modified().ok(), metadata.len()))
            })
            .collect()
    }
}

/// The name of the claim of one ask: asked again, it is another ask.
fn claim_name(key: &(PathBuf, String, &'static str, String, u64)) -> String {
    let seed = format!(
        "{}\n{}\n{}\n{}\n{}",
        key.0.display(),
        key.1,
        key.2,
        key.3,
        key.4
    );
    format!("{:016x}", crate::diff::fnv(seed.as_bytes()))
}

/// Whether the watcher `id` still runs: its presence file is there and
/// held, or beat lately when the lock cannot be tried.
fn alive(watchers: &Path, id: &str) -> bool {
    if id.is_empty() {
        return false;
    }
    let path = watchers.join(id);
    match held(&path) {
        Some(held) => held,
        None => fs::metadata(&path)
            .and_then(|metadata| metadata.modified())
            .is_ok_and(|beat| beat.elapsed().is_ok_and(|since| since <= GONE_AFTER)),
    }
}

/// The folder of the presence files, one per watcher.
fn watchers(git_dir: &Path) -> PathBuf {
    git_dir.join("scry").join("watchers")
}

/// How long the file of a watcher that stopped beating is kept when its
/// lock cannot be tried; a file still locked is never removed, a watcher
/// waking from sleep being still there.
pub const FORGOTTEN_AFTER: Duration = Duration::from_secs(3600);

/// A watcher's presence file, `<git dir>/scry/watchers/<id>`, which it
/// holds locked while it runs: the system releases the lock when the
/// process ends, even killed with its session, so a watcher gone is seen
/// at once rather than after [`GONE_AFTER`]. Removed when dropped.
pub struct Presence {
    file: fs::File,
    path: PathBuf,
}

impl Presence {
    /// Says the watcher `id` (its process id) is there, now.
    pub fn start(git_dir: &Path, id: &str) -> io::Result<Presence> {
        let folder = watchers(git_dir);
        fs::create_dir_all(&folder)?;
        let path = folder.join(id);
        // Truncated, so the file of an earlier process with the same id
        // reads as new until it is locked.
        let mut file = fs::File::options()
            .write(true)
            .create(true)
            .truncate(true)
            .open(&path)?;
        file.lock()?;
        // When it started, in seconds since 1970, for Settings › Agent.
        let started = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        io::Write::write_all(&mut file, started.to_string().as_bytes())?;
        let presence = Presence { file, path };
        presence.beat()?;
        Ok(presence)
    }

    /// Says the watcher is still there, every [`BEAT`] while it runs.
    /// Removes the files of watchers that ended without removing theirs,
    /// never one a running watcher holds.
    pub fn beat(&self) -> io::Result<()> {
        let now = SystemTime::now();
        self.file.set_modified(now)?;
        let Some(folder) = self.path.parent() else {
            return Ok(());
        };
        for entry in fs::read_dir(folder)?.flatten() {
            let path = entry.path();
            if path == self.path {
                continue;
            }
            let silent = |after: Duration| {
                entry
                    .metadata()
                    .and_then(|metadata| metadata.modified())
                    .is_ok_and(|beat| now.duration_since(beat).is_ok_and(|since| since > after))
            };
            let remove = match held(&path) {
                Some(true) => false,
                Some(false) => silent(GONE_AFTER),
                None => silent(FORGOTTEN_AFTER),
            };
            if remove {
                let _ = fs::remove_file(path);
            }
        }
        Ok(())
    }
}

impl Drop for Presence {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Whether a running watcher holds `path` locked; `None` when the lock
/// cannot be tried, the beat alone then saying.
fn held(path: &Path) -> Option<bool> {
    let file = fs::File::open(path).ok()?;
    match file.try_lock_shared() {
        Ok(()) => Some(false),
        Err(fs::TryLockError::WouldBlock) => Some(true),
        Err(fs::TryLockError::Error(_)) => None,
    }
}

/// Whether a watcher that beat within [`GONE_AFTER`] of `now` still runs.
pub fn watching(git_dir: &Path, now: SystemTime) -> bool {
    !sessions(git_dir, now).is_empty()
}

/// When each watcher still running started, earliest first: one per
/// Claude Code session watching the repository. A file that does not say
/// counts from its last beat.
pub fn sessions(git_dir: &Path, now: SystemTime) -> Vec<SystemTime> {
    let Ok(entries) = fs::read_dir(watchers(git_dir)) else {
        return Vec::new();
    };
    let mut started: Vec<SystemTime> = entries
        .flatten()
        .filter_map(|entry| {
            let beat = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .ok()?;
            let recent = now
                .duration_since(beat)
                .map_or(true, |since| since <= GONE_AFTER);
            if !recent || held(&entry.path()) == Some(false) {
                return None;
            }
            let written = fs::read_to_string(entry.path()).ok();
            Some(
                written
                    .and_then(|text| text.trim().parse::<u64>().ok())
                    .map_or(beat, |seconds| {
                        SystemTime::UNIX_EPOCH + Duration::from_secs(seconds)
                    }),
            )
        })
        .collect();
    started.sort();
    started
}

#[cfg(test)]
mod tests {
    use super::*;

    fn open(path: &str, conflict: &str) -> OpenAsk {
        OpenAsk {
            path: path.to_string(),
            ask: Ask {
                conflict: conflict.to_string(),
                kind: AskKind::Explain,
                at: 1,
                edited: None,
            },
        }
    }

    /// An Explain and a Resolve asked at once about one conflict are two
    /// lines, each naming its kind.
    #[test]
    fn each_kind_of_ask_is_printed() {
        let repo = tempfile::tempdir().unwrap();
        let git = crate::git::GitCli::new(repo.path().to_path_buf());
        git.run(&["init", "--quiet"]).unwrap();
        let store = Store::open(&git).unwrap();
        for kind in [AskKind::Explain, AskKind::Resolve] {
            let ask = Ask {
                kind,
                ..open("a.txt", "c1").ask
            };
            store.ask("a.txt", ask).unwrap();
        }
        let mut watch = Watch::new(&repo.path().join(".git"));
        let lines: Vec<String> = watch.poll(&git).unwrap().iter().map(line).collect();
        assert_eq!(
            lines,
            ["Scry asks: explain a.txt c1", "Scry asks: resolve a.txt c1"]
        );
    }

    /// The line names the kind, the path and the conflict; a path the
    /// agent could split is quoted.
    #[test]
    fn the_line_quotes_a_path_only_when_needed() {
        assert_eq!(
            line(&open("src/Large.swift", "c12")),
            "Scry asks: explain src/Large.swift c12"
        );
        assert_eq!(
            line(&open("My Files/a \"b\".txt", "c1")),
            r#"Scry asks: explain "My Files/a \"b\".txt" c1"#
        );
        assert_eq!(line(&open("", "c1")), r#"Scry asks: explain "" c1"#);
        // Each of these alone is quoted.
        assert_eq!(line(&open("a b", "c1")), r#"Scry asks: explain "a b" c1"#);
        assert_eq!(
            line(&open("a\u{1}b", "c1")),
            r#"Scry asks: explain "a\u0001b" c1"#
        );
        assert_eq!(line(&open("it's", "c1")), r#"Scry asks: explain "it's" c1"#);
        assert_eq!(line(&open("a\\b", "c1")), r#"Scry asks: explain "a\\b" c1"#);
    }

    /// A watcher counts while it runs and beat within three beats; none,
    /// or only old ones, is nobody watching; one that left, or whose
    /// process ended without removing its file, is gone at once.
    #[test]
    fn a_watcher_counts_while_it_runs_and_beats() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        assert!(!watching(dir.path(), now));
        let presence = Presence::start(dir.path(), "42").unwrap();
        assert!(watching(dir.path(), now));
        assert!(watching(
            dir.path(),
            now + GONE_AFTER - Duration::from_secs(1)
        ));
        assert!(!watching(
            dir.path(),
            now + GONE_AFTER + Duration::from_secs(2)
        ));
        let second = Presence::start(dir.path(), "44").unwrap();
        let started = sessions(dir.path(), now);
        assert_eq!(started.len(), 2);
        let seconds = |time: SystemTime| {
            time.duration_since(SystemTime::UNIX_EPOCH)
                .unwrap()
                .as_secs()
        };
        assert!(seconds(started[0]).abs_diff(seconds(now)) <= 1);
        // A file that does not say when it started counts from its beat.
        fs::write(watchers(dir.path()).join("44"), "").unwrap();
        let earlier = SystemTime::now() - Duration::from_secs(20);
        fs::File::options()
            .write(true)
            .open(watchers(dir.path()).join("44"))
            .unwrap()
            .set_modified(earlier)
            .unwrap();
        assert_eq!(sessions(dir.path(), now)[0], earlier);
        drop(second);
        drop(presence);
        assert!(!watching(dir.path(), now));
        assert!(sessions(dir.path(), now).is_empty());

        // Ended without removing its file: the lock went with it.
        fs::write(watchers(dir.path()).join("43"), "").unwrap();
        assert!(!watching(dir.path(), now));
    }

    /// A beat removes the file of a watcher that ended without removing it
    /// once it is silent; it keeps those that beat recently, and those that
    /// run even silent for an hour (the Mac slept).
    #[test]
    fn a_beat_forgets_watchers_gone() {
        let dir = tempfile::tempdir().unwrap();
        let folder = watchers(dir.path());
        let running = Presence::start(dir.path(), "1").unwrap();
        let old_running = Presence::start(dir.path(), "2").unwrap();
        fs::write(folder.join("3"), "").unwrap();
        fs::write(folder.join("4"), "").unwrap();
        fs::write(folder.join("5"), "").unwrap();
        let set = |id: &str, age: Duration| {
            fs::File::options()
                .write(true)
                .open(folder.join(id))
                .unwrap()
                .set_modified(SystemTime::now() - age)
                .unwrap();
        };
        set("2", FORGOTTEN_AFTER + Duration::from_secs(60));
        set("3", GONE_AFTER + Duration::from_secs(5));
        set("4", GONE_AFTER - Duration::from_secs(5));
        set("5", FORGOTTEN_AFTER - Duration::from_secs(60));
        running.beat().unwrap();
        assert!(folder.join("1").exists());
        assert!(folder.join("2").exists());
        assert!(!folder.join("3").exists());
        assert!(folder.join("4").exists());
        assert!(!folder.join("5").exists());
        drop(old_running);
        drop(running);
        assert!(!folder.join("1").exists() && !folder.join("2").exists());
    }

    /// Lines asked about in the Changes window are printed as an Explain,
    /// with no operation in progress, once.
    #[test]
    fn asks_about_lines_are_printed_outside_an_operation() {
        let repo = tempfile::tempdir().unwrap();
        let git = crate::git::GitCli::new(repo.path().to_path_buf());
        git.run(&["init", "--quiet"]).unwrap();
        let git_dir = repo.path().join(".git");
        let mut watch = Watch::new(&git_dir);
        assert!(watch.poll(&git).unwrap().is_empty());
        let ask = crate::line_asks::LineAsk {
            id: String::from("L0000abcd"),
            first: 1,
            last: 2,
            lines: vec![String::from("a"), String::from("b")],
            what: String::new(),
            excerpt: String::new(),
            target: crate::file_blame::Target::WorkingCopy,
            at: 5,
        };
        LineStore::new(&git_dir)
            .ask("src/a b.rs", ask, &[])
            .unwrap();
        let lines: Vec<String> = watch.poll(&git).unwrap().iter().map(line).collect();
        assert_eq!(lines, ["Scry asks: explain \"src/a b.rs\" L0000abcd"]);
        assert!(watch.poll(&git).unwrap().is_empty());
    }

    /// A review asked of the agent is printed with the review's two
    /// branches and its id, once, and no longer once answered.
    #[test]
    fn a_review_asked_of_the_agent_is_printed() {
        use crate::agent_review::{ReviewAnswer, ReviewAsk, ReviewStore};
        let repo = tempfile::tempdir().unwrap();
        let git = crate::git::GitCli::new(repo.path().to_path_buf());
        git.run(&["init", "--quiet"]).unwrap();
        let git_dir = git_dir(&git).unwrap();
        let store = ReviewStore::new(&git_dir);
        let mut watch = Watch::new(&git_dir);
        let soon = SystemTime::UNIX_EPOCH + Duration::from_millis(40);
        assert!(watch.poll_at(&git, soon).unwrap().is_empty());

        let ask = ReviewAsk {
            id: String::from("R1a2b3c4d"),
            branch: String::from("feature/topic"),
            base: String::from("main"),
            range: String::from("All changes"),
            old: String::from("aaa"),
            new: String::from("bbb"),
            tip: String::from("bbb"),
            merge_base: String::from("aaa"),
            at: 10,
        };
        store.ask("main...feature/topic", ask.clone()).unwrap();
        let open = watch.poll_at(&git, soon).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(
            line(&open[0]),
            "Scry asks: review main...feature/topic R1a2b3c4d"
        );
        assert!(watch.poll_at(&git, soon).unwrap().is_empty());

        store
            .give(
                "main...feature/topic",
                &ReviewAnswer {
                    id: ask.id.clone(),
                    by: String::from("claude-code 2.1.330"),
                    at: 20,
                    range: ask.range.clone(),
                    tip: ask.tip.clone(),
                    merge_base: ask.merge_base.clone(),
                    text: String::new(),
                    failed: false,
                    findings: Vec::new(),
                    earlier: Vec::new(),
                },
            )
            .unwrap();
        assert!(Watch::new(&git_dir).poll_at(&git, soon).unwrap().is_empty());
    }

    /// An opinion and a plan asked about a comment are printed with the
    /// review's two branches and their id, and no longer once answered.
    #[test]
    fn what_is_asked_about_a_comment_is_printed() {
        use crate::advice::{Advice, AdviceAsk, AdviceStore, Kind, Said, Verdict};
        let repo = tempfile::tempdir().unwrap();
        let git = crate::git::GitCli::new(repo.path().to_path_buf());
        git.run(&["init", "--quiet"]).unwrap();
        let git_dir = git_dir(&git).unwrap();
        let store = AdviceStore::new(&git_dir);
        let mut watch = Watch::new(&git_dir);
        let soon = SystemTime::UNIX_EPOCH + Duration::from_millis(40);
        assert!(watch.poll_at(&git, soon).unwrap().is_empty());

        let ask = |kind: Kind, id: &str, at: u64| AdviceAsk {
            id: id.to_string(),
            kind,
            subject: String::from("PRRT_1"),
            path: String::from("src/a.rs"),
            side: crate::comments::Side::New,
            first: 1,
            last: 1,
            on: vec![String::from("let a = 1;")],
            outdated: false,
            said: vec![Said {
                author: String::from("alex"),
                mine: false,
                text: String::from("Not here."),
            }],
            excerpt: String::new(),
            branch: String::from("feature/topic"),
            base: String::from("main"),
            old: String::from("aaa"),
            new: String::from("bbb"),
            pull: None,
            at,
        };
        let opinion = ask(Kind::Opinion, "O1a2b3c4d", 10);
        store.ask("main...feature/topic", opinion.clone()).unwrap();
        store
            .ask("main...feature/topic", ask(Kind::Plan, "P1a2b3c4d", 20))
            .unwrap();
        let lines: Vec<String> = watch
            .poll_at(&git, soon)
            .unwrap()
            .iter()
            .map(line)
            .collect();
        assert_eq!(
            lines,
            [
                "Scry asks: opinion main...feature/topic O1a2b3c4d",
                "Scry asks: plan main...feature/topic P1a2b3c4d"
            ]
        );
        assert!(watch.poll_at(&git, soon).unwrap().is_empty());

        store
            .give(
                "main...feature/topic",
                Kind::Opinion,
                "PRRT_1",
                Advice {
                    id: opinion.id.clone(),
                    by: String::from("claude-code 2.1.332"),
                    at: 30,
                    text: String::from("It holds."),
                    failed: false,
                    verdict: Some(Verdict::Agree),
                    state: None,
                },
            )
            .unwrap();
        let lines: Vec<String> = Watch::new(&git_dir)
            .poll_at(&git, soon)
            .unwrap()
            .iter()
            .map(line)
            .collect();
        assert_eq!(lines, ["Scry asks: plan main...feature/topic P1a2b3c4d"]);
    }

    /// An ask is printed as long as the app waits for it: a review or a
    /// plan for half an hour, an opinion for ten minutes. A session
    /// opened later is not told of it, and one made now is, by the clock.
    #[test]
    fn an_ask_nobody_waits_for_any_more_is_not_printed() {
        use crate::advice::{AdviceAsk, AdviceStore, Kind};
        use crate::agent_review::{PATIENCE, ReviewAsk, ReviewStore};
        let repo = tempfile::tempdir().unwrap();
        let git = crate::git::GitCli::new(repo.path().to_path_buf());
        git.run(&["init", "--quiet"]).unwrap();
        let git_dir = git_dir(&git).unwrap();
        let review = |id: &str, at: u64| ReviewAsk {
            id: id.to_string(),
            branch: String::from("topic"),
            base: String::from("main"),
            range: String::from("All changes"),
            old: String::from("aaa"),
            new: String::from("bbb"),
            tip: String::from("bbb"),
            merge_base: String::from("aaa"),
            at,
        };
        let advice = |kind: Kind, id: &str, subject: &str| AdviceAsk {
            id: id.to_string(),
            kind,
            subject: subject.to_string(),
            path: String::from("src/a.rs"),
            side: crate::comments::Side::New,
            first: 1,
            last: 1,
            on: Vec::new(),
            outdated: false,
            said: Vec::new(),
            excerpt: String::new(),
            branch: String::from("topic"),
            base: String::from("main"),
            old: String::from("aaa"),
            new: String::from("bbb"),
            pull: None,
            at: 1_000,
        };
        let reviews = ReviewStore::new(&git_dir);
        reviews
            .ask("main...topic", review("R00000001", 1_000))
            .unwrap();
        let advices = AdviceStore::new(&git_dir);
        advices
            .ask("main...topic", advice(Kind::Opinion, "O00000001", "T1"))
            .unwrap();
        advices
            .ask("main...topic", advice(Kind::Plan, "P00000001", "T1"))
            .unwrap();
        let ids = |after: Duration| -> Vec<String> {
            let now = SystemTime::UNIX_EPOCH + Duration::from_millis(1_000) + after;
            let open = Watch::new(&git_dir).poll_at(&git, now).unwrap();
            open.into_iter().map(|open| open.ask.conflict).collect()
        };
        let second = Duration::from_secs(1);
        assert_eq!(ids(Duration::ZERO), ["R00000001", "O00000001", "P00000001"]);
        assert_eq!(
            ids(Kind::Opinion.patience() - second),
            ["R00000001", "O00000001", "P00000001"]
        );
        assert_eq!(ids(Kind::Opinion.patience()), ["R00000001", "P00000001"]);
        assert_eq!(ids(PATIENCE - second), ["R00000001", "P00000001"]);
        assert!(ids(PATIENCE).is_empty());

        // By the clock: what was asked in 1970 is gone, what is asked now
        // is printed.
        assert!(Watch::new(&git_dir).poll(&git).unwrap().is_empty());
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        reviews
            .ask("main...topic", review("R00000002", now))
            .unwrap();
        let open = Watch::new(&git_dir).poll(&git).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(open[0].ask.conflict, "R00000002");
    }

    /// With two sessions watching, an ask is returned to one of them;
    /// when that one is gone before the answer, the other takes it; an
    /// ask made again is a new one to claim.
    #[test]
    fn an_ask_is_returned_to_one_watcher_only() {
        let repo = tempfile::tempdir().unwrap();
        let git = crate::git::GitCli::new(repo.path().to_path_buf());
        git.run(&["init", "--quiet"]).unwrap();
        let git_dir = git_dir(&git).unwrap();
        let ask = |at: u64| crate::line_asks::LineAsk {
            id: String::from("L0000abcd"),
            first: 1,
            last: 1,
            lines: vec![String::from("a")],
            what: String::new(),
            excerpt: String::new(),
            target: crate::file_blame::Target::WorkingCopy,
            at,
        };
        let store = LineStore::new(&git_dir);
        let first_here = Presence::start(&git_dir, "1").unwrap();
        let _second_here = Presence::start(&git_dir, "2").unwrap();
        let mut first = Watch::new(&git_dir).claiming("1");
        let mut second = Watch::new(&git_dir).claiming("2");

        store.ask("a.rs", ask(5), &[]).unwrap();
        assert_eq!(first.poll(&git).unwrap().len(), 1);
        assert!(second.poll(&git).unwrap().is_empty());
        assert!(second.poll(&git).unwrap().is_empty());
        assert!(first.poll(&git).unwrap().is_empty());

        // The first session closes before answering: the second takes
        // the ask, once.
        drop(first_here);
        assert_eq!(second.poll(&git).unwrap().len(), 1);
        assert!(second.poll(&git).unwrap().is_empty());

        // Asked again: the second, alone, has it.
        store.ask("a.rs", ask(9), &[]).unwrap();
        assert_eq!(second.poll(&git).unwrap().len(), 1);

        // A watch that does not claim returns every ask, as before.
        assert_eq!(Watch::new(&git_dir).poll(&git).unwrap().len(), 1);
    }

    /// A git that is never to run: it counts what it is asked.
    struct NoGit(std::cell::Cell<usize>);

    impl Git for NoGit {
        fn output(&self, args: &[&str]) -> Result<crate::git::GitOutput, GitError> {
            self.0.set(self.0.get() + 1);
            Err(GitError::Failed {
                command: args.join(" "),
                stderr: String::from("not run"),
            })
        }

        fn output_with_input(
            &self,
            args: &[&str],
            _: &[u8],
        ) -> Result<crate::git::GitOutput, GitError> {
            self.output(args)
        }

        fn output_with_env(
            &self,
            args: &[&str],
            _: &[(&str, &str)],
        ) -> Result<crate::git::GitOutput, GitError> {
            self.output(args)
        }
    }

    /// Lines `id` of `path` asked about at `at`, in the Changes window.
    fn ask_lines(git_dir: &Path, path: &str, id: &str, at: u64) {
        let ask = crate::line_asks::LineAsk {
            id: id.to_string(),
            first: 1,
            last: 1,
            lines: vec![String::from("a")],
            what: String::new(),
            excerpt: String::new(),
            target: crate::file_blame::Target::WorkingCopy,
            at,
        };
        LineStore::new(git_dir).ask(path, ask, &[]).unwrap();
    }

    /// The claim files of `git_dir`, by name.
    fn claims(git_dir: &Path) -> Vec<PathBuf> {
        let mut found: Vec<PathBuf> = fs::read_dir(git_dir.join("scry").join("claims"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        found.sort();
        found
    }

    fn age(path: &Path, age: Duration) {
        fs::File::options()
            .write(true)
            .open(path)
            .unwrap()
            .set_modified(SystemTime::now() - age)
            .unwrap();
    }

    /// Asks outside a merge are read without running git: the stop is
    /// read only when a conflict was asked about.
    #[test]
    fn asks_outside_a_merge_are_read_without_git() {
        let git_dir = tempfile::tempdir().unwrap();
        let git = NoGit(std::cell::Cell::new(0));
        ask_lines(git_dir.path(), "a.rs", "L0000abcd", 5);
        let open = Watch::new(git_dir.path()).poll(&git).unwrap();
        assert_eq!(open.len(), 1);
        assert_eq!(git.0.get(), 0);
    }

    /// Two sessions watching share the asks: each new one goes to the
    /// session that reads it first, the other is left to it.
    #[test]
    fn each_new_ask_goes_to_the_watcher_that_reads_it_first() {
        let git_dir = tempfile::tempdir().unwrap();
        let git_dir = git_dir.path();
        let git = NoGit(std::cell::Cell::new(0));
        let _first_here = Presence::start(git_dir, "1").unwrap();
        let _second_here = Presence::start(git_dir, "2").unwrap();
        let mut first = Watch::new(git_dir).claiming("1");
        let mut second = Watch::new(git_dir).claiming("2");

        ask_lines(git_dir, "a.rs", "L0000aaaa", 5);
        assert_eq!(first.poll(&git).unwrap().len(), 1);
        ask_lines(git_dir, "b.rs", "L0000bbbb", 6);
        let ids: Vec<String> = second
            .poll(&git)
            .unwrap()
            .into_iter()
            .map(|open| open.ask.conflict)
            .collect();
        assert_eq!(ids, ["L0000bbbb"]);
        assert!(first.poll(&git).unwrap().is_empty());
    }

    /// A claim that does not say whose it is yet is being written: it is
    /// left to its maker a few seconds, then taken.
    #[test]
    fn a_claim_being_written_is_left_to_its_maker_a_while() {
        let git_dir = tempfile::tempdir().unwrap();
        let git_dir = git_dir.path();
        let git = NoGit(std::cell::Cell::new(0));
        ask_lines(git_dir, "a.rs", "L0000abcd", 5);
        assert_eq!(
            Watch::new(git_dir).claiming("1").poll(&git).unwrap().len(),
            1
        );
        let [claim] = claims(git_dir).try_into().unwrap();
        fs::write(&claim, "").unwrap();

        let mut second = Watch::new(git_dir).claiming("2");
        assert!(second.poll(&git).unwrap().is_empty());
        age(&claim, CLAIM_BEING_WRITTEN + Duration::from_secs(5));
        assert_eq!(second.poll(&git).unwrap().len(), 1);
        assert_eq!(fs::read_to_string(&claim).unwrap(), "2");
    }

    /// A claim is removed once its ask is no longer open and it is old;
    /// the claim of an ask still open, and a recent one, are kept.
    #[test]
    fn claims_are_forgotten_once_their_ask_is_gone_a_while() {
        let git_dir = tempfile::tempdir().unwrap();
        let git_dir = git_dir.path();
        let git = NoGit(std::cell::Cell::new(0));
        ask_lines(git_dir, "a.rs", "L0000abcd", 5);
        assert_eq!(
            Watch::new(git_dir).claiming("1").poll(&git).unwrap().len(),
            1
        );
        let [open] = claims(git_dir).try_into().unwrap();
        let folder = open.parent().unwrap().to_path_buf();
        let (stale, recent) = (
            folder.join("00000000000000aa"),
            folder.join("00000000000000bb"),
        );
        fs::write(&stale, "1").unwrap();
        fs::write(&recent, "1").unwrap();
        let old = CLAIM_KEPT + Duration::from_secs(10);
        age(&stale, old);
        age(&open, old);

        assert_eq!(
            Watch::new(git_dir).claiming("1").poll(&git).unwrap().len(),
            1
        );
        assert_eq!(claims(git_dir), {
            let mut kept = vec![open, recent];
            kept.sort();
            kept
        });
    }

    /// A watcher whose lock cannot be tried counts by its beat: its claim
    /// is left to it while it beats, and taken three beats after.
    #[cfg(unix)]
    #[test]
    fn a_watcher_that_cannot_be_locked_counts_by_its_beat() {
        use std::os::unix::fs::PermissionsExt;
        let git_dir = tempfile::tempdir().unwrap();
        let git_dir = git_dir.path();
        let git = NoGit(std::cell::Cell::new(0));
        ask_lines(git_dir, "a.rs", "L0000abcd", 5);
        assert_eq!(
            Watch::new(git_dir).claiming("1").poll(&git).unwrap().len(),
            1
        );
        // Another user's watcher: its file cannot be opened.
        fs::create_dir_all(watchers(git_dir)).unwrap();
        let presence = watchers(git_dir).join("1");
        fs::write(&presence, "").unwrap();
        let mode = |mode: u32| {
            fs::set_permissions(&presence, fs::Permissions::from_mode(mode)).unwrap();
        };
        mode(0o000);

        let mut second = Watch::new(git_dir).claiming("2");
        assert!(second.poll(&git).unwrap().is_empty());
        mode(0o600);
        age(&presence, GONE_AFTER + Duration::from_secs(5));
        mode(0o000);
        assert_eq!(second.poll(&git).unwrap().len(), 1);
    }
}
