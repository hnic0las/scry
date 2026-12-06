//! The noise of a change: the files a reviewer rarely has to read (lock
//! files, generated and vendored code, test data, renames that change
//! nothing, binaries) and the ones the user's own rules name.
//!
//! Nothing here guesses: every file comes with the reason it was found,
//! from its name, its place, git's attributes or its first lines. The
//! user's rules are patterns kept per repository, in one file under the
//! git folder, so nothing is written to the working folder.
//!
//! A change cannot hide its own files: attributes and headers are read
//! on the old side, so a `.gitattributes` line or a "do not edit" header
//! the change adds tells nothing yet, and `.gitattributes` itself is
//! always to read, since what it says hides files of the next change.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::diff::{ChangedFile, Comparison, FileState};
use crate::git::Git;
use crate::lockfile;

/// Why a file is noise, in the order the categories are listed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Category {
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

/// A file found to be noise.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Noise {
    pub category: Category,
    /// "lock file: known name", "your rule: *.md".
    pub reason: String,
}

impl Noise {
    /// What kind of noise, without why: "lock file", "your rule".
    pub fn kind(&self) -> &str {
        self.reason
            .split_once(':')
            .map_or(self.reason.as_str(), |(kind, _)| kind)
    }

    fn new(category: Category, reason: impl Into<String>) -> Noise {
        Noise {
            category,
            reason: reason.into(),
        }
    }
}

/// How much of a file is read to find a "generated" header.
const HEAD: usize = 1_000;

/// The most files whose header is looked for, the first of the list:
/// it must stay quick on a very large change.
const MAX_HEADS: usize = 1_500;

/// Whether `file` is never noise, whatever names it: a submodule, a file
/// left with conflicts, and `.gitattributes`.
pub fn always_read(file: &ChangedFile) -> bool {
    file.submodule || file.state == FileState::Conflicted || file.name == ".gitattributes"
}

/// What each of `files`, the files of `changed_files(comparison)`, is
/// noise for; `None` for a file to read.
///
/// The first category that fits is the file's, in the order of
/// [`Category`]: a rule of the user's names only what nothing else did.
pub fn classify(
    git: &dyn Git,
    root: &Path,
    comparison: &Comparison,
    files: &[ChangedFile],
    rules: &[String],
) -> Vec<Option<Noise>> {
    let attributes = attributes(git, comparison, files);
    let mut found: Vec<Option<Noise>> = files
        .iter()
        .map(|file| {
            if always_read(file) {
                return None;
            }
            let (generated, vendored) = attributes
                .get(file.path.as_str())
                .copied()
                .unwrap_or_default();
            by_name(file, generated, vendored)
        })
        .collect();

    // The files nothing named yet may have said it themselves, in the
    // header they had before the change.
    let unread: Vec<usize> = (0..files.len())
        .filter(|&at| {
            let file = &files[at];
            found[at].is_none() && !file.binary && !always_read(file) && file.old_id.is_some()
        })
        .take(MAX_HEADS)
        .collect();
    let heads = heads(git, files, &unread);
    for (at, head) in unread.iter().zip(heads) {
        if head.is_some_and(|head| says_generated(&head)) {
            found[*at] = Some(Noise::new(
                Category::Generated,
                "generated: its header says so",
            ));
        }
    }

    let binary: Vec<usize> = (0..files.len())
        .filter(|&at| found[at].is_none() && files[at].binary && !always_read(&files[at]))
        .collect();
    let sizes = sizes(git, root, comparison, files, &binary);
    for (at, (old, new)) in binary.iter().zip(sizes) {
        let reason = match (old, new) {
            (Some(old), Some(new)) => format!("binary: {} → {}", size(old), size(new)),
            (None, Some(new)) => format!("binary: {}", size(new)),
            (Some(old), None) => format!("binary: {}, deleted", size(old)),
            (None, None) => String::from("binary"),
        };
        found[*at] = Some(Noise::new(Category::Binary, reason));
    }

    for (at, file) in files.iter().enumerate() {
        if found[at].is_some() || always_read(file) {
            continue;
        }
        if let Some(rule) = rules.iter().find(|rule| matches(rule, &file.path)) {
            found[at] = Some(Noise::new(Category::Rule, format!("your rule: {rule}")));
        }
    }
    found
}

/// What a file's name, place, attributes and ids tell.
fn by_name(file: &ChangedFile, generated: bool, vendored: bool) -> Option<Noise> {
    // The lock files Scry merges, and those it only knows by name.
    const LOCKS: [&str; 4] = [
        "Package.resolved",
        "packages.lock.json",
        "pdm.lock",
        "conan.lock",
    ];
    if lockfile::Format::of(&file.path).is_some() || LOCKS.contains(&file.name.as_str()) {
        return Some(Noise::new(Category::Lock, "lock file: known name"));
    }
    if generated {
        return Some(Noise::new(
            Category::Generated,
            "generated: marked in .gitattributes",
        ));
    }
    if let Some(kind) = generated_name(&file.name) {
        return Some(Noise::new(
            Category::Generated,
            format!("generated: {kind}"),
        ));
    }
    if vendored {
        return Some(Noise::new(
            Category::Vendored,
            "vendored: marked in .gitattributes",
        ));
    }
    if let Some(folder) = vendor_folder(&file.directory) {
        return Some(Noise::new(
            Category::Vendored,
            format!("vendored: under {folder}"),
        ));
    }
    if let Some(reason) = test_data(file) {
        return Some(Noise::new(Category::TestData, reason));
    }
    unchanged(file).map(|reason| Noise::new(Category::Unchanged, reason))
}

