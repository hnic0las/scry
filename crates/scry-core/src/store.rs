//! How Scry keeps its JSON files under the git folder: the comments,
//! the noise rules, the last reviews, what was asked of the agent and
//! what it answered, the records of a merge.
//!
//! One way for all of them: a file is changed under a lock, read again
//! first, then written beside and moved over, so two writers (the app
//! and the MCP server, two windows) never lose each other's change and
//! a reader never sees half a file. A file there that cannot be read is
//! left as it is. A value Scry does not know (written by a newer
//! version) loses that value, never the whole file.
//!
//! What belongs to a review is kept in the repository's common git
//! folder ([`shared`]), seen from every worktree and kept when one is
//! removed; what belongs to a merge in progress stays in the worktree's
//! own.

use std::fs::{self, File};
use std::io;
use std::marker::PhantomData;
use std::path::{Path, PathBuf};

use serde::de::{DeserializeOwned, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Deserializer, Serialize};

use crate::session::write_atomically;

/// The git folder shared by every worktree of the repository whose git
/// folder is `git_dir`: `git_dir` itself, or, for a linked worktree,
/// the folder its `commondir` file names, as git reads it.
pub fn shared(git_dir: &Path) -> PathBuf {
    let Ok(common) = fs::read_to_string(git_dir.join("commondir")) else {
        return git_dir.to_path_buf();
    };
    let common = git_dir.join(common.trim_end_matches(['\n', '\r']));
    fs::canonicalize(&common).unwrap_or(common)
}

/// What the JSON file `file` holds, to show: `None` when it is missing
/// or not understood.
pub fn read<T: DeserializeOwned>(file: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(file).ok()?).ok()
}

/// What the JSON file `file` holds, to change it and write it again:
/// nothing when it is missing, and an error when it is there and cannot
/// be read or understood, so that the caller does not replace it.
pub fn read_stored<T: Default + DeserializeOwned>(file: &Path) -> io::Result<T> {
    let bytes = match fs::read(file) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(T::default()),
        Err(error) => return Err(error),
    };
    serde_json::from_slice(&bytes).map_err(|error| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} is not understood ({error}); it was left as it is",
                file.display()
            ),
        )
    })
}

/// Changes what `file` holds with `change`, under the file's lock: read
/// again first, then written whole. Gives what `change` gave. A file
/// there that cannot be understood is not written over.
pub fn update<T, R>(file: &Path, change: impl FnOnce(&mut T) -> R) -> io::Result<R>
where
    T: Default + Serialize + DeserializeOwned,
{
    let _lock = lock(file)?;
    let mut value: T = read_stored(file)?;
    let given = change(&mut value);
    let text = serde_json::to_string_pretty(&value).map_err(io::Error::other)?;
    write_atomically(file, &text)?;
    Ok(given)
}

/// Holds the lock of `file` until it is dropped: `<file>.lock` beside
/// it, locked for this process alone. Another process, or another
/// thread with its own handle, waits.
pub fn lock(file: &Path) -> io::Result<File> {
    if let Some(folder) = file.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut name = file.as_os_str().to_os_string();
    name.push(".lock");
    let lock = File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(PathBuf::from(name))?;
    lock.lock()?;
    Ok(lock)
}

/// Reads a list, leaving out the items it does not understand: one
/// finding of a kind Scry does not know hides no other.
pub fn each<'de, D, T>(deserializer: D) -> Result<Vec<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    struct Each<T>(PhantomData<T>);

    impl<'de, T: DeserializeOwned> Visitor<'de> for Each<T> {
        type Value = Vec<T>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a list")
        }

        fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Vec<T>, A::Error> {
            let mut read = Vec::new();
            while let Some(item) = items.next_element::<serde_json::Value>()? {
                if let Ok(item) = serde_json::from_value(item) {
                    read.push(item);
                }
            }
            Ok(read)
        }
    }

    deserializer.deserialize_seq(Each(PhantomData))
}

/// Reads a map, leaving out the entries it does not understand.
pub fn each_entry<'de, D, T>(
    deserializer: D,
) -> Result<std::collections::BTreeMap<String, T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    struct Entries<T>(PhantomData<T>);

    impl<'de, T: DeserializeOwned> Visitor<'de> for Entries<T> {
        type Value = std::collections::BTreeMap<String, T>;

        fn expecting(&self, formatter: &mut std::fmt::Formatter) -> std::fmt::Result {
            formatter.write_str("a map")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Self::Value, A::Error> {
            let mut read = std::collections::BTreeMap::new();
            while let Some((key, value)) = entries.next_entry::<String, serde_json::Value>()? {
                if let Ok(value) = serde_json::from_value(value) {
                    read.insert(key, value);
                }
            }
            Ok(read)
        }
    }

    deserializer.deserialize_map(Entries(PhantomData))
}

