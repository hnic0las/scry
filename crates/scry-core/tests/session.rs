//! Loading a merge session from the files `git mergetool` passes, with the
//! real `git merge-file`.

use std::fs;
use std::path::Path;

use scry_core::command::{Command, CommandError, Event};
use scry_core::git::{Git, GitCli};
use scry_core::resolution::CandidateKind;
use scry_core::session::{self, MergetoolFiles, Origin, SaveError};

fn choose(session: &mut session::MergeSession, candidate: CandidateKind) {
    session
        .apply(Command::Choose {
            conflict: 0,
            candidate,
        })
        .unwrap();
}

fn save(session: &mut session::MergeSession, overwrite: bool) -> Result<Vec<Event>, CommandError> {
    session.apply(Command::Save { overwrite })
}

/// Git in `dir`, with the user's and the system's configuration left out.
fn isolated_git(dir: &Path) -> GitCli {
    GitCli::new(dir.to_path_buf())
        .with_env("GIT_CONFIG_GLOBAL", "/dev/null")
        .with_env("GIT_CONFIG_NOSYSTEM", "1")
}

fn files(dir: &Path, base: &str, local: &str, remote: &str, merged: &str) -> MergetoolFiles {
    let files = MergetoolFiles {
        base: dir.join("file_BASE.txt"),
        local: dir.join("file_LOCAL.txt"),
        remote: dir.join("file_REMOTE.txt"),
        merged: dir.join("file.txt"),
    };
    fs::write(&files.base, base).unwrap();
    fs::write(&files.local, local).unwrap();
    fs::write(&files.remote, remote).unwrap();
    fs::write(&files.merged, merged).unwrap();
    files
}

/// A file in the `merge` style lacks the base; it is rebuilt from git's three versions
/// with the human labels, so the conflict can be classified.
#[test]
fn markers_without_base_are_rebuilt_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nend\n";
    let files = files(
        dir.path(),
        "base\nend\n",
        "ours\nend\n",
        "theirs\nend\n",
        merged,
    );

    let git = isolated_git(dir.path());
    let mut session = session::load(&git, &files, "main · rebase target", "Your commit").unwrap();
    assert!(session.rebuilt());
    assert_eq!(session.conflict_count(), 1);
    let conflict = session.conflict(0);
    assert_eq!(conflict.ours.label, "main · rebase target");
    assert_eq!(conflict.theirs.label, "Your commit");
    assert_eq!(conflict.base.as_ref().unwrap().text, "base\n");

    choose(&mut session, CandidateKind::Theirs);
    assert_eq!(session.merged_text().as_deref(), Some("theirs\nend\n"));
}

/// A file whose markers already show the base is kept as it is, so edits the user made
/// before launching the tool survive.
#[test]
fn markers_with_base_are_kept_as_they_are() {
    let dir = tempfile::tempdir().unwrap();
    // Edited by the user before launching: "end, edited".
    let merged =
        "<<<<<<< HEAD\nours\n||||||| base\nbase\n=======\ntheirs\n>>>>>>> other\nend, edited\n";
    let files = files(
        dir.path(),
        "base\nend\n",
        "ours\nend\n",
        "theirs\nend\n",
        merged,
    );

    let git = isolated_git(dir.path());
    let mut session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert_eq!(session.origin(), Origin::File);
    assert!(!session.rebuilt());
    choose(&mut session, CandidateKind::Ours);
    assert_eq!(
        session.merged_text().as_deref(),
        Some("ours\nend, edited\n")
    );
}

/// A file that is not UTF-8 is refused rather than corrupted by a lossy conversion.
#[test]
fn non_utf8_files_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let files = files(dir.path(), "a\n", "b\n", "c\n", "x\n");
    fs::write(&files.merged, [0xff, 0xfe, b'\n']).unwrap();
    let git = isolated_git(dir.path());
    let error = session::load(&git, &files, "ours", "theirs").err().unwrap();
    assert!(error.to_string().contains("not UTF-8"));
}

/// A `merge`-style file edited before launching the tool (one line fixed
/// outside the conflict) is used as it is, without the base: rebuilding
/// its conflicts from git's three versions would silently drop the edit.
#[test]
fn edited_markers_without_base_are_kept() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nend, edited\n";
    let files = files(
        dir.path(),
        "base\nend\n",
        "ours\nend\n",
        "theirs\nend\n",
        merged,
    );

    let git = isolated_git(dir.path());
    let mut session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert_eq!(session.origin(), Origin::EditedFile);
    assert!(session.conflict(0).base.is_none());
    choose(&mut session, CandidateKind::Theirs);
    assert_eq!(
        session.merged_text().as_deref(),
        Some("theirs\nend, edited\n")
    );
}