/// The kind of generated file a name alone tells.
fn generated_name(name: &str) -> Option<&'static str> {
    const ENDS: [(&str, &str); 14] = [
        (".min.js", "minified"),
        (".min.css", "minified"),
        (".js.map", "source map"),
        (".css.map", "source map"),
        (".pb.go", "protocol buffers"),
        (".pb.swift", "protocol buffers"),
        (".pb.h", "protocol buffers"),
        (".pb.cc", "protocol buffers"),
        ("_pb2.py", "protocol buffers"),
        ("_pb2_grpc.py", "protocol buffers"),
        (".g.dart", "known name"),
        (".freezed.dart", "known name"),
        (".generated.swift", "known name"),
        (".Designer.cs", "known name"),
    ];
    ENDS.iter()
        .find(|(end, _)| name.ends_with(end))
        .map(|(_, kind)| *kind)
}

/// The folder of other people's code `directory` is under, with its
/// trailing slash.
///
/// `vendor` counts at the repository's root only, and `Pods` and
/// `Carthage` as their tools write them: deeper or in another case these
/// are names of the project's own (`app/models/vendor/`, `deploy/pods/`).
fn vendor_folder(directory: &str) -> Option<String> {
    const ANYWHERE: [&str; 4] = [
        "node_modules",
        "third_party",
        "third-party",
        "bower_components",
    ];
    const AS_WRITTEN: [&str; 2] = ["Pods", "Carthage"];
    let mut end = 0;
    for (depth, part) in directory.split_inclusive('/').enumerate() {
        end += part.len();
        let name = part.trim_end_matches('/');
        let lower = name.to_lowercase();
        if ANYWHERE.contains(&lower.as_str())
            || AS_WRITTEN.contains(&name)
            || (depth == 0 && lower == "vendor")
        {
            return Some(directory[..end].to_string());
        }
    }
    None
}

/// "test data: JSON under Tests/data/" for a data file among tests.
fn test_data(file: &ChangedFile) -> Option<String> {
    let extension = file
        .name
        .rsplit_once('.')
        .map(|(_, end)| end.to_lowercase());
    let kind = match extension.as_deref() {
        Some("json" | "jsonl" | "ndjson") => "JSON",
        Some("yaml" | "yml") => "YAML",
        Some("xml") => "XML",
        Some("csv") => "CSV",
        Some("tsv") => "TSV",
        Some("txt") => "text",
        Some("har") => "HAR",
        Some("snap" | "ambr") => "snapshot",
        Some("golden") => "golden file",
        _ => return None,
    };
    // A file among tests is often what builds or sets them up (pom.xml,
    // tsconfig.spec.json, CMakeLists.txt, a compose file): it is data
    // only in a folder made for data, unless its kind is only ever data.
    let data_only = !matches!(kind, "HAR" | "snapshot" | "golden file");
    let folder = test_folder(&file.directory, data_only)?;
    Some(format!("test data: {kind} under {folder}"))
}

/// The deepest folder of tests or of their data `directory` is under,
/// with its trailing slash. With `data_only`, a folder of data: one
/// named for it, or `data` under a folder of tests.
fn test_folder(directory: &str, data_only: bool) -> Option<String> {
    const TESTS: [&str; 3] = ["test", "tests", "__tests__"];
    const DATA: [&str; 10] = [
        "fixture",
        "fixtures",
        "__fixtures__",
        "testdata",
        "test-data",
        "test_data",
        "__snapshots__",
        "__mocks__",
        "cassettes",
        "goldens",
    ];
    let mut end = 0;
    let mut found = None;
    let mut among_tests = false;
    for part in directory.split_inclusive('/') {
        end += part.len();
        let name = part.trim_end_matches('/');
        let lower = name.to_lowercase();
        // "ScryTests", "UnitTest": an Xcode or .NET test target.
        let tests =
            TESTS.contains(&lower.as_str()) || name.ends_with("Tests") || name.ends_with("Test");
        let data = DATA.contains(&lower.as_str()) || (data_only && among_tests && lower == "data");
        if data || (tests && !data_only) {
            found = Some(directory[..end].to_string());
        }
        among_tests |= tests;
    }
    found
}

/// "renamed from Backoff.swift, same content" for a file whose content
/// did not change.
fn unchanged(file: &ChangedFile) -> Option<String> {
    let same = match (&file.old_id, &file.new_id) {
        (Some(old), Some(new)) => old == new,
        // The new side is on disk, not hashed: the counts tell. Not for
        // a file staged then put back by hand: the index still holds a
        // change the next commit would take.
        _ => {
            !file.partly_staged && !file.binary && file.added == Some(0) && file.removed == Some(0)
        }
    };
    if !same {
        return None;
    }
    match file.state {
        FileState::Renamed => {
            let old = file.old_path.as_deref()?;
            let (folder, name) = match old.rfind('/') {
                Some(slash) => (&old[..=slash], &old[slash + 1..]),
                None => ("", old),
            };
            Some(if folder == file.directory {
                format!("renamed from {name}, same content")
            } else {
                format!("moved from {old}, same content")
            })
        }
        FileState::Modified => Some(String::from("mode changed, same content")),
        _ => None,
    }
}

/// Whether the first lines of a file say it is generated.
fn says_generated(head: &[u8]) -> bool {
    const MARKS: [&str; 6] = [
        "do not edit",
        "@generated",
        "autogenerated",
        "auto-generated",
        "automatically generated",
        "code generated by",
    ];
    let head = String::from_utf8_lossy(&head[..head.len().min(HEAD)]).to_lowercase();
    MARKS.iter().any(|mark| head.contains(mark))
}

/// "18 KB", "2.4 MB".
fn size(bytes: u64) -> String {
    const UNITS: [&str; 3] = ["KB", "MB", "GB"];
    if bytes < 1_000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1_000.0;
    let mut unit = 0;
    while value >= 1_000.0 && unit + 1 < UNITS.len() {
        value /= 1_000.0;
        unit += 1;
    }
    if value < 10.0 && unit > 0 {
        format!("{value:.1} {}", UNITS[unit])
    } else {
        format!("{value:.0} {}", UNITS[unit])
    }
}