/// Reads an optional value, as none when it is not one Scry knows: a
/// verdict a newer version wrote.
pub fn or_none<'de, D, T>(deserializer: D) -> Result<Option<T>, D::Error>
where
    D: Deserializer<'de>,
    T: DeserializeOwned,
{
    let value = Option::<serde_json::Value>::deserialize(deserializer)?;
    Ok(value.and_then(|value| serde_json::from_value(value).ok()))
}

/// A map of entries each read on its own: what [`each_entry`] reads, to
/// keep in a file.
#[derive(Debug, Serialize, Deserialize, PartialEq, Eq, Clone)]
#[serde(transparent)]
pub struct Entries<T: Serialize + DeserializeOwned>(
    #[serde(deserialize_with = "each_entry")] pub std::collections::BTreeMap<String, T>,
);

impl<T: Serialize + DeserializeOwned> Default for Entries<T> {
    fn default() -> Entries<T> {
        Entries(std::collections::BTreeMap::new())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    #[test]
    fn a_worktree_shares_the_folder_its_commondir_names() {
        let folder = tempfile::tempdir().unwrap();
        let main = folder.path().join("repo/.git");
        let worktree = main.join("worktrees/topic");
        fs::create_dir_all(&worktree).unwrap();
        assert_eq!(shared(&main), main);
        fs::write(worktree.join("commondir"), "../..\n").unwrap();
        assert_eq!(shared(&worktree), fs::canonicalize(&main).unwrap());
        // An absolute path is taken as it is.
        let elsewhere = folder.path().join("elsewhere");
        fs::write(worktree.join("commondir"), elsewhere.display().to_string()).unwrap();
        assert_eq!(shared(&worktree), elsewhere);
    }

    #[test]
    fn writers_at_once_lose_nothing() {
        let folder = tempfile::tempdir().unwrap();
        let file = Arc::new(folder.path().join("scry/list.json"));
        let writers: Vec<_> = (0..4)
            .map(|writer| {
                let file = Arc::clone(&file);
                std::thread::spawn(move || {
                    for item in 0..50 {
                        update(&file, |list: &mut Vec<String>| {
                            list.push(format!("{writer}-{item}"))
                        })
                        .unwrap();
                    }
                })
            })
            .collect();
        for writer in writers {
            writer.join().unwrap();
        }
        let list: Vec<String> = read(&file).unwrap();
        assert_eq!(list.len(), 200);
    }

    #[test]
    fn a_file_not_understood_is_not_written_over() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("list.json");
        fs::write(&file, "not json").unwrap();
        let error = update(&file, |list: &mut Vec<String>| list.push(String::from("x")));
        assert_eq!(error.unwrap_err().kind(), io::ErrorKind::InvalidData);
        assert_eq!(fs::read_to_string(&file).unwrap(), "not json");
        assert_eq!(read::<Vec<String>>(&file), None);
        // A file that cannot be opened is no empty file either.
        let folder_named_like_a_file = folder.path().join("folder.json");
        fs::create_dir(&folder_named_like_a_file).unwrap();
        assert!(read_stored::<Vec<String>>(&folder_named_like_a_file).is_err());
        // Missing, it starts empty, and what the change gives comes back.
        let new = folder.path().join("new/list.json");
        let given = update(&new, |list: &mut Vec<String>| {
            list.push(String::from("x"));
            list.len()
        });
        assert_eq!(given.unwrap(), 1);
        assert_eq!(read::<Vec<String>>(&new).unwrap(), ["x"]);
    }

    #[derive(Debug, Serialize, Deserialize, PartialEq)]
    #[serde(rename_all = "kebab-case")]
    enum Color {
        Red,
    }

    #[derive(Debug, Deserialize, PartialEq)]
    struct Held {
        #[serde(default, deserialize_with = "each")]
        colors: Vec<Color>,
        #[serde(default, deserialize_with = "or_none")]
        best: Option<Color>,
    }

    #[test]
    fn a_value_scry_does_not_know_loses_itself_alone() {
        let held: Held =
            serde_json::from_str(r#"{"colors":["red","mauve","red"],"best":"mauve"}"#).unwrap();
        assert_eq!(
            held,
            Held {
                colors: vec![Color::Red, Color::Red],
                best: None
            }
        );
        let held: Held = serde_json::from_str(r#"{"best":"red"}"#).unwrap();
        assert_eq!(held.best, Some(Color::Red));
        let held: Held = serde_json::from_str(r#"{"best":null}"#).unwrap();
        assert_eq!(held.best, None);
        let error = serde_json::from_str::<Held>(r#"{"colors":"red"}"#).unwrap_err();
        assert!(error.to_string().contains("expected a list"), "{error}");

        let entries: Entries<Color> = serde_json::from_str(r#"{"a":"red","b":"mauve"}"#).unwrap();
        assert_eq!(entries.0, BTreeMap::from([(String::from("a"), Color::Red)]));
        let error = serde_json::from_str::<Entries<Color>>("[]").unwrap_err();
        assert!(error.to_string().contains("expected a map"), "{error}");
        assert!(Entries::<String>::default().0.is_empty());
    }
}