/// An edit inside one side of a conflict counts as much as one outside it: a `merge`-style
/// file whose theirs side was fixed by hand, or whose ours side was, is used as it is.
#[test]
fn an_edit_inside_one_side_is_kept() {
    let edited = [
        (
            "<<<<<<< HEAD\nours\n=======\ntheirs, fixed\n>>>>>>> other\nend\n",
            "theirs, fixed\nend\n",
        ),
        (
            "<<<<<<< HEAD\nours, fixed\n=======\ntheirs\n>>>>>>> other\nend\n",
            "ours, fixed\nend\n",
        ),
    ];
    for (merged, kept) in edited {
        let dir = tempfile::tempdir().unwrap();
        let files = files(
            dir.path(),
            "base\nend\n",
            "ours\nend\n",
            "theirs\nend\n",
            merged,
        );
        let git = isolated_git(dir.path());
        let mut session = session::load(&git, &files, "ours", "theirs").unwrap();
        assert_eq!(session.origin(), Origin::EditedFile, "{merged}");
        let candidate = if kept.starts_with("theirs") {
            CandidateKind::Theirs
        } else {
            CandidateKind::Ours
        };
        choose(&mut session, candidate);
        assert_eq!(session.merged_text().as_deref(), Some(kept));
    }
}

/// A file the user already resolved by hand (or rerere did) has no
/// conflict left; it is kept as it is instead of being rebuilt with the
/// conflicts back.
#[test]
fn file_without_conflicts_is_kept() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "ours and theirs, by hand\nend\n";
    let files = files(
        dir.path(),
        "base\nend\n",
        "ours\nend\n",
        "theirs\nend\n",
        merged,
    );

    let git = isolated_git(dir.path());
    let session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert_eq!(session.origin(), Origin::File);
    assert_eq!(session.conflict_count(), 0);
    assert_eq!(session.merged_text().as_deref(), Some(merged));
}

/// Markers git does not write, usually left by a partial edit, are
/// refused with a way out, rather than rebuilt over the user's work.
#[test]
fn malformed_markers_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "<<<<<<< HEAD\nours\nend\n";
    let files = files(dir.path(), "base\n", "ours\n", "theirs\n", merged);

    let git = isolated_git(dir.path());
    let error = session::load(&git, &files, "ours", "theirs").err().unwrap();
    assert!(error.to_string().contains("git checkout --merge"));
    assert_eq!(fs::read_to_string(&files.merged).unwrap(), merged);
}

/// The way out names the file from the repository's root, the form git takes there,
/// rather than a long absolute path through a temporary folder.
#[test]
fn malformed_markers_advice_names_the_file_from_the_root() {
    let dir = tempfile::tempdir().unwrap();
    let git = isolated_git(dir.path());
    git.run(&["init", "--quiet"]).unwrap();
    let files = files(
        dir.path(),
        "base\n",
        "ours\n",
        "theirs\n",
        "<<<<<<< HEAD\nours\n",
    );

    let error = session::load(&git, &files, "ours", "theirs").err().unwrap();
    assert!(
        error
            .to_string()
            .contains("`git checkout --merge -- file.txt` at the repository's root"),
        "{error}"
    );
}

/// Saving writes the result only over the file as it was read: a file
/// changed meanwhile (resolved in another editor, an aborted rebase) is
/// left alone unless the user says to overwrite it, and a deleted file is
/// not recreated behind their back.
#[test]
fn save_refuses_a_file_changed_on_disk() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "<<<<<<< HEAD\nours\n||||||| base\nbase\n=======\ntheirs\n>>>>>>> other\n";
    let files = files(dir.path(), "base\n", "ours\n", "theirs\n", merged);
    let git = isolated_git(dir.path());
    let mut session = session::load(&git, &files, "ours", "theirs").unwrap();

    assert!(matches!(
        save(&mut session, false),
        Err(CommandError::Save(SaveError::Unresolved(1)))
    ));
    choose(&mut session, CandidateKind::Theirs);

    fs::write(&files.merged, "resolved elsewhere\n").unwrap();
    assert!(matches!(
        save(&mut session, false),
        Err(CommandError::Save(SaveError::ChangedOnDisk(_)))
    ));
    assert_eq!(
        fs::read_to_string(&files.merged).unwrap(),
        "resolved elsewhere\n"
    );

    fs::remove_file(&files.merged).unwrap();
    assert!(matches!(
        save(&mut session, false),
        Err(CommandError::Save(SaveError::ChangedOnDisk(_)))
    ));
    assert!(!files.merged.exists());

    assert_eq!(save(&mut session, true).unwrap(), vec![Event::Saved]);
    assert_eq!(fs::read_to_string(&files.merged).unwrap(), "theirs\n");
    // What Scry wrote is now the file as read: saving again is fine.
    save(&mut session, false).unwrap();
}