/// For each path git's attributes mark: whether it is generated, and
/// vendored (`linguist-generated`, `linguist-vendored`, as GitHub reads
/// them). The attributes are those of the old side of `comparison`: what
/// the change adds to `.gitattributes` does not count, nor what the
/// working folder holds when another branch is read.
fn attributes<'a>(
    git: &dyn Git,
    comparison: &Comparison,
    files: &'a [ChangedFile],
) -> BTreeMap<&'a str, (bool, bool)> {
    let mut marked = BTreeMap::new();
    if files.is_empty() {
        return marked;
    }
    let mut input = Vec::new();
    for file in files {
        input.extend_from_slice(file.path.as_bytes());
        input.push(0);
    }
    const ASKED: [&str; 2] = ["linguist-generated", "linguist-vendored"];
    let old = match comparison {
        Comparison::Unstaged => None,
        Comparison::WorkingCopy { base } | Comparison::Staged { base } => Some(base.as_str()),
        Comparison::Commits { old, .. } => Some(old.as_str()),
    };
    let mut arguments = vec!["check-attr"];
    match old {
        Some(old) => arguments.extend(["--source", old]),
        None => arguments.push("--cached"),
    }
    arguments.extend(["-z", "--stdin"]);
    arguments.extend(ASKED);
    let output = match (git.run_with_input(&arguments, &input), old) {
        (Ok(output), _) => output,
        // A git before 2.40 has no `--source`.
        (Err(_), Some(old)) => match attributes_through_an_index(git, old, files, &ASKED) {
            Some(output) => output,
            None => return marked,
        },
        (Err(_), None) => return marked,
    };
    let by_path: BTreeMap<&str, &str> = files
        .iter()
        .map(|file| (file.path.as_str(), file.path.as_str()))
        .collect();
    // path NUL attribute NUL value NUL, for each path and attribute.
    let mut fields = output.split('\0');
    while let (Some(path), Some(attribute), Some(value)) =
        (fields.next(), fields.next(), fields.next())
    {
        if !matches!(value, "set" | "true") {
            continue;
        }
        let Some(path) = by_path.get(path) else {
            continue;
        };
        let entry: &mut (bool, bool) = marked.entry(*path).or_default();
        match attribute {
            "linguist-generated" => entry.0 = true,
            "linguist-vendored" => entry.1 = true,
            _ => {}
        }
    }
    marked
}

/// What `check-attr -z` says of `files` with the attributes of the tree
/// `old`, for a git that cannot be told where to read them: the tree is
/// read into an index of its own, in a temporary file, and the
/// attributes are those of that index. `None` when git fails.
fn attributes_through_an_index(
    git: &dyn Git,
    old: &str,
    files: &[ChangedFile],
    asked: &[&str],
) -> Option<String> {
    /// Paths go as arguments: few enough at a time for any system.
    const AT_ONCE: usize = 200;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |time| time.as_nanos());
    let index = std::env::temp_dir().join(format!(
        "scry-attributes-{}-{nanos}.index",
        std::process::id()
    ));
    let index_text = index.to_string_lossy().into_owned();
    let env = [("GIT_INDEX_FILE", index_text.as_str())];
    let run = |arguments: &[&str]| {
        let output = git.output_with_env(arguments, &env).ok()?;
        (output.status == Some(0)).then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    };
    let read = || {
        run(&["read-tree", old])?;
        let mut all = String::new();
        for some in files.chunks(AT_ONCE) {
            let mut arguments = vec!["check-attr", "--cached", "-z"];
            arguments.extend(asked);
            arguments.push("--");
            arguments.extend(some.iter().map(|file| file.path.as_str()));
            all += &run(&arguments)?;
        }
        Some(all)
    };
    let all = read();
    let _ = fs::remove_file(&index);
    all
}

/// Whether the new side of `comparison` is the file on disk.
fn on_disk(comparison: &Comparison) -> bool {
    matches!(
        comparison,
        Comparison::WorkingCopy { .. } | Comparison::Unstaged
    )
}

/// The first bytes of the files at `at`, on their old side. `None` for a
/// file that is not there, or could not be read.
fn heads(git: &dyn Git, files: &[ChangedFile], at: &[usize]) -> Vec<Option<Vec<u8>>> {
    let mut heads: Vec<Option<Vec<u8>>> = vec![None; at.len()];
    // What git holds is read in one run, by id.
    let mut asked: Vec<(usize, &str)> = Vec::new();
    for (place, &index) in at.iter().enumerate() {
        let Some(id) = files[index].old_id.as_deref() else {
            continue;
        };
        // A blob read once is not read again: the list is made again at
        // each refresh, and git hands whole blobs over.
        match read_heads().get(id) {
            Some(head) => heads[place] = Some(head.clone()),
            None => asked.push((place, id)),
        }
    }
    if asked.is_empty() {
        return heads;
    }
    let input: String = asked.iter().map(|(_, id)| format!("{id}\n")).collect();
    let mut batch = BatchHeads::new(&asked);
    // A failure keeps what was read before it.
    let _ = git.chunks(&["cat-file", "--batch"], input.as_bytes(), &mut |piece| {
        batch.feed(piece)
    });
    for (place, head) in batch.read {
        heads[place] = Some(head);
    }
    heads
}

/// Reads `git cat-file --batch` as it comes: "<id> <type> <size>\n",
/// the content and "\n" for each id asked, or "<id> missing\n". Only
/// the first `HEAD` bytes of a blob are kept: a large file is never held
/// whole. A blob counts once all its content came: output cut short
/// leaves the rest to read.
struct BatchHeads<'a> {
    asked: std::slice::Iter<'a, (usize, &'a str)>,
    reading: Reading,
    /// The header line read so far.
    line: Vec<u8>,
    /// The heads read, by their place in what was asked.
    read: Vec<(usize, Vec<u8>)>,
}

