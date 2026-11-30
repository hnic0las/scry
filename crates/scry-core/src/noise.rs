//! The noise of a change: the files a reviewer rarely has to read (lock
//! files, generated and vendored code, test data, renames that change
//! nothing, binaries) and the ones the user's own rules name.
//!
//! Nothing here guesses: every file comes with the reason it was found,
//! from its name, its place, git's attributes or its first lines. The
//! user's rules are patterns kept per repository, in one file under the
//! git folder, so nothing is written to the working folder.

use std::collections::BTreeMap;
use std::fs;
use std::io::{self, Read};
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
    fn new(category: Category, reason: impl Into<String>) -> Noise {
        Noise {
            category,
            reason: reason.into(),
        }
    }
}

/// How much of a file is read to find a "generated" header.
const HEAD: usize = 1_000;

/// Above this many files left to read, headers are not looked for: the
/// list must stay quick on a very large change.
const MAX_HEADS: usize = 1_500;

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
    let attributes = attributes(git, files);
    let mut found: Vec<Option<Noise>> = files
        .iter()
        .map(|file| {
            if file.submodule || file.state == FileState::Conflicted {
                return None;
            }
            let (generated, vendored) = attributes
                .get(file.path.as_str())
                .copied()
                .unwrap_or_default();
            by_name(file, generated, vendored)
        })
        .collect();

    // The files nothing named yet may say it themselves, in a header.
    let unread: Vec<usize> = (0..files.len())
        .filter(|&at| {
            let file = &files[at];
            found[at].is_none()
                && !file.binary
                && !file.submodule
                && file.state != FileState::Conflicted
        })
        .collect();
    if unread.len() <= MAX_HEADS {
        let heads = heads(git, root, comparison, files, &unread);
        for (at, head) in unread.iter().zip(heads) {
            if head.is_some_and(|head| says_generated(&head)) {
                found[*at] = Some(Noise::new(
                    Category::Generated,
                    "generated: its header says so",
                ));
            }
        }
    }

    let binary: Vec<usize> = (0..files.len())
        .filter(|&at| found[at].is_none() && files[at].binary && !files[at].submodule)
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
        if found[at].is_some() || file.submodule || file.state == FileState::Conflicted {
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
    if name == "project.pbxproj" {
        return Some("Xcode project file");
    }
    ENDS.iter()
        .find(|(end, _)| name.ends_with(end))
        .map(|(_, kind)| *kind)
}

/// The folder of other people's code `directory` is under, with its
/// trailing slash.
fn vendor_folder(directory: &str) -> Option<String> {
    const FOLDERS: [&str; 7] = [
        "vendor",
        "node_modules",
        "pods",
        "carthage",
        "third_party",
        "third-party",
        "bower_components",
    ];
    let mut end = 0;
    for part in directory.split_inclusive('/') {
        end += part.len();
        let name = part.trim_end_matches('/').to_lowercase();
        if FOLDERS.contains(&name.as_str()) {
            return Some(directory[..end].to_string());
        }
    }
    None
}