/// A file whose `conflict-marker-size` attribute is set (it holds lines of
/// `=======` itself) is read with that size, and its conflicts are rebuilt
/// with it; read with the default size, it would have no conflict at all.
#[test]
fn marker_size_comes_from_the_attributes() {
    let dir = tempfile::tempdir().unwrap();
    let init = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["init", "--quiet"])
        .current_dir(dir.path())
        .status()
        .unwrap();
    assert!(init.success());
    fs::write(
        dir.path().join(".gitattributes"),
        "*.txt conflict-marker-size=10\n",
    )
    .unwrap();
    let merged = "<<<<<<<<<< ours\nours\n==========\ntheirs\n>>>>>>>>>> theirs\nend\n";
    let files = files(
        dir.path(),
        "base\nend\n",
        "ours\nend\n",
        "theirs\nend\n",
        merged,
    );

    let git = isolated_git(dir.path());
    let session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert_eq!(session.conflict_count(), 1);
    assert_eq!(session.origin(), Origin::Rebuilt);
    assert_eq!(session.conflict(0).base.as_ref().unwrap().text, "base\n");
}

/// git adds a line break to both sides of a conflict at the end of a file, so a file
/// without a final line break would gain one on every merge, a noisy diff on that line.
/// The side taken decides, read from git's own versions of the file.
#[test]
fn a_file_without_a_final_line_break_keeps_it() {
    let dir = tempfile::tempdir().unwrap();
    // As git writes it: a line break after each side.
    let merged = "a\n<<<<<<< ours\nours\n||||||| base\nb\n=======\ntheirs\n>>>>>>> theirs\n";
    let files = files(dir.path(), "a\nb", "a\nours", "a\ntheirs\n", merged);
    let git = isolated_git(dir.path());

    let mut session = session::load(&git, &files, "ours", "theirs").unwrap();
    choose(&mut session, CandidateKind::Ours);
    assert_eq!(session.merged_text().as_deref(), Some("a\nours"));
    choose(&mut session, CandidateKind::Theirs);
    assert_eq!(session.merged_text().as_deref(), Some("a\ntheirs\n"));
    choose(&mut session, CandidateKind::TheirsThenOurs);
    assert_eq!(session.merged_text().as_deref(), Some("a\ntheirs\nours"));
}

/// git does not escape a side's `=======` line (a Markdown heading underline), so the
/// markers it writes cannot be read back. While the file is as git wrote it, the
/// conflict is rebuilt with longer markers instead of refusing to open the file.
#[test]
fn a_conflict_with_a_separator_line_is_rebuilt_with_longer_markers() {
    let dir = tempfile::tempdir().unwrap();
    let base = "# Title\n";
    let local = "# Title\n\nSummary\n=======\nours\n";
    let remote = "# Title\n\nLicense\n=======\ntheirs\n";
    let files = files(dir.path(), base, local, remote, "");
    let git = isolated_git(dir.path());
    let written = git_merge_file(dir.path());
    fs::write(&files.merged, &written).unwrap();

    let mut session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert!(session.rebuilt());
    assert_eq!(session.conflict_count(), 1);
    choose(&mut session, CandidateKind::OursThenTheirs);
    assert_eq!(
        session.merged_text().as_deref(),
        Some("# Title\n\nSummary\n=======\nours\nLicense\n=======\ntheirs\n")
    );

    // Edited since git wrote it: refused as before, never rebuilt over, whether a line was
    // added or a line changed beyond the first seven characters, as long as markers.
    fs::write(&files.merged, format!("{written}edited\n")).unwrap();
    assert!(session::load(&git, &files, "ours", "theirs").is_err());
    let changed = written.replacen("Summary\n", "Summary, edited\n", 1);
    assert_ne!(changed, written);
    fs::write(&files.merged, changed).unwrap();
    assert!(session::load(&git, &files, "ours", "theirs").is_err());
}

/// The rebuilt markers are longer than the longest marker-like line of any version, not
/// only than git's: a side holding both `=======` and `========` is still read back.
#[test]
fn rebuilt_markers_outgrow_the_longest_separator_line() {
    let dir = tempfile::tempdir().unwrap();
    let base = "# Title\n";
    let local = "# Title\n\nSummary\n=======\nours\n========\n";
    let remote = "# Title\n\nLicense\n=======\ntheirs\n";
    let files = files(dir.path(), base, local, remote, "");
    let git = isolated_git(dir.path());
    fs::write(&files.merged, git_merge_file(dir.path())).unwrap();

    let mut session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert!(session.rebuilt());
    assert_eq!(session.conflict_count(), 1);
    choose(&mut session, CandidateKind::Ours);
    assert_eq!(session.merged_text().as_deref(), Some(local));
}