enum Reading {
    Header,
    Content {
        place: usize,
        id: String,
        blob: bool,
        left: usize,
        head: Vec<u8>,
    },
    /// The line feed after a content.
    End,
}

impl<'a> BatchHeads<'a> {
    fn new(asked: &'a [(usize, &'a str)]) -> BatchHeads<'a> {
        BatchHeads {
            asked: asked.iter(),
            reading: Reading::Header,
            line: Vec::new(),
            read: Vec::new(),
        }
    }

    /// Reads one more piece; `false` when nothing more is to be read.
    fn feed(&mut self, mut piece: &[u8]) -> bool {
        while !piece.is_empty() {
            match &mut self.reading {
                Reading::Header => {
                    let Some(end) = piece.iter().position(|byte| *byte == b'\n') else {
                        self.line.extend_from_slice(piece);
                        return true;
                    };
                    self.line.extend_from_slice(&piece[..end]);
                    piece = &piece[end + 1..];
                    let line = String::from_utf8_lossy(&self.line).into_owned();
                    self.line.clear();
                    let Some(&(place, id)) = self.asked.next() else {
                        return false;
                    };
                    let mut words = line.split(' ');
                    let (Some(_), Some(kind), Some(length)) =
                        (words.next(), words.next(), words.next())
                    else {
                        // Missing: no content follows.
                        continue;
                    };
                    let Ok(left) = length.parse::<usize>() else {
                        return false;
                    };
                    self.reading = Reading::Content {
                        place,
                        id: id.to_string(),
                        blob: kind == "blob",
                        left,
                        head: Vec::new(),
                    };
                    self.ended();
                }
                Reading::Content {
                    blob, left, head, ..
                } => {
                    let taken = (*left).min(piece.len());
                    if *blob {
                        let kept = HEAD.saturating_sub(head.len()).min(taken);
                        head.extend_from_slice(&piece[..kept]);
                    }
                    *left -= taken;
                    piece = &piece[taken..];
                    self.ended();
                }
                Reading::End => {
                    piece = &piece[1..];
                    self.reading = Reading::Header;
                }
            }
        }
        true
    }

    /// A content all read is kept, and its line feed is next.
    fn ended(&mut self) {
        if !matches!(self.reading, Reading::Content { left: 0, .. }) {
            return;
        }
        let Reading::Content {
            place,
            id,
            blob,
            head,
            ..
        } = std::mem::replace(&mut self.reading, Reading::End)
        else {
            return;
        };
        if blob {
            let mut kept = read_heads();
            if kept.len() >= MAX_HEADS_KEPT {
                kept.clear();
            }
            kept.insert(id, head.clone());
            self.read.push((place, head));
        }
    }
}

/// The most heads kept: about 5 MB.
const MAX_HEADS_KEPT: usize = 5_000;

/// The heads read from git so far, by blob id: an id names one content,
/// in any repository.
fn read_heads() -> std::sync::MutexGuard<'static, BTreeMap<String, Vec<u8>>> {
    static READ: std::sync::Mutex<BTreeMap<String, Vec<u8>>> =
        std::sync::Mutex::new(BTreeMap::new());
    READ.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// The sizes in bytes of the two sides of the files at `at`; `None` for a
/// side the file is not on.
fn sizes(
    git: &dyn Git,
    root: &Path,
    comparison: &Comparison,
    files: &[ChangedFile],
    at: &[usize],
) -> Vec<(Option<u64>, Option<u64>)> {
    let mut ids: Vec<&str> = Vec::new();
    for &index in at {
        let file = &files[index];
        ids.extend(file.old_id.as_deref());
        ids.extend(file.new_id.as_deref());
    }
    let mut known: BTreeMap<String, u64> = BTreeMap::new();
    if !ids.is_empty() {
        let input: String = ids.iter().map(|id| format!("{id}\n")).collect();
        if let Ok(output) = git.run_with_input(&["cat-file", "--batch-check"], input.as_bytes()) {
            for line in output.lines() {
                let mut words = line.split(' ');
                if let (Some(id), Some("blob"), Some(length)) =
                    (words.next(), words.next(), words.next())
                    && let Ok(length) = length.parse()
                {
                    known.insert(id.to_string(), length);
                }
            }
        }
    }
    at.iter()
        .map(|&index| {
            let file = &files[index];
            let of = |id: &Option<String>| id.as_ref().and_then(|id| known.get(id).copied());
            let new = if file.state == FileState::Deleted {
                None
            } else if on_disk(comparison) {
                fs::metadata(root.join(&file.path))
                    .ok()
                    .map(|metadata| metadata.len())
            } else {
                of(&file.new_id)
            };
            (of(&file.old_id), new)
        })
        .collect()
}

// MARK: The user's rules

/// Whether `pattern`, one of the user's rules, names the file at `path`.
///
/// Patterns read as in `.gitignore`, without negation: `*` and `?` stay
/// inside a name, `**` spans folders; a pattern with no slash names a
/// file or a folder at any depth (`*.md`, `docs`); one with a slash
/// starts at the repository's root (`Tests/data/*.json`); one ending
/// with a slash names folders only (`docs/`), and what they hold.
pub fn matches(pattern: &str, path: &str) -> bool {
    let pattern = pattern.trim();
    let folder_only = pattern.ends_with('/');
    let body = pattern.trim_end_matches('/');
    let anchored = body.contains('/');
    let body = body.trim_start_matches('/');
    if body.is_empty() {
        return false;
    }
    let names: Vec<&str> = path.split('/').collect();
    // The names a folder-only pattern may end on: every one but the file's.
    let folders = names.len() - 1;
    if !anchored {
        let within = if folder_only {
            &names[..folders]
        } else {
            &names[..]
        };
        return within.iter().any(|name| name_matches(body, name));
    }
    let parts: Vec<&str> = body.split('/').collect();
    // The pattern names the file, or a folder it is under.
    let most = if folder_only { folders } else { names.len() };
    (1..=most).any(|count| parts_match(&parts, &names[..count]))
}

