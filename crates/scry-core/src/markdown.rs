//! Markdown as GitHub shows it in a conversation: descriptions,
//! comments, replies, and the user's own comments.
//!
//! Parsed here, with GitHub's extensions (tables, task lists,
//! strikethrough, alerts, bare links), into a flat list of blocks that a
//! UI only draws. Code blocks come highlighted by `highlight.rs`. The
//! HTML that bots and templates write is read for what it says: tags are
//! taken out, a few (bold, italics, code, links, images, line breaks)
//! keep their meaning. An image is a link, never fetched.

use std::path::Path;

use pulldown_cmark::{
    Alignment, BlockQuoteKind, CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd,
};

use crate::highlight::{Highlighter, Span};
use crate::syntax::Language;

/// A run of text with one style.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inline {
    pub text: String,
    pub style: Style,
    /// Where it leads.
    pub link: Option<String>,
    /// It stands for an image: `text` is what the image says.
    pub image: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Style {
    pub strong: bool,
    pub emphasis: bool,
    pub strike: bool,
    pub code: bool,
}

/// One line of a code block, with its colour roles in UTF-8 bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodeLine {
    pub text: String,
    pub spans: Vec<Span>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Align {
    None,
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Paragraph(Vec<Inline>),
    /// `level` from 1 to 6.
    Heading {
        level: u8,
        text: Vec<Inline>,
    },
    /// `language` as the fence names it, empty when it names none.
    Code {
        language: String,
        lines: Vec<CodeLine>,
    },
    /// GitHub's suggested change: the lines that would replace those
    /// the comment is on.
    Suggestion {
        lines: Vec<String>,
    },
    /// Rows of cells; the first row is the head.
    Table {
        alignments: Vec<Align>,
        rows: Vec<Vec<Vec<Inline>>>,
    },
    Rule,
}

/// The mark of a list item, on the first block of the item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Marker {
    Bullet,
    Number(u64),
    Task { done: bool },
}

/// A block where it stands: in how many quotes and list items.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Block {
    pub kind: Kind,
    pub quotes: u32,
    /// How many list items it is in.
    pub depth: u32,
    pub marker: Option<Marker>,
}

/// The blocks of `text`. `page` is a page of the repository on GitHub
/// (the pull request, a comment): with it, `@login` and `#123` lead to
/// GitHub; without it they stay text.
pub fn blocks(text: &str, page: Option<&str>) -> Vec<Block> {
    let mut reader = Reader {
        repository: page.and_then(repository),
        ..Reader::default()
    };
    let options = Options::ENABLE_TABLES
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_GFM;
    // `[//]: # (…)` is how bots write a comment; GitHub hides it even
    // right under a paragraph, where Markdown alone would show it.
    let mut fenced = false;
    let text: String = text
        .split_inclusive('\n')
        .filter(|line| {
            let line = line.trim_start();
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
            }
            fenced || !line.starts_with("[//]: #")
        })
        .collect();
    for event in Parser::new_ext(&text, options) {
        reader.event(event);
    }
    reader.flush_text();
    reader.close_paragraph();
    reader.blocks
}

/// `https://github.com/owner/name` from any page under it.
fn repository(page: &str) -> Option<String> {
    let (scheme, rest) = page.split_once("://")?;
    let mut parts = rest.split('/');
    let host = parts.next().filter(|host| !host.is_empty())?;
    let owner = parts.next().filter(|part| !part.is_empty())?;
    let name = parts.next().filter(|part| !part.is_empty())?;
    Some(format!("{scheme}://{host}/{owner}/{name}"))
}

/// A table being read: its alignments, its rows, and the row being
/// read.
type Table = (Vec<Align>, Vec<Vec<Vec<Inline>>>, Vec<Vec<Inline>>);

/// A list being read: its next number, `None` for bullets.
struct List {
    next: Option<u64>,
}

