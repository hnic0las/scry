//! Coming back to a review: what the user had read last time, and what
//! is new since.
//!
//! The last review is the branch's last commit when the user said they
//! had reviewed it (Mark as Reviewed, or a review posted on a pull
//! request), kept with the patch id of each commit read then. When the
//! branch only grew, what is new is the commits after that one. When it
//! was rebased or force-pushed, its commits have other ids: each one is
//! matched to those read by what it changes (`git patch-id`), and what
//! is new starts at the first commit not read before.
//!
//! Kept per review (`main...topic`) in `<git dir>/scry/reviewed.json`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::branch_review::Review;
use crate::git::Git;
use crate::store;

/// One commit read, with what it changes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Read {
    pub id: String,
    /// `git patch-id --stable` of its change against its first parent;
    /// empty for a commit that changes nothing.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub patch: String,
}

/// What the user had reviewed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    /// The branch's last commit then; its merge base when it had none.
    pub tip: String,
    /// Milliseconds since 1970.
    pub at: u64,
    /// The branch's commits then, oldest first.
    #[serde(default)]
    pub commits: Vec<Read>,
}

/// The file's content: `{"reviews": {"main...topic": {…}}}`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    reviews: BTreeMap<String, Record>,
}

/// The last reviews of one repository.
pub struct Store {
    file: PathBuf,
}

impl Store {
    /// The last reviews of the repository whose git folder is
    /// `git_dir`, kept in its common git folder.
    pub fn new(git_dir: &Path) -> Store {
        Store {
            file: store::shared(git_dir).join("scry").join("reviewed.json"),
        }
    }

    /// What was last reviewed of `review` (`main...topic`).
    pub fn get(&self, review: &str) -> Option<Record> {
        store::read::<Stored>(&self.file)?.reviews.remove(review)
    }

    pub fn set(&self, review: &str, record: Record) -> io::Result<()> {
        self.change(|reviews| {
            reviews.insert(review.to_string(), record);
        })
    }

    pub fn forget(&self, review: &str) -> io::Result<()> {
        if self.get(review).is_none() {
            return Ok(());
        }
        self.change(|reviews| {
            reviews.remove(review);
        })
    }

    /// A file that is there and cannot be read is left as it is.
    fn change(&self, change: impl FnOnce(&mut BTreeMap<String, Record>)) -> io::Result<()> {
        store::update(&self.file, |stored: &mut Stored| {
            change(&mut stored.reviews)
        })
    }
}

/// The patch id of each commit of `range` (`a..b`) on its first-parent
/// line, by commit id. A commit that changes nothing has none. `None`
/// when git cannot read the range or tell the ids: nothing is known,
/// which is not the same as nothing changing.
pub fn patch_ids(git: &dyn Git, range: &str) -> Option<HashMap<String, String>> {
    let log = git
        .output(&[
            "log",
            "--first-parent",
            "--diff-merges=first-parent",
            "--patch",
            "--no-color",
            "--no-ext-diff",
            "--no-textconv",
            "--format=commit %H",
            "--end-of-options",
            range,
        ])
        .ok()?;
    if log.status != Some(0) {
        return None;
    }
    if log.stdout.is_empty() {
        return Some(HashMap::new());
    }
    let ids = git
        .run_with_input(&["patch-id", "--stable"], &log.stdout)
        .ok()?;
    Some(
        ids.lines()
            .filter_map(|line| {
                let (patch, commit) = line.split_once(' ')?;
                Some((commit.trim().to_string(), patch.to_string()))
            })
            .collect(),
    )
}

/// The branch's last commit, or its merge base when it has none.
pub fn tip(review: &Review) -> &str {
    review.tip()
}

/// What reviewing `review` now records.
pub fn record(git: &dyn Git, review: &Review, now: u64) -> Record {
    let tip = tip(review).to_string();
    // Without patch ids the commits are kept by id alone: a rewritten
    // branch will then read as new, not as read.
    let mut patches = patch_ids(git, &format!("{}..{tip}", review.merge_base)).unwrap_or_default();
    Record {
        commits: review
            .commits
            .iter()
            .map(|commit| Read {
                patch: patches.remove(&commit.id).unwrap_or_default(),
                id: commit.id.clone(),
            })
            .collect(),
        tip,
        at: now,
    }
}

/// What is new since the last review.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Since {
    /// Nothing: every commit was read. `rebased` when they were read
    /// under other ids.
    Nothing { rebased: bool },
    /// The commits from `first` (a place in `Review::commits`) on.
    From { first: usize, rebased: bool },
    /// The branch was rewritten and the commits read then are gone:
    /// nothing tells what is new.
    Unknown,
}

