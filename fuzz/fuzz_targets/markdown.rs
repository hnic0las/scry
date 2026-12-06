//! A conversation's Markdown on GitHub, read as the blocks the app draws,
//! on any text: reading never panics, headings stay within GitHub's six
//! levels, a link is never empty, and each colour of a code line falls
//! inside that line on whole characters, as Swift slices it.
#![no_main]

use libfuzzer_sys::fuzz_target;
use scry_core::markdown::{self, Inline, Kind};

fn check(inlines: &[Inline]) {
    for inline in inlines {
        if let Some(link) = &inline.link {
            assert!(!link.is_empty());
        }
    }
}

fuzz_target!(|text: &str| {
    for page in [None, Some("https://github.com/owner/repo/pull/1")] {
        for block in markdown::blocks(text, page) {
            match &block.kind {
                Kind::Paragraph(inlines) => check(inlines),
                Kind::Heading { level, text } => {
                    assert!((1..=6).contains(level));
                    check(text);
                }
                Kind::Code { lines, .. } => {
                    for line in lines {
                        for span in &line.spans {
                            assert!(span.start <= span.end && span.end <= line.text.len());
                            assert!(line.text.is_char_boundary(span.start));
                            assert!(line.text.is_char_boundary(span.end));
                        }
                    }
                }
                Kind::Table { rows, .. } => rows.iter().flatten().for_each(|cell| check(cell)),
                Kind::Suggestion { .. } | Kind::Rule => {}
            }
        }
    }
});
