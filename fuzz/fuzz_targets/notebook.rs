//! A notebook's three versions, cut from one text at lines of `---`,
//! merged cell by cell: merging never panics; what it writes is JSON, or
//! has its conflicts where the editor's view resolves them into JSON; and
//! a notebook merged with itself comes back the same when merged again.
#![no_main]

use libfuzzer_sys::fuzz_target;
use scry_core::conflict;
use scry_core::notebook::{self, Outputs, View};

/// Stands for `git merge-file`: one side's lines when the other kept the
/// base's, a conflict otherwise.
fn lines(base: &str, ours: &str, theirs: &str) -> Result<String, String> {
    Ok(if ours == theirs || theirs == base {
        ours.to_string()
    } else if ours == base {
        theirs.to_string()
    } else {
        format!("<<<<<<< ours\n{ours}||||||| base\n{base}=======\n{theirs}>>>>>>> theirs\n")
    })
}

/// Whether `text` is a notebook `merge` reads: JSON, whose numbers may be
/// beyond what a float holds, since they are written back as they were.
fn json(text: &str) -> bool {
    notebook::merge(text, text, text, Outputs::Ours, 7, &mut lines).is_ok()
}

fuzz_target!(|text: &str| {
    let mut versions = text.splitn(3, "\n---\n");
    let base = versions.next().unwrap_or("");
    let ours = versions.next().unwrap_or(base);
    let theirs = versions.next().unwrap_or(ours);
    for outputs in [Outputs::Ours, Outputs::Theirs, Outputs::Clear] {
        let Ok(merge) = notebook::merge(base, ours, theirs, outputs, 7, &mut lines) else {
            continue;
        };
        if merge.conflicts.is_empty() {
            assert!(json(&merge.text), "not JSON: {}", merge.text);
            let _ = notebook::finish(&merge.text);
            continue;
        }
        let segments = conflict::parse_with_marker_size(&merge.text, 7)
            .expect("the merged notebook's markers are read");
        assert!(notebook::editable(&segments));
        let view = View::of(&merge.text, &segments, 7)
            .expect("a merged notebook is shown as code")
            .with_ran(merge.ran.clone());
        assert!(view.in_cells());
        let count = conflict::conflicts(&segments).count();
        for ours in [true, false] {
            let sides: Vec<&str> = (0..count)
                .map(|conflict| view.side(conflict, ours).unwrap_or(""))
                .collect();
            let file = view.file(&sides).expect("one text for each conflict");
            assert!(json(&file), "not JSON: {file}");
        }
    }

    // Merged with itself: nothing to choose, and nothing more to change
    // the second time.
    if let Ok(once) = notebook::merge(ours, ours, ours, Outputs::Ours, 7, &mut lines) {
        assert!(once.conflicts.is_empty());
        let text = &once.text;
        let twice = notebook::merge(text, text, text, Outputs::Ours, 7, &mut lines)
            .expect("a merged notebook is a notebook");
        assert_eq!(&twice.text, text);
    }
});
