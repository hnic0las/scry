//! Git for the tests' own repositories: the commands that build them
//! never read the user's configuration (signing, hooks, templates, the
//! default branch) nor write to it.

use std::path::Path;
use std::process::{Command, Output};

fn run(dir: &Path, args: &[&str]) -> Output {
    Command::new("git")
        .current_dir(dir)
        // As settings, not in the environment: a test may name another
        // author with a `-c` of its own.
        .args(["-c", "user.name=Scry Test"])
        .args(["-c", "user.email=test@example.com"])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_EDITOR", "true")
        .output()
        .unwrap()
}

/// Runs git in `dir`, which must succeed, and returns what it printed.
pub(crate) fn git(dir: &Path, args: &[&str]) -> String {
    let output = run(dir, args);
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

/// Runs git in `dir` and tells whether it succeeded.
pub(crate) fn try_git(dir: &Path, args: &[&str]) -> bool {
    run(dir, args).status.success()
}