/// "test data: JSON under Tests/data/" for a data file among tests.
fn test_data(file: &ChangedFile) -> Option<String> {
    // Files that set tests up, not what they read.
    const SETTINGS: [&str; 4] = [
        "package.json",
        "tsconfig.json",
        "jest.config.json",
        "pubspec.yaml",
    ];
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
    if SETTINGS.contains(&file.name.as_str()) {
        return None;
    }
    // Text and YAML among tests are often what builds or sets them up
    // (CMakeLists.txt, requirements.txt, application.yml, a compose
    // file): they are data only in a folder made for data.
    let data_only = matches!(kind, "text" | "YAML");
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
        // The new side is on disk, not hashed: the counts tell.
        _ => !file.binary && file.added == Some(0) && file.removed == Some(0),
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
/// them). The attributes are those of the working folder.
fn attributes<'a>(git: &dyn Git, files: &'a [ChangedFile]) -> BTreeMap<&'a str, (bool, bool)> {
    let mut marked = BTreeMap::new();
    if files.is_empty() {
        return marked;
    }
    let mut input = Vec::new();
    for file in files {
        input.extend_from_slice(file.path.as_bytes());
        input.push(0);
    }
    let Ok(output) = git.run_with_input(
        &[
            "check-attr",
            "-z",
            "--stdin",
            "linguist-generated",
            "linguist-vendored",
        ],
        &input,
    ) else {
        return marked;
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

/// Whether the new side of `comparison` is the file on disk.
fn on_disk(comparison: &Comparison) -> bool {
    matches!(
        comparison,
        Comparison::WorkingCopy { .. } | Comparison::Unstaged
    )
}

/// The first bytes of the files at `at`: of their new side, or of the
/// old one for a deleted file. `None` for a file that could not be read.
fn heads(
    git: &dyn Git,
    root: &Path,
    comparison: &Comparison,
    files: &[ChangedFile],
    at: &[usize],
) -> Vec<Option<Vec<u8>>> {
    let mut heads: Vec<Option<Vec<u8>>> = vec![None; at.len()];
    // What git holds is read in one run, by id.
    let mut asked: Vec<(usize, &str)> = Vec::new();
    for (place, &index) in at.iter().enumerate() {
        let file = &files[index];
        if file.state != FileState::Deleted && on_disk(comparison) {
            heads[place] = disk_head(&root.join(&file.path));
            continue;
        }
        let id = match file.state {
            FileState::Deleted => file.old_id.as_deref(),
            _ => file.new_id.as_deref(),
        };
        let Some(id) = id else { continue };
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
    let Ok(output) = git.output_with_input(&["cat-file", "--batch"], input.as_bytes()) else {
        return heads;
    };
    // "<id> <type> <size>\n<content>\n" for each, or "<id> missing\n".
    let bytes = output.stdout;
    let mut from = 0;
    for (place, id) in asked {
        let Some(line_end) = bytes[from..].iter().position(|byte| *byte == b'\n') else {
            break;
        };
        let line = String::from_utf8_lossy(&bytes[from..from + line_end]).into_owned();
        from += line_end + 1;
        let mut words = line.split(' ');
        let (Some(_), Some(kind), Some(length)) = (words.next(), words.next(), words.next()) else {
            // Missing: no content follows.
            continue;
        };
        let Ok(length) = length.parse::<usize>() else {
            break;
        };
        if from + length > bytes.len() {
            break;
        }
        if kind == "blob" {
            let head = bytes[from..from + length.min(HEAD)].to_vec();
            let mut read = read_heads();
            if read.len() >= MAX_HEADS_KEPT {
                read.clear();
            }
            read.insert(id.to_string(), head.clone());
            heads[place] = Some(head);
        }
        from += length + 1;
    }
    heads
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

fn disk_head(path: &Path) -> Option<Vec<u8>> {
    let metadata = fs::symlink_metadata(path).ok()?;
    if !metadata.is_file() {
        return None;
    }
    let mut head = Vec::with_capacity(HEAD);
    fs::File::open(path)
        .ok()?
        .take(HEAD as u64)
        .read_to_end(&mut head)
        .ok()?;
    Some(head)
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
        if at < pattern.len() && (pattern[at] == '?' || pattern[at] == name[read]) {
            at += 1;
            read += 1;
        } else if at < pattern.len() && pattern[at] == '*' {
            star = Some((at, read));
            at += 1;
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

    /// The pattern proposed first: the kind of file, or the file alone.
    pub fn first(&self) -> &str {
        match &self.kind {
            Some((pattern, _)) => pattern,
            None => &self.file,
        }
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
    /// The rules of the repository whose git folder is `git_dir`. A file
    /// missing or not understood means no rule.
    pub fn load(git_dir: &Path) -> Rules {
        let file = git_dir.join("scry").join("noise.json");
        let patterns = read(&file).rules;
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
        let mut stored: Stored = crate::agent_review::read_stored(&self.file)?;
        change(&mut stored.rules);
        self.patterns = stored.rules.clone();
        if let Some(folder) = self.file.parent() {
            fs::create_dir_all(folder)?;
        }
        // Written beside, then moved: a reader never sees half a file.
        crate::session::write_atomically(&self.file, &serde_json::to_string_pretty(&stored)?)
    }
}

fn read(file: &Path) -> Stored {
    fs::read(file)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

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
                "App.xcodeproj/project.pbxproj",
                Category::Generated,
                "generated: Xcode project file",
            ),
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
        ];
        for (path, category, reason) in expected {
            assert_eq!(named(path), Some((category, reason.to_string())), "{path}");
        }
        assert_eq!(named("src/vendor.rs"), None);
        assert_eq!(named("Sources/Sync/Queue.swift"), None);
    }

    /// Data files among tests are test data; code among tests, data
    /// elsewhere and the files that set tests up are not.
    #[test]
    fn data_files_among_tests_are_test_data() {
        let expected = [
            ("Tests/data/case1.json", "test data: JSON under Tests/"),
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

    #[test]
    fn sizes_read_in_round_units() {
        assert_eq!(size(512), "512 B");
        assert_eq!(size(18_200), "18 KB");
        assert_eq!(size(2_400_000), "2.4 MB");
        assert_eq!(size(24_000_000), "24 MB");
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
            ("", "a", false),
            ("/", "a", false),
        ];
        for (pattern, path, expected) in cases {
            assert_eq!(matches(pattern, path), expected, "{pattern} on {path}");
        }
    }

    #[test]
    fn a_file_proposes_its_kind_first() {
        let root = Proposals::of("CHANGELOG.md");
        assert_eq!(root.first(), "*.md");
        assert_eq!(root.file, "/CHANGELOG.md");
        assert_eq!(root.folder, None);
        assert_eq!(root.kind, Some((String::from("*.md"), String::from(".md"))));

        let nested = Proposals::of("Tests/data/case1.json");
        assert_eq!(nested.file, "Tests/data/case1.json");
        assert_eq!(nested.folder.as_deref(), Some("/Tests/data/"));
        assert!(matches(
            nested.folder.as_deref().unwrap(),
            "Tests/data/case1.json"
        ));

        let plain = Proposals::of("Makefile");
        assert_eq!(plain.first(), "/Makefile");
        assert_eq!(Proposals::of(".gitignore").kind, None);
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
}