#[derive(Default)]
struct Reader {
    repository: Option<String>,
    blocks: Vec<Block>,
    quotes: u32,
    lists: Vec<List>,
    /// The marker of the item just started, for its first block.
    marker: Option<Marker>,
    /// The text of the block being read.
    inlines: Vec<Inline>,
    /// A paragraph is being read, opened by Markdown or by text in a
    /// tight list item or an HTML block.
    open: bool,
    heading: Option<u8>,
    /// A code block: its fence's first word and its text.
    code: Option<(String, String)>,
    table: Option<Table>,
    style: Style,
    /// Nested counts, so that `**a *b* c**` ends right.
    strong: u32,
    emphasis: u32,
    strike: u32,
    code_tags: u32,
    link: Option<String>,
    /// An image being read: where it is, and what it says.
    image: Option<(String, String)>,
    /// Inside `<!-- -->`, which can span HTML events.
    in_comment: bool,
    /// Text read and not placed yet.
    pending: String,
}

impl Reader {
    fn event(&mut self, event: Event) {
        // Markdown gives a text in parts (at `_`, `*`, `[`): a link is
        // found in the whole of it.
        if let Event::Text(text) = &event
            && self.code.is_none()
        {
            self.pending.push_str(text);
            return;
        }
        self.flush_text();
        match event {
            Event::Start(tag) => self.start(tag),
            Event::End(tag) => self.end(tag),
            Event::Text(text) => {
                if let Some((_, code)) = &mut self.code {
                    code.push_str(&text);
                } else {
                    self.text(&text);
                }
            }
            // Math is not asked for: it never comes.
            Event::Code(text) | Event::InlineMath(text) | Event::DisplayMath(text) => {
                let style = Style {
                    code: true,
                    ..self.style
                };
                self.push(&text, style, self.link.clone());
            }
            Event::Html(html) | Event::InlineHtml(html) => self.html(&html),
            Event::SoftBreak | Event::HardBreak => {
                // GitHub keeps a comment's line breaks.
                self.push("\n", self.style, self.link.clone());
            }
            Event::Rule => self.block(Kind::Rule),
            Event::TaskListMarker(done) => self.marker = Some(Marker::Task { done }),
            Event::FootnoteReference(name) => {
                self.push(&format!("[{name}]"), self.style, None);
            }
        }
    }

    fn start(&mut self, tag: Tag) {
        match tag {
            Tag::Paragraph => {
                self.close_paragraph();
                self.open = true;
            }
            Tag::Heading { level, .. } => {
                self.close_paragraph();
                self.heading = Some(heading_level(level));
            }
            Tag::BlockQuote(kind) => {
                self.close_paragraph();
                self.quotes += 1;
                if let Some(kind) = kind {
                    let name = match kind {
                        BlockQuoteKind::Note => "Note",
                        BlockQuoteKind::Tip => "Tip",
                        BlockQuoteKind::Important => "Important",
                        BlockQuoteKind::Warning => "Warning",
                        BlockQuoteKind::Caution => "Caution",
                    };
                    let strong = Style {
                        strong: true,
                        ..Style::default()
                    };
                    self.inlines.push(Inline {
                        text: name.to_string(),
                        style: strong,
                        ..Inline::default()
                    });
                    self.block_from_inlines(Kind::Paragraph);
                }
            }
            Tag::CodeBlock(kind) => {
                self.close_paragraph();
                let language = match kind {
                    CodeBlockKind::Fenced(info) => {
                        info.split_whitespace().next().unwrap_or("").to_string()
                    }
                    CodeBlockKind::Indented => String::new(),
                };
                self.code = Some((language, String::new()));
            }
            Tag::HtmlBlock => self.close_paragraph(),
            Tag::List(start) => {
                self.close_paragraph();
                self.lists.push(List { next: start });
            }
            Tag::Item => {
                self.close_paragraph();
                let list = self.lists.last_mut();
                self.marker = Some(match list.and_then(|list| list.next.as_mut()) {
                    Some(next) => {
                        let number = *next;
                        *next += 1;
                        Marker::Number(number)
                    }
                    None => Marker::Bullet,
                });
            }
            Tag::Table(alignments) => {
                self.close_paragraph();
                let alignments = alignments
                    .into_iter()
                    .map(|alignment| match alignment {
                        Alignment::None => Align::None,
                        Alignment::Left => Align::Left,
                        Alignment::Center => Align::Center,
                        Alignment::Right => Align::Right,
                    })
                    .collect();
                self.table = Some((alignments, Vec::new(), Vec::new()));
            }
            Tag::TableHead | Tag::TableRow => {
                if let Some((_, _, row)) = &mut self.table {
                    row.clear();
                }
            }
            Tag::TableCell => self.inlines.clear(),
            Tag::Emphasis => self.emphasis(1),
            Tag::Strong => self.strong(1),
            Tag::Strikethrough => self.strike(1),
            Tag::Link { dest_url, .. } => self.link = address(&dest_url),
            Tag::Image { dest_url, .. } => self.image = Some((dest_url.to_string(), String::new())),
            Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
            | Tag::Superscript
            | Tag::Subscript
            | Tag::MetadataBlock(_) => {}
        }
    }