/// The merged file as `git merge-file` writes it from the `files` helper's versions.
fn git_merge_file(dir: &Path) -> String {
    let output = std::process::Command::new("git")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .current_dir(dir)
        .args([
            "merge-file",
            "-p",
            "file_LOCAL.txt",
            "file_BASE.txt",
            "file_REMOTE.txt",
        ])
        .output()
        .unwrap();
    String::from_utf8(output.stdout).unwrap()
}

/// A rebuilt session shows each conflict at its line in the file, not in the rebuilt text,
/// which has a base section the file lacks: the line leads to it in another editor.
#[test]
fn rebuilt_conflicts_start_where_the_file_has_them() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "a\n<<<<<<< HEAD\nX\n=======\nZ\n>>>>>>> other\nb\nc\nd\nf\ng\nh\n\
                  <<<<<<< HEAD\nY\n=======\nW\n>>>>>>> other\ne\n";
    let files = files(
        dir.path(),
        "a\n1\nb\nc\nd\nf\ng\nh\n2\ne\n",
        "a\nX\nb\nc\nd\nf\ng\nh\nY\ne\n",
        "a\nZ\nb\nc\nd\nf\ng\nh\nW\ne\n",
        merged,
    );
    let git = isolated_git(dir.path());
    let session = session::load(&git, &files, "ours", "theirs").unwrap();
    assert!(session.rebuilt());
    let lines: Vec<usize> = (0..2)
        .map(|index| session.analysis(index).start_line)
        .collect();
    assert_eq!(lines, [2, 13]);
}

/// git that answers `merge-file` with a given exit code and real git otherwise.
struct MergeFileExits {
    git: GitCli,
    code: Option<i32>,
}

impl Git for MergeFileExits {
    fn output(&self, args: &[&str]) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
        let mut output = self.git.output(args)?;
        if args.first() == Some(&"merge-file") {
            output.status = self.code;
        }
        Ok(output)
    }

    fn output_with_input(
        &self,
        args: &[&str],
        input: &[u8],
    ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
        self.git.output_with_input(args, input)
    }

    fn output_with_env(
        &self,
        args: &[&str],
        env: &[(&str, &str)],
    ) -> Result<scry_core::git::GitOutput, scry_core::git::GitError> {
        self.git.output_with_env(args, env)
    }
}

/// `git merge-file` exits with its number of conflicts, at most 127; any other code
/// (a binary file, a crash, a signal) is a failure, never a merged text to show.
#[test]
fn a_failed_merge_file_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    let merged = "<<<<<<< HEAD\nours\n=======\ntheirs\n>>>>>>> other\nend\n";
    let files = files(
        dir.path(),
        "base\nend\n",
        "ours\nend\n",
        "theirs\nend\n",
        merged,
    );
    let git = |code| MergeFileExits {
        git: isolated_git(dir.path()),
        code,
    };
    assert!(session::load(&git(Some(1)), &files, "ours", "theirs").is_ok());
    assert!(session::load(&git(Some(127)), &files, "ours", "theirs").is_ok());
    for code in [Some(128), Some(255), Some(-1), None] {
        let error = session::load(&git(code), &files, "ours", "theirs").err();
        assert!(
            matches!(error, Some(session::LoadError::Git(_))),
            "{code:?}: {error:?}"
        );
    }
}

/// A notebook's file opened as plain text, its conflicts in its cells'
/// sources as Scry's cell merge writes them, is saved with those sources
/// ending as Jupyter writes them; another file is saved as resolved.
#[test]
fn a_notebook_saved_as_plain_text_ends_its_cells_as_jupyter_does() {
    let text = "{\n \"cells\": [\n  {\n   \"cell_type\": \"code\",\n   \"execution_count\": null,\n   \"id\": \"a\",\n   \"metadata\": {},\n   \"outputs\": [],\n   \"source\": [\n<<<<<<< ours\n    \"x = 2\\n\",\n=======\n    \"x = 3\\n\",\n>>>>>>> theirs\n    \"\"\n   ]\n  }\n ],\n \"metadata\": {},\n \"nbformat\": 4,\n \"nbformat_minor\": 5\n}\n";
    let ours = text
        .replace("<<<<<<< ours\n", "")
        .replace("=======\n    \"x = 3\\n\",\n>>>>>>> theirs\n", "");
    let dir = tempfile::tempdir().unwrap();
    for (name, expected) in [
        (
            "study.ipynb",
            ours.replace("\"x = 2\\n\",\n    \"\"\n", "\"x = 2\"\n"),
        ),
        ("study.json", ours.clone()),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, text).unwrap();
        let mut session = session::MergeSession::from_text(text, None)
            .unwrap()
            .with_file(path.clone());
        assert!(!session.shows_notebook());
        choose(&mut session, CandidateKind::Ours);
        save(&mut session, false).unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), expected, "{name}");
    }
}