/// Where a review stands against the last one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Standing {
    pub since: Since,
    /// For each commit of the review, whether it was read last time,
    /// under this id or another.
    pub read: Vec<bool>,
}

/// What `review` holds that was not in the review that ended at `tip`.
/// `commits` are those read then, when they were kept; without them
/// they are read from the repository, if it still has them.
pub fn since(git: &dyn Git, review: &Review, tip: &str, commits: &[Read]) -> Standing {
    let count = review.commits.len();
    if tip == self::tip(review) {
        return Standing {
            since: Since::Nothing { rebased: false },
            read: vec![true; count],
        };
    }
    // The branch only grew: its commits up to that one were read.
    if tip == review.merge_base {
        return Standing {
            since: Since::From {
                first: 0,
                rebased: false,
            },
            read: vec![false; count],
        };
    }
    if let Some(at) = review.commits.iter().position(|commit| commit.id == tip) {
        return Standing {
            since: Since::From {
                first: at + 1,
                rebased: false,
            },
            read: (0..count).map(|place| place <= at).collect(),
        };
    }
    // Rewritten: the commits are matched by what they change.
    let read_then: HashSet<String> = if commits.is_empty() {
        earlier_patches(git, review, tip)
    } else {
        commits
            .iter()
            .map(|read| read.patch.clone())
            .filter(|patch| !patch.is_empty())
            .collect()
    };
    let ids_then: HashSet<&str> = commits.iter().map(|read| read.id.as_str()).collect();
    let unknown = Standing {
        since: Since::Unknown,
        read: vec![false; count],
    };
    if read_then.is_empty() && ids_then.is_empty() {
        return unknown;
    }
    // Without what the commits change now, nothing matches them: that
    // is not known, and must not read as "nothing new".
    let Some(now) = patch_ids(
        git,
        &format!("{}..{}", review.merge_base, self::tip(review)),
    ) else {
        return unknown;
    };
    let read: Vec<bool> = review
        .commits
        .iter()
        .map(|commit| {
            ids_then.contains(commit.id.as_str())
                || match now.get(&commit.id) {
                    Some(patch) => read_then.contains(patch),
                    // It changes nothing: there is nothing to read.
                    None => true,
                }
        })
        .collect();
    let since = match read.iter().position(|read| !read) {
        Some(first) => Since::From {
            first,
            rebased: true,
        },
        None => Since::Nothing { rebased: true },
    };
    Standing { since, read }
}

/// The user's last review of a branch, against the branch as it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Last {
    pub standing: Standing,
    /// When it was, in seconds since 1970.
    pub at: i64,
    /// Given on GitHub rather than marked in Scry.
    pub on_github: bool,
}

/// The user's last review of `review`: the later of the one marked in
/// Scry, kept under the git folder `git_dir` (`None` when git could not
/// tell it), and, for a pull request, the one given on GitHub. `None`
/// when there was none.
pub fn last(git: &dyn Git, git_dir: Option<&Path>, review: &Review) -> Option<Last> {
    let kept = git_dir
        .and_then(|git_dir| Store::new(git_dir).get(&review.key(crate::branch_review::Range::All)));
    let given = review
        .pull
        .as_ref()
        .and_then(|pull| pull.github.read().reviewed.clone());
    let (tip, read_then, at, on_github) = match (kept, given) {
        // Both: the later one counts; a tie is Scry's, which knows the
        // commits read then.
        (Some(kept), Some((_, time))) if (kept.at / 1000) as i64 >= time => {
            (kept.tip, kept.commits, (kept.at / 1000) as i64, false)
        }
        (_, Some((commit, time))) => (commit, Vec::new(), time, true),
        (Some(kept), None) => (kept.tip, kept.commits, (kept.at / 1000) as i64, false),
        (None, None) => return None,
    };
    Some(Last {
        standing: since(git, review, &tip, &read_then),
        at,
        on_github,
    })
}

/// The patch ids of the branch as it was at `tip`, when the repository
/// still has that commit: from where it left the base to it.
fn earlier_patches(git: &dyn Git, review: &Review, tip: &str) -> HashSet<String> {
    let commit = format!("{tip}^{{commit}}");
    let there = git
        .output(&["cat-file", "-e", &commit])
        .is_ok_and(|output| output.status == Some(0));
    if !there {
        return HashSet::new();
    }
    let Ok(base) = git.run(&["merge-base", "--end-of-options", &review.base, tip]) else {
        return HashSet::new();
    };
    patch_ids(git, &format!("{}..{tip}", base.trim()))
        .unwrap_or_default()
        .into_values()
        .collect()
}