    fn end(&mut self, tag: TagEnd) {
        match tag {
            TagEnd::Paragraph | TagEnd::HtmlBlock => self.close_paragraph(),
            TagEnd::Heading(_) => {
                let level = self.heading.take().unwrap_or(1);
                self.block_from_inlines(|text| Kind::Heading { level, text });
            }
            TagEnd::BlockQuote(_) => {
                self.close_paragraph();
                self.quotes = self.quotes.saturating_sub(1);
            }
            TagEnd::CodeBlock => {
                if let Some((language, text)) = self.code.take() {
                    self.block(code_block(language, &text));
                }
            }
            TagEnd::List(_) => {
                self.close_paragraph();
                self.lists.pop();
            }
            TagEnd::Item => {
                self.close_paragraph();
                // An item with nothing in it still shows its mark.
                if self.marker.is_some() {
                    self.block(Kind::Paragraph(Vec::new()));
                }
            }
            TagEnd::TableCell => {
                let cell = tidy(std::mem::take(&mut self.inlines));
                if let Some((_, _, row)) = &mut self.table {
                    row.push(cell);
                }
            }
            TagEnd::TableHead | TagEnd::TableRow => {
                if let Some((_, rows, row)) = &mut self.table {
                    rows.push(std::mem::take(row));
                }
            }
            TagEnd::Table => {
                if let Some((alignments, rows, _)) = self.table.take() {
                    self.block(Kind::Table { alignments, rows });
                }
            }
            TagEnd::Emphasis => self.emphasis(-1),
            TagEnd::Strong => self.strong(-1),
            TagEnd::Strikethrough => self.strike(-1),
            TagEnd::Link => self.link = None,
            TagEnd::Image => self.end_image(),
            TagEnd::FootnoteDefinition
            | TagEnd::DefinitionList
            | TagEnd::DefinitionListTitle
            | TagEnd::DefinitionListDefinition
            | TagEnd::Superscript
            | TagEnd::Subscript
            | TagEnd::MetadataBlock(_) => {}
        }
    }

    fn emphasis(&mut self, by: i32) {
        self.emphasis = self.emphasis.saturating_add_signed(by);
        self.style.emphasis = self.emphasis > 0;
    }

    fn strong(&mut self, by: i32) {
        self.strong = self.strong.saturating_add_signed(by);
        self.style.strong = self.strong > 0;
    }

    fn strike(&mut self, by: i32) {
        self.strike = self.strike.saturating_add_signed(by);
        self.style.strike = self.strike > 0;
    }

    fn code_tag(&mut self, by: i32) {
        self.code_tags = self.code_tags.saturating_add_signed(by);
        self.style.code = self.code_tags > 0;
    }

    /// The image read: a link to it, under the link it is in when there
    /// is one (a badge).
    fn end_image(&mut self) {
        let Some((url, said)) = self.image.take() else {
            return;
        };
        let text = match said.trim() {
            "" => String::from("Image"),
            said => said.to_string(),
        };
        let link = self.link.clone().or_else(|| address(&url));
        self.push_image(text, link);
    }

