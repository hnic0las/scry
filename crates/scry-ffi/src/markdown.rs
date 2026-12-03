//! Markdown read by the core into blocks the app only draws.

use scry_core::markdown::{self, Align, Block, Inline, Kind, Marker};

use crate::{Span, span};

/// A run of text with one style.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownInline {
    pub text: String,
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
    /// It stands for an image, which is never fetched: `text` is what
    /// the image says, `link` where it is.
    pub image: bool,
}

/// One line of a code block, with its colour roles in UTF-8 bytes.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownCodeLine {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MarkdownAlign {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq, uniffi::Enum)]
pub enum MarkdownKind {
    Paragraph {
        text: Vec<MarkdownInline>,
    },
    /// `level` from 1 to 6.
    Heading {
        level: u8,
        text: Vec<MarkdownInline>,
    },
    /// `language` as the fence names it, empty when it names none.
    Code {
        language: String,
        lines: Vec<MarkdownCodeLine>,
    },
    /// GitHub's suggested change: the lines that would replace those the
    /// comment is on; none to delete them.
    Suggestion {
        lines: Vec<String>,
    },
    /// Rows of cells, each a run of inlines; the first row is the head.
    Table {
        alignments: Vec<MarkdownAlign>,
        rows: Vec<Vec<Vec<MarkdownInline>>>,
    },
    Rule,
}

/// The mark of a list item, on its first block.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MarkdownMarker {
    Bullet,
    Number { number: u64 },
    Task { done: bool },
}

/// A block where it stands: in how many quotes and list items.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct MarkdownBlock {
    pub kind: MarkdownKind,
    pub quotes: u32,
    pub depth: u32,
    pub marker: Option<MarkdownMarker>,
}

/// The blocks of a Markdown text, as GitHub shows a comment. `page` is
/// a GitHub page of the repository (the pull request, a comment): with
/// it, `@login` and `#123` are links.
#[uniffi::export]
pub fn markdown(text: String, page: Option<String>) -> Vec<MarkdownBlock> {
    markdown::blocks(&text, page.as_deref())
        .into_iter()
        .map(block)
        .collect()
}

fn block(block: Block) -> MarkdownBlock {
    MarkdownBlock {
        kind: match block.kind {
            Kind::Paragraph(text) => MarkdownKind::Paragraph {
                text: inlines(text),
            },
            Kind::Heading { level, text } => MarkdownKind::Heading {
                level,
                text: inlines(text),
            },
            Kind::Code { language, lines } => MarkdownKind::Code {
                language,
                lines: lines
                    .into_iter()
                    .map(|line| MarkdownCodeLine {
                        text: line.text,
                        spans: line.spans.into_iter().map(span).collect(),
                    })
                    .collect(),
            },
            Kind::Suggestion { lines } => MarkdownKind::Suggestion { lines },
            Kind::Table { alignments, rows } => MarkdownKind::Table {
                alignments: alignments
                    .into_iter()
                    .map(|alignment| match alignment {
                        Align::None => MarkdownAlign::None,
                        Align::Left => MarkdownAlign::Left,
                        Align::Center => MarkdownAlign::Center,
                        Align::Right => MarkdownAlign::Right,
                    })
                    .collect(),
                rows: rows
                    .into_iter()
                    .map(|row| row.into_iter().map(inlines).collect())
                    .collect(),
            },
            Kind::Rule => MarkdownKind::Rule,
        },
        quotes: block.quotes,
        depth: block.depth,
        marker: block.marker.map(|marker| match marker {
            Marker::Bullet => MarkdownMarker::Bullet,
            Marker::Number(number) => MarkdownMarker::Number { number },
            Marker::Task { done } => MarkdownMarker::Task { done },
        }),
    }
}

fn inlines(inlines: Vec<Inline>) -> Vec<MarkdownInline> {
    inlines
        .into_iter()
        .map(|inline| MarkdownInline {
            text: inline.text,
            strong: inline.style.strong,
            emphasis: inline.style.emphasis,
            strike: inline.style.strike,
            code: inline.style.code,
            link: inline.link,
            image: inline.image,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::SyntaxRole;

    #[test]
    fn every_kind_of_block_crosses_with_what_it_holds() {
        let text = "# Title\n\n> - [x] **done** ~~*not*~~ `x` [l](https://x.dev) ![i](https://x.dev/i.png)\n\n\
                    3. three\n\n```rust\nfn a() {}\n```\n\n```suggestion\nb\n```\n\n\
                    | a | b | c | d |\n|---|:-:|:--|--:|\n| 1 | 2 | 3 | 4 |\n\n---";
        let read = markdown(
            text.to_string(),
            Some(String::from("https://github.com/o/r/pull/1")),
        );
        let plain = |text: &str| MarkdownInline {
            text: text.to_string(),
            strong: false,
            emphasis: false,
            strike: false,
            code: false,
            link: None,
            image: false,
        };
        assert_eq!(
            read[0],
            MarkdownBlock {
                kind: MarkdownKind::Heading {
                    level: 1,
                    text: vec![plain("Title")]
                },
                quotes: 0,
                depth: 0,
                marker: None,
            }
        );
        assert_eq!(
            read[1],
            MarkdownBlock {
                kind: MarkdownKind::Paragraph {
                    text: vec![
                        MarkdownInline {
                            strong: true,
                            ..plain("done")
                        },
                        plain(" "),
                        MarkdownInline {
                            strike: true,
                            emphasis: true,
                            ..plain("not")
                        },
                        plain(" "),
                        MarkdownInline {
                            code: true,
                            ..plain("x")
                        },
                        plain(" "),
                        MarkdownInline {
                            link: Some(String::from("https://x.dev")),
                            ..plain("l")
                        },
                        plain(" "),
                        MarkdownInline {
                            link: Some(String::from("https://x.dev/i.png")),
                            image: true,
                            ..plain("i")
                        },
                    ]
                },
                quotes: 1,
                depth: 1,
                marker: Some(MarkdownMarker::Task { done: true }),
            }
        );
        assert_eq!(read[2].marker, Some(MarkdownMarker::Number { number: 3 }));
        assert_eq!(read[2].depth, 1);
        let MarkdownKind::Code { language, lines } = &read[3].kind else {
            panic!("not code: {:?}", read[3]);
        };
        assert_eq!(language, "rust");
        assert_eq!(lines[0].text, "fn a() {}");
        assert!(
            lines[0]
                .spans
                .iter()
                .any(|span| span.role == SyntaxRole::Keyword && span.start == 0 && span.end == 2)
        );
        assert_eq!(
            read[4].kind,
            MarkdownKind::Suggestion {
                lines: vec![String::from("b")]
            }
        );
        let MarkdownKind::Table { alignments, rows } = &read[5].kind else {
            panic!("not a table: {:?}", read[5]);
        };
        assert_eq!(
            alignments,
            &[
                MarkdownAlign::None,
                MarkdownAlign::Center,
                MarkdownAlign::Left,
                MarkdownAlign::Right
            ]
        );
        assert_eq!(rows[1][3], vec![plain("4")]);
        assert_eq!(read[6].kind, MarkdownKind::Rule);
        assert_eq!(read[6].marker, None);
        assert_eq!(read.len(), 7);
        // A bullet crosses too.
        assert_eq!(
            markdown(String::from("- a"), None)[0].marker,
            Some(MarkdownMarker::Bullet)
        );
    }
}
