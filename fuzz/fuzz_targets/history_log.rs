//! What `git log --follow --raw --numstat -z` prints for one file, read
//! as the points of its history, on any text: reading never panics, and
//! each point names its file and its commit as git gave them. The same
//! for `git log -1` read as one commit with its message.
#![no_main]

use libfuzzer_sys::fuzz_target;
use scry_core::history;

fuzz_target!(|text: &str| {
    let head = text.split('\u{1f}').next().unwrap_or("");
    for point in history::parse_log(text, head) {
        assert!(!point.id.contains(['\u{1}', '\u{1f}', '\u{2}']));
        assert!(point.short_id().len() <= 7);
        assert!(text.contains(point.id.as_str()));
        assert!(text.contains(point.path.as_str()));
        if let Some(parent) = &point.parent {
            assert!(!parent.is_empty() && !parent.contains(' '));
        }
    }
    // The same text as one commit with its message.
    if let Some(commit) = history::parse_commit(text) {
        assert!(!commit.id.is_empty() && text.contains(commit.id.as_str()));
        assert!(commit.parents.iter().all(|parent| !parent.is_empty()));
        assert!(text.contains(commit.body.as_str()));
    }
});