    fn push_image(&mut self, text: String, link: Option<String>) {
        self.open_paragraph();
        self.inlines.push(Inline {
            text,
            style: self.style,
            link,
            image: true,
        });
    }

    fn flush_text(&mut self) {
        if !self.pending.is_empty() {
            let text = std::mem::take(&mut self.pending);
            self.text(&text);
        }
    }

    /// Text from Markdown: bare links, `@login` and `#123` found.
    fn text(&mut self, text: &str) {
        if self.link.is_some() || self.style.code {
            self.push(text, self.style, self.link.clone());
            return;
        }
        for (part, link) in linked(text, self.repository.as_deref()) {
            self.push(part, self.style, link);
        }
    }

    fn push(&mut self, text: &str, style: Style, link: Option<String>) {
        if text.is_empty() {
            return;
        }
        if let Some((_, said)) = &mut self.image {
            said.push_str(text);
            return;
        }
        self.open_paragraph();
        if let Some(last) = self.inlines.last_mut()
            && last.style == style
            && last.link == link
            && !last.image
        {
            last.text.push_str(text);
            return;
        }
        self.inlines.push(Inline {
            text: text.to_string(),
            style,
            link,
            image: false,
        });
    }

    /// Text outside any Markdown block opens a paragraph (a tight list
    /// item, an HTML block). In a heading or a table cell it is closed
    /// with nothing left in it, which makes no block.
    fn open_paragraph(&mut self) {
        self.open = true;
    }

    fn close_paragraph(&mut self) {
        if self.open {
            self.open = false;
            self.block_from_inlines(Kind::Paragraph);
        }
    }

    /// A block of the inlines read, unless they say nothing.
    fn block_from_inlines(&mut self, kind: impl FnOnce(Vec<Inline>) -> Kind) {
        let text = tidy(std::mem::take(&mut self.inlines));
        if text.is_empty() {
            return;
        }
        self.block(kind(text));
    }

    fn block(&mut self, kind: Kind) {
        self.blocks.push(Block {
            kind,
            quotes: self.quotes,
            depth: self.lists.len() as u32,
            marker: self.marker.take(),
        });
    }

    /// HTML read for what it says.
    fn html(&mut self, html: &str) {
        let mut rest = html;
        while !rest.is_empty() {
            if self.in_comment {
                match rest.find("-->") {
                    Some(end) => {
                        self.in_comment = false;
                        rest = &rest[end + 3..];
                    }
                    None => return,
                }
                continue;
            }
            let Some(open) = rest.find('<') else {
                self.html_text(rest);
                return;
            };
            self.html_text(&rest[..open]);
            rest = &rest[open..];
            if let Some(after) = rest.strip_prefix("<!--") {
                self.in_comment = true;
                rest = after;
                continue;
            }
            match tag(rest) {
                Some((tag, length)) => {
                    self.html_tag(&tag);
                    rest = &rest[length..];
                }
                None => {
                    self.html_text("<");
                    rest = &rest[1..];
                }
            }
        }
    }