/// Whether the pattern's parts name exactly these names; `**` stands for
/// any number of them.
fn parts_match(parts: &[&str], names: &[&str]) -> bool {
    match parts.split_first() {
        None => names.is_empty(),
        Some((&"**", rest)) => (0..=names.len()).any(|skip| parts_match(rest, &names[skip..])),
        Some((part, rest)) => match names.split_first() {
            Some((name, names)) => name_matches(part, name) && parts_match(rest, names),
            None => false,
        },
    }
}

/// Whether a pattern with no slash names `name`: `*` is any run of
/// characters, `?` any one.
fn name_matches(pattern: &str, name: &str) -> bool {
    let pattern: Vec<char> = pattern.chars().collect();
    let name: Vec<char> = name.chars().collect();
    // Where the last `*` was, and what it had taken then.
    let (mut at, mut read) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while read < name.len() {
        // A star first: a `*` in the name is not one to match it alone.
        if at < pattern.len() && pattern[at] == '*' {
            star = Some((at, read));
            at += 1;
        } else if at < pattern.len() && (pattern[at] == '?' || pattern[at] == name[read]) {
            at += 1;
            read += 1;
        } else if let Some((star_at, taken)) = star {
            at = star_at + 1;
            read = taken + 1;
            star = Some((star_at, taken + 1));
        } else {
            return false;
        }
    }
    pattern[at..].iter().all(|left| *left == '*')
}

/// The patterns "Hide files like this one" offers for a file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Proposals {
    /// The file alone, from the root.
    pub file: String,
    /// The folder it is in; `None` at the root.
    pub folder: Option<String>,
    /// Every file with its extension, and the extension (".md"); `None`
    /// for a name without one.
    pub kind: Option<(String, String)>,
}

impl Proposals {
    pub fn of(path: &str) -> Proposals {
        let (directory, name) = match path.rfind('/') {
            Some(slash) => (&path[..slash], &path[slash + 1..]),
            None => ("", path),
        };
        let kind = name
            .rsplit_once('.')
            .filter(|(start, end)| !start.is_empty() && !end.is_empty())
            .map(|(_, end)| (format!("*.{end}"), format!(".{end}")));
        Proposals {
            // A slash in front: the name alone would be found at any depth.
            file: if directory.is_empty() {
                format!("/{path}")
            } else {
                path.to_string()
            },
            folder: (!directory.is_empty()).then(|| format!("/{directory}/")),
            kind,
        }
    }

    /// The pattern proposed first: the file alone, the narrowest. A
    /// whole kind of file (`*.swift`) is for the user to choose.
    pub fn first(&self) -> &str {
        &self.file
    }
}

/// The file's content: `{"rules": ["*.md", "docs/"]}`.
#[derive(Debug, Default, Serialize, Deserialize)]
struct Stored {
    #[serde(default)]
    rules: Vec<String>,
}

/// The user's rules for one repository.
pub struct Rules {
    file: PathBuf,
    patterns: Vec<String>,
}

impl Rules {
    /// The rules of the repository whose git folder is `git_dir`, kept in
    /// its common git folder. A file missing or not understood means no
    /// rule.
    pub fn load(git_dir: &Path) -> Rules {
        let file = crate::store::shared(git_dir)
            .join("scry")
            .join("noise.json");
        let patterns = crate::store::read::<Stored>(&file)
            .unwrap_or_default()
            .rules;
        Rules { file, patterns }
    }

    /// The patterns, in the order they were added.
    pub fn patterns(&self) -> &[String] {
        &self.patterns
    }

    /// Adds `pattern`, unless it is empty or already a rule.
    pub fn add(&mut self, pattern: &str) -> io::Result<()> {
        let pattern = pattern.trim();
        self.change(|rules| {
            if !pattern.is_empty() && !rules.iter().any(|rule| rule == pattern) {
                rules.push(pattern.to_string());
            }
        })
    }

    pub fn remove(&mut self, pattern: &str) -> io::Result<()> {
        self.change(|rules| rules.retain(|rule| rule != pattern))
    }