    /// Text between tags: its spaces and line breaks are one space.
    fn html_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        let mut spaced = String::with_capacity(text.len());
        let mut space = false;
        for character in text.chars() {
            if character.is_whitespace() {
                space = true;
            } else {
                if space {
                    spaced.push(' ');
                    space = false;
                }
                spaced.push(character);
            }
        }
        if space {
            spaced.push(' ');
        }
        let text = entities(&spaced);
        if text.trim().is_empty() && !self.open {
            return;
        }
        if self.link.is_some() || self.style.code {
            self.push(&text, self.style, self.link.clone());
        } else {
            for (part, link) in linked(&text, self.repository.as_deref()) {
                self.push(part, self.style, link);
            }
        }
    }

    fn html_tag(&mut self, tag: &HtmlTag) {
        let by = if tag.closing { -1 } else { 1 };
        match tag.name.as_str() {
            "br" => self.push("\n", self.style, self.link.clone()),
            "b" | "strong" | "summary" => self.strong(by),
            "i" | "em" => self.emphasis(by),
            "s" | "del" | "strike" => self.strike(by),
            "code" | "kbd" | "tt" => self.code_tag(by),
            "a" => {
                self.link = match tag.closing {
                    true => None,
                    false => tag.attribute("href").as_deref().and_then(address),
                };
            }
            "img" => {
                let Some(source) = tag.attribute("src") else {
                    return;
                };
                let text = tag
                    .attribute("alt")
                    .filter(|alt| !alt.trim().is_empty())
                    .unwrap_or_else(|| String::from("Image"));
                let link = self.link.clone().or_else(|| address(&source));
                self.push_image(text, link);
            }
            "li" if !tag.closing => {
                self.line_break();
                self.push("• ", Style::default(), None);
            }
            "p" | "div" | "details" | "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "ul" | "ol"
            | "tr" | "table" | "blockquote" | "pre" | "hr" => self.line_break(),
            "td" | "th" if !tag.closing => self.push(" ", Style::default(), None),
            _ => {}
        }
        // `summary` ends its own line.
        if tag.name == "summary" && tag.closing {
            self.line_break();
        }
    }

    /// A line break, unless the text is at the start of a line.
    fn line_break(&mut self) {
        let at_start = self
            .inlines
            .iter()
            .rev()
            .find(|inline| !inline.text.trim_matches(' ').is_empty())
            .is_none_or(|inline| inline.text.trim_end_matches(' ').ends_with('\n'));
        if self.open && !at_start {
            self.push("\n", Style::default(), None);
        }
    }
}

/// Where a link or an image leads: nowhere for an empty or blank
/// address, which is then shown as text.
fn address(link: &str) -> Option<String> {
    (!link.trim().is_empty()).then(|| link.to_string())
}

fn heading_level(level: HeadingLevel) -> u8 {
    match level {
        HeadingLevel::H1 => 1,
        HeadingLevel::H2 => 2,
        HeadingLevel::H3 => 3,
        HeadingLevel::H4 => 4,
        HeadingLevel::H5 => 5,
        HeadingLevel::H6 => 6,
    }
}

/// The inlines of a block without the spaces and line breaks at its
/// ends, and with no more than one empty line in a row.
fn tidy(inlines: Vec<Inline>) -> Vec<Inline> {
    let mut tidied: Vec<Inline> = Vec::with_capacity(inlines.len());
    for mut inline in inlines {
        while inline.text.contains("\n\n\n") {
            inline.text = inline.text.replace("\n\n\n", "\n\n");
        }
        // Spaces before a line break are not seen; after one, they are
        // only kept in code, where they indent.
        while inline.text.contains(" \n") {
            inline.text = inline.text.replace(" \n", "\n");
        }
        while !inline.style.code && inline.text.contains("\n ") {
            inline.text = inline.text.replace("\n ", "\n");
        }
        tidied.push(inline);
    }
    while let Some(first) = tidied.first_mut() {
        // An image always says something: "Image" at least.
        if first.text.trim_start().is_empty() {
            tidied.remove(0);
            continue;
        }
        first.text = first.text.trim_start().to_string();
        break;
    }
    while let Some(last) = tidied.last_mut() {
        if last.text.trim_end().is_empty() {
            tidied.pop();
            continue;
        }
        last.text = last.text.trim_end().to_string();
        break;
    }
    tidied
}

/// A fenced block: GitHub's suggestion, or code coloured when Scry
/// knows its language.
fn code_block(language: String, text: &str) -> Kind {
    let lines: Vec<&str> = text.lines().collect();
    if language.eq_ignore_ascii_case("suggestion") {
        return Kind::Suggestion {
            lines: lines.into_iter().map(str::to_string).collect(),
        };
    }
    let spans = fence_language(&language)
        .and_then(Highlighter::new)
        .map(|highlighter| highlighter.lines(text))
        .unwrap_or_default();
    let mut spans = spans.into_iter();
    Kind::Code {
        language,
        lines: lines
            .into_iter()
            .map(|line| CodeLine {
                text: line.to_string(),
                spans: spans.next().unwrap_or_default(),
            })
            .collect(),
    }
}

/// The language a fence names, by the names GitHub knows or as a file
/// extension.
pub fn fence_language(name: &str) -> Option<Language> {
    let name = name.to_ascii_lowercase();
    let language = match name.as_str() {
        "objc" | "objective-c" | "objectivec" => Language::ObjectiveC,
        "c++" => Language::Cpp,
        "rust" => Language::Rust,
        "javascript" | "node" => Language::JavaScript,
        "typescript" => Language::TypeScript,
        "python" | "python3" => Language::Python,
        "kotlin" => Language::Kotlin,
        "golang" => Language::Go,
        "ruby" => Language::Ruby,
        "shell" | "zsh" | "console" | "shell-session" => Language::Bash,
        "jsonc" | "json5" => Language::Json,
        _ => return Language::from_path(Path::new(&format!("file.{name}"))),
    };
    Some(language)
}

/// `text` cut into parts, each with where it leads: bare `http://`,
/// `https://` and `www.` links; with a repository, `@login` and `#123`.
fn linked<'a>(text: &'a str, repository: Option<&str>) -> Vec<(&'a str, Option<String>)> {
    let mut parts = Vec::new();
    let mut plain = 0;
    let mut at = 0;
    let bytes = text.as_bytes();
    while at < text.len() {
        // Only where a word starts.
        let starts_word = at == 0 || {
            let before = text[..at].chars().next_back().unwrap_or(' ');
            !(before.is_alphanumeric() || matches!(before, '_' | '.' | '/' | '@' | '#' | '-'))
        };
        let found = if starts_word {
            match bytes[at] {
                b'h' | b'w' => bare_link(&text[at..]),
                b'@' => repository.and_then(|repository| {
                    let length = login(&text[at + 1..])?;
                    let host = &repository[..repository.rfind('/')?];
                    let host = &host[..host.rfind('/')?];
                    Some((
                        length + 1,
                        format!("{host}/{}", &text[at + 1..at + 1 + length]),
                    ))
                }),
                b'#' => repository.and_then(|repository| {
                    let length = number(&text[at + 1..])?;
                    Some((
                        length + 1,
                        format!("{repository}/issues/{}", &text[at + 1..at + 1 + length]),
                    ))
                }),
                _ => None,
            }
        } else {
            None
        };
        match found {
            Some((length, url)) => {
                parts.push((&text[plain..at], None));
                parts.push((&text[at..at + length], Some(url)));
                at += length;
                plain = at;
            }
            None => at += text[at..].chars().next().map_or(1, char::len_utf8),
        }
    }
    parts.push((&text[plain..], None));
    parts.retain(|(part, _)| !part.is_empty());
    parts
}

/// A link written bare at the start of `text`: its length and where it
/// leads. Punctuation that ends a sentence is not part of it, nor a
/// closing parenthesis it did not open.
fn bare_link(text: &str) -> Option<(usize, String)> {
    let www = text.starts_with("www.");
    if !(www || text.starts_with("https://") || text.starts_with("http://")) {
        return None;
    }
    let mut length = text
        .find(|character: char| character.is_whitespace() || character == '<')
        .unwrap_or(text.len());
    loop {
        let link = &text[..length];
        let Some(last) = link.chars().next_back() else {
            break;
        };
        let unopened = last == ')' && link.matches('(').count() < link.matches(')').count();
        if matches!(
            last,
            '.' | ',' | ':' | ';' | '!' | '?' | '"' | '\'' | '*' | '_' | '~'
        ) || unopened
        {
            length -= last.len_utf8();
        } else {
            break;
        }
    }
    let link = &text[..length];
    let host = link
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    // A link needs a host with a dot in it.
    let host = host.split(['/', '?', '#']).next().unwrap_or("");
    if !host.contains('.') || host.starts_with('.') || host.ends_with('.') {
        return None;
    }
    let url = if www {
        format!("http://{link}")
    } else {
        link.to_string()
    };
    Some((length, url))
}