    /// The file is read again first: another window may have written
    /// other rules since.
    fn change(&mut self, change: impl FnOnce(&mut Vec<String>)) -> io::Result<()> {
        // A file that cannot be read is not written over.
        self.patterns = crate::store::update(&self.file, |stored: &mut Stored| {
            change(&mut stored.rules);
            stored.rules.clone()
        })?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_noise_says_its_kind_without_why() {
        assert_eq!(
            Noise::new(Category::Lock, "lock file: known name").kind(),
            "lock file"
        );
        assert_eq!(
            Noise::new(Category::Rule, "your rule: *.md").kind(),
            "your rule"
        );
        assert_eq!(Noise::new(Category::Binary, "binary").kind(), "binary");
    }

    fn file(path: &str) -> ChangedFile {
        let (directory, name) = match path.rfind('/') {
            Some(slash) => (&path[..=slash], &path[slash + 1..]),
            None => ("", path),
        };
        ChangedFile {
            path: path.to_string(),
            old_path: None,
            name: name.to_string(),
            directory: directory.to_string(),
            state: FileState::Modified,
            binary: false,
            submodule: false,
            added: Some(3),
            removed: Some(1),
            group: None,
            partly_staged: false,
            old_id: Some(String::from("a")),
            new_id: Some(String::from("b")),
        }
    }

    fn named(path: &str) -> Option<(Category, String)> {
        by_name(&file(path), false, false).map(|noise| (noise.category, noise.reason))
    }

    /// A name or a place is enough for lock files, generated and vendored
    /// code; the reason says which.
    #[test]
    fn names_and_places_tell_noise() {
        let expected = [
            ("Cargo.lock", Category::Lock, "lock file: known name"),
            (
                "App.xcworkspace/xcshareddata/swiftpm/Package.resolved",
                Category::Lock,
                "lock file: known name",
            ),
            ("web/yarn.lock", Category::Lock, "lock file: known name"),
            (
                "dist/app.min.js",
                Category::Generated,
                "generated: minified",
            ),
            (
                "api/user.pb.go",
                Category::Generated,
                "generated: protocol buffers",
            ),
            (
                "Vendor/Yams/Parser.swift",
                Category::Vendored,
                "vendored: under Vendor/",
            ),
            (
                "web/node_modules/left-pad/index.js",
                Category::Vendored,
                "vendored: under web/node_modules/",
            ),
            (
                "ios/Pods/Yams/Parser.swift",
                Category::Vendored,
                "vendored: under ios/Pods/",
            ),
            (
                "Carthage/Checkouts/Yams/Parser.swift",
                Category::Vendored,
                "vendored: under Carthage/",
            ),
            (
                "tools/Third_Party/zlib/inflate.c",
                Category::Vendored,
                "vendored: under tools/Third_Party/",
            ),
        ];
        for (path, category, reason) in expected {
            assert_eq!(named(path), Some((category, reason.to_string())), "{path}");
        }
        for path in [
            "src/vendor.rs",
            "Sources/Sync/Queue.swift",
            // The project's own code and settings, under a name that is
            // elsewhere other people's code.
            "deploy/pods/api.yaml",
            "app/models/vendor/payout.rb",
            "services/api/vendor/lib.go",
            "carthage/notes.md",
            // Build settings, script phases and the files of each target.
            "App.xcodeproj/project.pbxproj",
        ] {
            assert_eq!(named(path), None, "{path}");
        }
    }

    /// `.gitattributes` is never noise: not for its place, not for a
    /// move, not for a rule of the user's.
    #[test]
    fn gitattributes_is_always_to_read() {
        let mut moved = file("vendor/.gitattributes");
        assert!(always_read(&moved));
        assert!(!always_read(&file("vendor/gitattributes.md")));
        moved.submodule = true;
        moved.name = String::from("Yams");
        assert!(always_read(&moved));
        let mut conflicted = file("src/queue.rs");
        assert!(!always_read(&conflicted));
        conflicted.state = FileState::Conflicted;
        assert!(always_read(&conflicted));
    }

    /// Data files among tests are test data; code among tests, data
    /// elsewhere and the files that set tests up are not.
    #[test]
    fn data_files_among_tests_are_test_data() {
        let expected = [
            ("Tests/data/case1.json", "test data: JSON under Tests/data/"),
            (
                "tests/fixtures/app/package.json",
                "test data: JSON under tests/fixtures/",
            ),
            (
                "spec/testdata/feed.xml",
                "test data: XML under spec/testdata/",
            ),
            ("tests/api/login.har", "test data: HAR under tests/"),
            ("AppTests/Home.ambr", "test data: snapshot under AppTests/"),
            (
                "web/src/__snapshots__/App.test.tsx.snap",
                "test data: snapshot under web/src/__snapshots__/",
            ),
            (
                "AppTests/Fixtures/user.yml",
                "test data: YAML under AppTests/Fixtures/",
            ),
            ("tests/data/names.txt", "test data: text under tests/data/"),
            (
                "pkg/sync/testdata/big.golden",
                "test data: golden file under pkg/sync/testdata/",
            ),
            ("tests/data/users.csv", "test data: CSV under tests/data/"),
            ("tests/data/users.tsv", "test data: TSV under tests/data/"),
        ];
        for (path, reason) in expected {
            assert_eq!(
                named(path),
                Some((Category::TestData, reason.to_string())),
                "{path}"
            );
        }
        for path in [
            "Tests/SyncTests.swift",
            "config/settings.json",
            "tests/package.json",
            "latest/data.json",
            "data/names.csv",
            "tests/pom.xml",
            "src/androidTest/AndroidManifest.xml",
            "tests/tsconfig.spec.json",
            "tests/cases.csv",
            "src/api/login.har",
            // What builds tests or sets them up, not what they read.
            "tests/CMakeLists.txt",
            "tests/requirements.txt",
            "tests/docker-compose.yml",
            "src/test/resources/application.yml",
        ] {
            assert_eq!(named(path), None, "{path}");
        }
    }

    /// A rename is noise only when the content is the same, and says
    /// where the file was.
    #[test]
    fn renames_with_the_same_content_are_noise() {
        let mut renamed = file("Sources/Sync/Retry.swift");
        renamed.state = FileState::Renamed;
        renamed.old_path = Some(String::from("Sources/Sync/Backoff.swift"));
        assert_eq!(by_name(&renamed, false, false), None);

        renamed.new_id = renamed.old_id.clone();
        assert_eq!(
            by_name(&renamed, false, false).map(|noise| noise.reason),
            Some(String::from("renamed from Backoff.swift, same content"))
        );

        renamed.old_path = Some(String::from("Sources/Net/Backoff.swift"));
        assert_eq!(
            by_name(&renamed, false, false).map(|noise| noise.reason),
            Some(String::from(
                "moved from Sources/Net/Backoff.swift, same content"
            ))
        );

        let mut mode = file("scripts/build.sh");
        mode.new_id = mode.old_id.clone();
        assert_eq!(
            by_name(&mode, false, false).map(|noise| (noise.category, noise.reason)),
            Some((
                Category::Unchanged,
                String::from("mode changed, same content")
            ))
        );

        // On disk nothing is hashed: the counts tell.
        mode.new_id = None;
        mode.added = Some(0);
        mode.removed = Some(0);
        assert!(by_name(&mode, false, false).is_some());
        mode.removed = Some(1);
        assert_eq!(by_name(&mode, false, false), None);
        mode.removed = Some(0);
        mode.added = Some(1);
        assert_eq!(by_name(&mode, false, false), None);
        mode.added = Some(0);
        mode.binary = true;
        assert_eq!(by_name(&mode, false, false), None);
        // Staged, then put back by hand: the index holds a change.
        mode.binary = false;
        mode.partly_staged = true;
        assert_eq!(by_name(&mode, false, false), None);
    }

    /// A git that only hands blobs over: each id's content is the id
    /// after a header, for the ids in `generated`. `cut` drops that many
    /// bytes from the end of what git writes.
    struct Blobs {
        generated: Vec<String>,
        cut: usize,
    }

    impl Git for Blobs {
        fn output(&self, _: &[&str]) -> Result<crate::git::GitOutput, crate::git::GitError> {
            unreachable!("nothing is asked without input")
        }

        fn output_with_input(
            &self,
            args: &[&str],
            input: &[u8],
        ) -> Result<crate::git::GitOutput, crate::git::GitError> {
            let mut stdout = Vec::new();
            if args == ["cat-file", "--batch"] {
                for id in String::from_utf8_lossy(input).lines() {
                    let content = if self.generated.iter().any(|known| known == id) {
                        format!("// DO NOT EDIT\n{id}")
                    } else {
                        format!("// By hand\n{id}")
                    };
                    stdout.extend(format!("{id} blob {}\n{content}\n", content.len()).bytes());
                }
                stdout.truncate(stdout.len() - self.cut);
            }
            Ok(crate::git::GitOutput {
                status: Some(0),
                stdout,
                stderr: String::new(),
            })
        }

        fn output_with_env(
            &self,
            _: &[&str],
            _: &[(&str, &str)],
        ) -> Result<crate::git::GitOutput, crate::git::GitError> {
            unreachable!("no environment is set")
        }

        /// In pieces of a few bytes, as a pipe may give them: a header
        /// or a content is split anywhere.
        fn chunks(
            &self,
            args: &[&str],
            input: &[u8],
            each: &mut dyn FnMut(&[u8]) -> bool,
        ) -> Result<(), crate::git::GitError> {
            let output = self.output_with_input(args, input)?;
            for piece in output.stdout.chunks(7) {
                if !each(piece) {
                    break;
                }
            }
            Ok(())
        }
    }

    fn with_old_id(path: &str, id: &str) -> ChangedFile {
        ChangedFile {
            old_id: Some(id.to_string()),
            ..file(path)
        }
    }

    fn classified(git: &Blobs, files: &[ChangedFile]) -> Vec<Option<String>> {
        let comparison = Comparison::Commits {
            old: String::from("main"),
            new: String::from("feature"),
        };
        classify(git, Path::new("/nowhere"), &comparison, files, &[])
            .into_iter()
            .map(|noise| noise.map(|noise| noise.reason))
            .collect()
    }

    /// The header read is the one the file had before the change: a
    /// file the change adds has none, whatever it says of itself.
    #[test]
    fn the_header_is_read_on_the_old_side() {
        let git = Blobs {
            generated: vec![String::from("old-side-1"), String::from("old-side-3")],
            cut: 0,
        };
        let mut added = with_old_id("src/added.rs", "old-side-3");
        added.state = FileState::Added;
        added.old_id = None;
        let mut attributes = with_old_id("api/.gitattributes", "old-side-1");
        attributes.name = String::from(".gitattributes");
        let files = [
            with_old_id("api/user.go", "old-side-1"),
            with_old_id("src/queue.rs", "old-side-2"),
            added,
            attributes,
        ];
        assert_eq!(
            classified(&git, &files),
            [
                Some(String::from("generated: its header says so")),
                None,
                None,
                None
            ]
        );
    }

    /// Every head read is kept for the next reading, not only the last
    /// one.
    #[test]
    fn heads_read_are_kept_for_the_next_reading() {
        let ids = ["kept-head-1", "kept-head-2"];
        let files: Vec<ChangedFile> = ids
            .iter()
            .map(|id| with_old_id(&format!("src/{id}.rs"), id))
            .collect();
        let git = Blobs {
            generated: Vec::new(),
            cut: 0,
        };
        classified(&git, &files);
        let kept: Vec<bool> = ids
            .iter()
            .map(|id| read_heads().contains_key(*id))
            .collect();
        read_heads().retain(|id, _| !id.starts_with("kept-head"));
        assert_eq!(kept, [true, true]);
    }

    /// Output cut short by git stops the reading: what was read counts,
    /// the rest is to read.
    #[test]
    fn output_cut_short_leaves_the_rest_to_read() {
        let ids = ["cut-short-1", "cut-short-2", "cut-short-3"];
        let files: Vec<ChangedFile> = ids
            .iter()
            .map(|id| with_old_id(&format!("src/{id}.rs"), id))
            .collect();
        let generated: Vec<String> = ids.iter().map(|id| id.to_string()).collect();
        let whole = "cut-short-3 blob 26\n// DO NOT EDIT\ncut-short-3\n".len();
        // The last line feed missing, the last blob, then its header too.
        for (cut, read) in [(1, 3), (2, 2), (whole, 2), (whole + 1, 2), (whole + 2, 1)] {
            let git = Blobs {
                generated: generated.clone(),
                cut,
            };
            let found = classified(&git, &files);
            assert_eq!(
                found.iter().filter(|noise| noise.is_some()).count(),
                read,
                "{cut} bytes short"
            );
            read_heads().retain(|id, _| !id.starts_with("cut-short"));
        }
    }

    /// On a very large change the first files' headers are read, not
    /// all of them.
    #[test]
    fn only_the_first_headers_are_read() {
        let count = MAX_HEADS + 2;
        let ids: Vec<String> = (0..count).map(|at| format!("many-{at}")).collect();
        let files: Vec<ChangedFile> = ids
            .iter()
            .map(|id| with_old_id(&format!("src/{id}.rs"), id))
            .collect();
        let git = Blobs {
            generated: ids,
            cut: 0,
        };
        let found = classified(&git, &files);
        assert!(found[..MAX_HEADS].iter().all(|noise| noise.is_some()));
        assert_eq!(found[MAX_HEADS..], [None, None]);
    }

    #[test]
    fn a_header_says_a_file_is_generated() {
        assert!(says_generated(
            b"// Code generated by protoc-gen-go. DO NOT EDIT.\n"
        ));
        assert!(says_generated(b"/* @generated by relay */"));
        assert!(!says_generated(b"// Generates the report.\nfn main() {}"));
        // Only the first bytes count.
        let mut late = vec![b' '; HEAD];
        late.extend_from_slice(b"DO NOT EDIT");
        assert!(!says_generated(&late));
    }

    /// A binary's sizes read in round units, as GitHub shows them.
    #[test]
    fn sizes_read_in_round_units() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(18_200), "18 KB");
        assert_eq!(size(2_400_000), "2.4 MB");
        assert_eq!(size(24_000_000), "24 MB");
        // Never four digits of bytes; kilobytes stay whole.
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1_000), "1 KB");
        assert_eq!(size(2_400), "2 KB");
        // Gigabytes are the largest unit: terabytes still read.
        assert_eq!(size(2_000_000_000_000), "2000 GB");
    }

    /// Patterns read as in `.gitignore`.
    #[test]
    fn patterns_name_files_as_gitignore_does() {
        let cases = [
            ("*.md", "CHANGELOG.md", true),
            ("*.md", "docs/offline.md", true),
            ("*.md", "docs/offline.mdx", false),
            ("docs/", "docs/offline.md", true),
            ("docs/", "web/docs/a/b.txt", true),
            ("docs/", "docs", false),
            ("/docs/", "web/docs/a.txt", false),
            ("/docs/", "docs/a.txt", true),
            ("/CHANGELOG.md", "CHANGELOG.md", true),
            ("/CHANGELOG.md", "docs/CHANGELOG.md", false),
            ("Tests/data/*.json", "Tests/data/case1.json", true),
            ("Tests/data/*.json", "Tests/data/deep/case1.json", false),
            ("Tests/**/*.json", "Tests/data/deep/case1.json", true),
            ("Tests/**/*.json", "Tests/case1.json", true),
            ("Tests/data", "Tests/data/case1.json", true),
            ("case?.json", "Tests/data/case1.json", true),
            ("case?.json", "Tests/data/case10.json", false),
            ("*lock*", "a/b/yarn.lock.bak", true),
            // A star in the name is a character like any other.
            ("*.txt", "*a.txt", true),
            ("a*c", "a*b*c", true),
            ("", "a", false),
            ("/", "a", false),
        ];
        for (pattern, path, expected) in cases {
            assert_eq!(matches(pattern, path), expected, "{pattern} on {path}");
        }
    }

    #[test]
    fn a_file_proposes_itself_first() {
        let root = Proposals::of("CHANGELOG.md");
        assert_eq!(root.first(), "/CHANGELOG.md");
        assert_eq!(root.file, "/CHANGELOG.md");
        assert_eq!(root.folder, None);
        assert_eq!(root.kind, Some((String::from("*.md"), String::from(".md"))));

        let nested = Proposals::of("Tests/data/case1.json");
        assert_eq!(nested.first(), "Tests/data/case1.json");
        assert_eq!(nested.file, "Tests/data/case1.json");
        assert_eq!(nested.folder.as_deref(), Some("/Tests/data/"));
        assert!(matches(
            nested.folder.as_deref().unwrap(),
            "Tests/data/case1.json"
        ));

        let plain = Proposals::of("Makefile");
        assert_eq!(plain.first(), "/Makefile");
        assert_eq!(Proposals::of(".gitignore").kind, None);
        // A hidden file has no extension, in a folder too.
        assert_eq!(Proposals::of("config/.env").kind, None);
    }

    /// Rules are kept under the git folder, in the order they were
    /// added, once each.
    #[test]
    fn rules_are_kept_per_repository() {
        let folder = tempfile::tempdir().unwrap();
        let mut rules = Rules::load(folder.path());
        assert!(rules.patterns().is_empty());
        rules.add("*.md").unwrap();
        rules.add(" docs/ ").unwrap();
        rules.add("*.md").unwrap();
        rules.add("  ").unwrap();
        assert_eq!(rules.patterns(), ["*.md", "docs/"]);

        // Another window's rule is kept.
        let mut other = Rules::load(folder.path());
        other.add("*.snap").unwrap();
        rules.remove("*.md").unwrap();
        assert_eq!(Rules::load(folder.path()).patterns(), ["docs/", "*.snap"]);
    }

    /// A rules file that is not understood means no rule, and is not
    /// written over: what it holds may be mended by hand.
    #[test]
    fn a_rules_file_not_understood_is_left_as_it_is() {
        let folder = tempfile::tempdir().unwrap();
        let file = folder.path().join("scry").join("noise.json");
        fs::create_dir_all(file.parent().unwrap()).unwrap();
        fs::write(&file, "{\"rules\": [\"*.md\", ").unwrap();
        let mut rules = Rules::load(folder.path());
        assert!(rules.patterns().is_empty());
        assert!(rules.add("*.snap").is_err());
        assert!(rules.remove("*.md").is_err());
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "{\"rules\": [\"*.md\", "
        );
    }
}