/// The length of a GitHub login at the start of `text`: letters, digits
/// and single dashes inside, 39 at most.
fn login(text: &str) -> Option<usize> {
    let length = text
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
        .unwrap_or(text.len());
    let name = &text[..length];
    let valid = !name.is_empty()
        && length <= 39
        && !name.starts_with('-')
        && !name.ends_with('-')
        && !name.contains("--");
    valid.then_some(length)
}

/// The length of an issue number at the start of `text`, not followed
/// by a letter.
fn number(text: &str) -> Option<usize> {
    let length = text
        .find(|character: char| !character.is_ascii_digit())
        .unwrap_or(text.len());
    let after = text[length..].chars().next();
    let ends = after.is_none_or(|after| !(after.is_alphanumeric() || after == '_'));
    (length > 0 && ends).then_some(length)
}

/// An HTML tag: its name in lower case, whether it closes, and its
/// attributes as written.
struct HtmlTag {
    name: String,
    closing: bool,
    attributes: String,
}

impl HtmlTag {
    /// The value of attribute `name`, entities read.
    fn attribute(&self, name: &str) -> Option<String> {
        let mut rest = self.attributes.as_str();
        while let Some(at) = rest.find(|character: char| character.is_ascii_alphabetic()) {
            rest = &rest[at..];
            let end = rest
                .find(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
                .unwrap_or(rest.len());
            let found = rest[..end].eq_ignore_ascii_case(name);
            rest = rest[end..].trim_start();
            let Some(after) = rest.strip_prefix('=') else {
                continue;
            };
            rest = after.trim_start();
            let (value, after) = match rest.chars().next() {
                Some(quote @ ('"' | '\'')) => {
                    rest[1..].split_once(quote).unwrap_or((&rest[1..], ""))
                }
                // The tag's attributes end before its `>`.
                _ => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
            };
            if found {
                return Some(entities(value));
            }
            rest = after;
        }
        None
    }
}

/// The tag at the start of `text` (which starts with `<`), and its
/// length; `None` when it is not a tag.
fn tag(text: &str) -> Option<(HtmlTag, usize)> {
    let inner = &text[1..];
    let (closing, inner) = match inner.strip_prefix('/') {
        Some(inner) => (true, inner),
        None => (false, inner),
    };
    let name_length = inner
        .find(|character: char| !(character.is_ascii_alphanumeric() || character == '-'))
        .unwrap_or(inner.len());
    let name = &inner[..name_length];
    if !name.starts_with(|character: char| character.is_ascii_alphabetic()) {
        return None;
    }
    let after = &inner[name_length..];
    if !(after.starts_with(|character: char| character.is_whitespace())
        || after.starts_with('>')
        || after.starts_with("/>"))
    {
        return None;
    }
    let end = after.find('>')?;
    let attributes = after[..end].trim_end_matches('/').to_string();
    let length = 1 + usize::from(closing) + name_length + end + 1;
    Some((
        HtmlTag {
            name: name.to_ascii_lowercase(),
            closing,
            attributes,
        },
        length,
    ))
}

/// `text` with its HTML entities read: the named ones bots write, and
/// numbered ones.
fn entities(text: &str) -> String {
    if !text.contains('&') {
        return text.to_string();
    }
    let mut read = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find('&') {
        read.push_str(&rest[..at]);
        rest = &rest[at..];
        let entity = rest[1..]
            .find(';')
            .filter(|end| *end <= 10)
            .map(|end| &rest[1..1 + end]);
        let character = entity.and_then(|entity| match entity {
            "lt" => Some('<'),
            "gt" => Some('>'),
            "amp" => Some('&'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            _ => {
                let number = entity.strip_prefix('#')?;
                let code = match number.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => number.parse().ok()?,
                };
                char::from_u32(code)
            }
        });
        match (entity, character) {
            (Some(entity), Some(character)) => {
                read.push(character);
                rest = &rest[entity.len() + 2..];
            }
            _ => {
                read.push('&');
                rest = &rest[1..];
            }
        }
    }
    read.push_str(rest);
    read
}
