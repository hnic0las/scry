//! Markdown as GitHub shows it in a conversation.

use scry_core::highlight::SyntaxRole;
use scry_core::markdown::{self, Align, Block, Inline, Kind, Marker, Style};
use scry_core::syntax::Language;

const PULL: &str = "https://github.com/octo/scry/pull/12";

fn blocks(text: &str) -> Vec<Block> {
    markdown::blocks(text, None)
}

fn plain(text: &str) -> Inline {
    Inline {
        text: text.to_string(),
        ..Inline::default()
    }
}

fn styled(text: &str, style: Style) -> Inline {
    Inline {
        text: text.to_string(),
        style,
        ..Inline::default()
    }
}

fn linked(text: &str, link: &str) -> Inline {
    Inline {
        text: text.to_string(),
        link: Some(link.to_string()),
        ..Inline::default()
    }
}

fn paragraph(inlines: Vec<Inline>) -> Block {
    Block {
        kind: Kind::Paragraph(inlines),
        quotes: 0,
        depth: 0,
        marker: None,
    }
}

/// The text of each block, its inlines joined.
fn texts(blocks: &[Block]) -> Vec<String> {
    blocks
        .iter()
        .map(|block| match &block.kind {
            Kind::Paragraph(text) | Kind::Heading { text, .. } => {
                text.iter().map(|inline| inline.text.as_str()).collect()
            }
            Kind::Code { lines, .. } => lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>()
                .join("\n"),
            Kind::Suggestion { lines } => lines.join("\n"),
            Kind::Table { .. } => String::from("<table>"),
            Kind::Rule => String::from("---"),
        })
        .collect()
}

const STRONG: Style = Style {
    strong: true,
    emphasis: false,
    strike: false,
    code: false,
};

#[test]
fn inline_marks_keep_their_style_and_line_breaks_stay() {
    let text = "A **bold *both* bold** ~~gone~~ `code` [link](https://x.dev)\nnext line";
    assert_eq!(
        blocks(text),
        vec![paragraph(vec![
            plain("A "),
            styled("bold ", STRONG),
            styled(
                "both",
                Style {
                    emphasis: true,
                    ..STRONG
                }
            ),
            styled(" bold", STRONG),
            plain(" "),
            styled(
                "gone",
                Style {
                    strike: true,
                    ..Style::default()
                }
            ),
            plain(" "),
            styled(
                "code",
                Style {
                    code: true,
                    ..Style::default()
                }
            ),
            plain(" "),
            linked("link", "https://x.dev"),
            plain("\nnext line"),
        ])]
    );
}

#[test]
fn headings_rules_and_paragraphs_are_blocks_in_order() {
    let read = blocks("# Title\n\nSome text.\n\n---\n\n### Small");
    assert_eq!(texts(&read), ["Title", "Some text.", "---", "Small"]);
    assert!(matches!(read[0].kind, Kind::Heading { level: 1, .. }));
    assert_eq!(read[2].kind, Kind::Rule);
    assert!(matches!(read[3].kind, Kind::Heading { level: 3, .. }));
}

#[test]
fn list_items_carry_their_mark_and_depth() {
    let read = blocks("- one\n- two\n  - inner\n\n3. three\n4. four\n\n- [ ] to do\n- [x] done");
    let marks: Vec<(String, u32, Option<Marker>)> = texts(&read)
        .into_iter()
        .zip(&read)
        .map(|(text, block)| (text, block.depth, block.marker))
        .collect();
    assert_eq!(
        marks,
        vec![
            ("one".into(), 1, Some(Marker::Bullet)),
            ("two".into(), 1, Some(Marker::Bullet)),
            ("inner".into(), 2, Some(Marker::Bullet)),
            ("three".into(), 1, Some(Marker::Number(3))),
            ("four".into(), 1, Some(Marker::Number(4))),
            ("to do".into(), 1, Some(Marker::Task { done: false })),
            ("done".into(), 1, Some(Marker::Task { done: true })),
        ]
    );
}

#[test]
fn only_the_first_block_of_an_item_has_its_mark() {
    let read = blocks("1. first\n\n   more of it\n2. second\n-\n");
    let marks: Vec<Option<Marker>> = read.iter().map(|block| block.marker).collect();
    assert_eq!(texts(&read), ["first", "more of it", "second", ""]);
    assert_eq!(
        marks,
        [
            Some(Marker::Number(1)),
            None,
            Some(Marker::Number(2)),
            Some(Marker::Bullet)
        ]
    );
}

#[test]
fn quotes_nest_and_an_alert_names_itself() {
    let read = blocks("> said\n> > said before\n\nafter\n\n> [!WARNING]\n> Careful");
    let quotes: Vec<u32> = read.iter().map(|block| block.quotes).collect();
    assert_eq!(
        texts(&read),
        ["said", "said before", "after", "Warning", "Careful"]
    );
    assert_eq!(quotes, [1, 2, 0, 1, 1]);
    assert_eq!(
        read[3].kind,
        Kind::Paragraph(vec![styled("Warning", STRONG)])
    );
}

#[test]
fn code_is_coloured_by_the_language_its_fence_names() {
    let read = blocks("```swift\nlet a = 1\n// done\n```\n\n```\nplain\n```\n\n    indented");
    let Kind::Code { language, lines } = &read[0].kind else {
        panic!("not code: {read:?}");
    };
    assert_eq!(language, "swift");
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, "let a = 1");
    assert!(
        lines[0]
            .spans
            .iter()
            .any(|span| span.role == SyntaxRole::Keyword && span.start == 0 && span.end == 3)
    );
    assert!(
        lines[1]
            .spans
            .iter()
            .any(|span| span.role == SyntaxRole::Comment)
    );
    for unnamed in &read[1..] {
        let Kind::Code { language, lines } = &unnamed.kind else {
            panic!("not code: {unnamed:?}");
        };
        assert_eq!(language, "");
        assert!(lines.iter().all(|line| line.spans.is_empty()));
    }
    assert_eq!(texts(&read), ["let a = 1\n// done", "plain", "indented"]);
}

#[test]
fn a_fence_is_read_by_github_s_names_or_as_an_extension() {
    for (name, language) in [
        ("Rust", Language::Rust),
        ("objc", Language::ObjectiveC),
        ("c++", Language::Cpp),
        ("shell", Language::Bash),
        ("zsh", Language::Bash),
        ("golang", Language::Go),
        ("python", Language::Python),
        ("ts", Language::TypeScript),
        ("yml", Language::Yaml),
        ("jsonc", Language::Json),
        ("javascript", Language::JavaScript),
        ("typescript", Language::TypeScript),
        ("kotlin", Language::Kotlin),
        ("ruby", Language::Ruby),
    ] {
        assert_eq!(markdown::fence_language(name), Some(language), "{name}");
    }
    for unknown in ["xml", "svg", "diff", "text", ""] {
        assert_eq!(markdown::fence_language(unknown), None, "{unknown}");
    }
}

#[test]
fn a_suggestion_is_the_lines_it_proposes() {
    let read = blocks("Better:\n```suggestion\nlet b = 2\n    return b\n```");
    assert_eq!(
        read[1].kind,
        Kind::Suggestion {
            lines: vec!["let b = 2".into(), "    return b".into()]
        }
    );
    // An empty suggestion proposes to delete the lines.
    assert_eq!(
        blocks("```suggestion\n```")[0].kind,
        Kind::Suggestion { lines: Vec::new() }
    );
}

#[test]
fn a_table_has_its_head_rows_and_alignments() {
    let read = blocks("| Name | Count |\n|:--|--:|\n| **a** | 1 |\n| b | |");
    let Kind::Table { alignments, rows } = &read[0].kind else {
        panic!("not a table: {read:?}");
    };
    assert_eq!(alignments, &[Align::Left, Align::Right]);
    assert_eq!(
        rows,
        &vec![
            vec![vec![plain("Name")], vec![plain("Count")]],
            vec![vec![styled("a", STRONG)], vec![plain("1")]],
            vec![vec![plain("b")], vec![]],
        ]
    );
    assert_eq!(read.len(), 1);
}

#[test]
fn an_image_is_a_link_to_it_and_a_badge_leads_where_its_link_does() {
    let image = |text: &str, link: &str| Inline {
        text: text.to_string(),
        link: Some(link.to_string()),
        image: true,
        ..Inline::default()
    };
    assert_eq!(
        blocks("See ![the *screen*](https://x.dev/a.png) and ![](https://x.dev/b.png)"),
        vec![paragraph(vec![
            plain("See "),
            image("the screen", "https://x.dev/a.png"),
            plain(" and "),
            image("Image", "https://x.dev/b.png"),
        ])]
    );
    assert_eq!(
        blocks("[![build](https://ci.dev/badge.svg)](https://ci.dev/run)"),
        vec![paragraph(vec![image("build", "https://ci.dev/run")])]
    );
}

/// Found by fuzzing: a link or an image to nowhere (an empty or blank
/// address) is its text, not a link that leads nowhere.
#[test]
fn a_link_or_an_image_to_nowhere_is_not_a_link() {
    let image = |text: &str| Inline {
        text: text.to_string(),
        image: true,
        ..Inline::default()
    };
    assert_eq!(
        blocks("[a]() and ![pic](< >) and <a href=\"\">b</a> <img src=\"\">"),
        vec![paragraph(vec![
            plain("a and "),
            image("pic"),
            plain(" and b "),
            image("Image"),
        ])]
    );
}

#[test]
fn bare_links_are_found_without_the_punctuation_around_them() {
    assert_eq!(
        blocks("See https://x.dev/a_(b). Or (www.x.dev), or http://y.dev/q?a=1!"),
        vec![paragraph(vec![
            plain("See "),
            linked("https://x.dev/a_(b)", "https://x.dev/a_(b)"),
            plain(". Or ("),
            linked("www.x.dev", "http://www.x.dev"),
            plain("), or "),
            linked("http://y.dev/q?a=1", "http://y.dev/q?a=1"),
            plain("!"),
        ])]
    );
    // Not links: no host with a dot, inside a word, or in code.
    for text in ["http://localhost", "xhttps://x.dev", "`https://x.dev`"] {
        let read = blocks(text);
        let Kind::Paragraph(inlines) = &read[0].kind else {
            panic!("{read:?}");
        };
        assert!(inlines.iter().all(|inline| inline.link.is_none()), "{text}");
    }
}

#[test]
fn logins_and_numbers_lead_to_github_when_the_repository_is_known() {
    let text = "@octo-cat fixed #12 (not a#3, me@x.dev, #12a, @-no or @a--b)";
    assert_eq!(
        markdown::blocks(text, Some(PULL)),
        vec![paragraph(vec![
            linked("@octo-cat", "https://github.com/octo-cat"),
            plain(" fixed "),
            linked("#12", "https://github.com/octo/scry/issues/12"),
            plain(" (not a#3, me@x.dev, #12a, @-no or @a--b)"),
        ])]
    );
    // Without a repository they are text.
    assert_eq!(
        blocks("@octo #12"),
        vec![paragraph(vec![plain("@octo #12")])]
    );
    // Nor from a page that is not under a repository.
    assert_eq!(
        markdown::blocks("@octo", Some("https://github.com/octo")),
        vec![paragraph(vec![plain("@octo")])]
    );
    // Inside a link, the link wins.
    assert_eq!(
        markdown::blocks("[see #3](https://x.dev)", Some(PULL)),
        vec![paragraph(vec![linked("see #3", "https://x.dev")])]
    );
}

#[test]
fn a_login_is_at_most_thirty_nine_characters() {
    let long = "a".repeat(39);
    let read = markdown::blocks(&format!("@{long}"), Some(PULL));
    assert_eq!(
        read,
        vec![paragraph(vec![linked(
            &format!("@{long}"),
            &format!("https://github.com/{long}")
        )])]
    );
    let longer = "a".repeat(40);
    assert_eq!(
        markdown::blocks(&format!("@{longer}"), Some(PULL)),
        vec![paragraph(vec![plain(&format!("@{longer}"))])]
    );
}

#[test]
fn html_from_bots_and_templates_reads_for_what_it_says() {
    let text = "<!-- Describe your change -->\n\
                <details>\n<summary>Logs</summary>\n\n\
                It <b>failed</b> at <code>build</code>.<br>See <a href=\"https://ci.dev/1\">the run</a>.\n\n\
                </details>\n\n\
                <img src=\"https://x.dev/s.png\" alt=\"A screen\" width=\"200\">\n\n\
                <p align=\"center\">a &lt; b &amp;&amp; c &#62; d &#x41;</p>";
    let read = blocks(text);
    assert_eq!(
        read,
        vec![
            paragraph(vec![styled("Logs", STRONG)]),
            paragraph(vec![
                plain("It "),
                styled("failed", STRONG),
                plain(" at "),
                styled(
                    "build",
                    Style {
                        code: true,
                        ..Style::default()
                    }
                ),
                plain(".\nSee "),
                linked("the run", "https://ci.dev/1"),
                plain("."),
            ]),
            paragraph(vec![Inline {
                text: String::from("A screen"),
                link: Some(String::from("https://x.dev/s.png")),
                image: true,
                ..Inline::default()
            }]),
            paragraph(vec![plain("a < b && c > d A")]),
        ]
    );
}

#[test]
fn a_comment_spanning_lines_hides_all_of_it_and_a_lone_angle_stays() {
    assert_eq!(
        texts(&blocks("<!--\nline one\n\nline two\n-->\nkept")),
        ["kept"]
    );
    assert_eq!(texts(&blocks("if a < b and c > d")), ["if a < b and c > d"]);
    assert_eq!(texts(&blocks("x <3 y")), ["x <3 y"]);
}

#[test]
fn html_lists_and_cells_keep_their_items_apart() {
    assert_eq!(
        texts(&blocks("<ul>\n<li>one</li>\n<li>two</li>\n</ul>")),
        ["• one\n• two"]
    );
    assert_eq!(
        texts(&blocks(
            "<table><tr><td>a</td><td>b</td></tr><tr><td>c</td></tr></table>"
        )),
        ["a b\nc"]
    );
}

#[test]
fn an_attribute_is_read_quoted_or_bare_and_entities_in_it_too() {
    for (html, link) in [
        ("<a href='https://x.dev/1'>x</a>", "https://x.dev/1"),
        ("<a href=https://x.dev/2>x</a>", "https://x.dev/2"),
        (
            "<a title=\"t\" HREF = \"https://x.dev/?a=1&amp;b=2\">x</a>",
            "https://x.dev/?a=1&b=2",
        ),
        (
            "<a data-href=\"no\" href=\"https://x.dev/4\">x</a>",
            "https://x.dev/4",
        ),
    ] {
        assert_eq!(
            blocks(html),
            vec![paragraph(vec![linked("x", link)])],
            "{html}"
        );
    }
    // An anchor without a destination is text.
    assert_eq!(
        blocks("<a name=\"top\">x</a>"),
        vec![paragraph(vec![plain("x")])]
    );
}

#[test]
fn entities_that_do_not_read_stay_as_written() {
    assert_eq!(
        texts(&blocks("<p>&unknown; &#xZZ; & alone &#9999999999;</p>")),
        ["&unknown; &#xZZ; & alone &#9999999999;"]
    );
}

#[test]
fn spaces_around_a_block_and_extra_empty_lines_are_taken_out() {
    assert_eq!(
        texts(&blocks(
            "<div>\n\n  </div>\n\n<p>  a  </p>\n\n<br><br><br><br>b"
        )),
        ["a", "b"]
    );
    assert!(blocks("").is_empty());
    assert!(blocks("<!-- only a comment -->").is_empty());
}

#[test]
fn a_bot_s_description_reads_without_its_html() {
    let body = "<!-- template -->\n\
                Bumps [go-tuf](https://github.com/x/go-tuf) from 2.4.2 to 2.5.0.\r\n\
                <details>\n<summary>Release notes</summary>\n<ul>\n\
                <li><strong>Go 1.27 minimum</strong> (up from Go 1.25).</li>\n\
                <li><code>Sign</code> rejects a &lt;nil&gt; key &amp; more</li>\n\
                </ul>\n</details>\n\n\n\n\
                Uses `Array<Int>` still.\n\
                [//]: # (dependabot-automerge-start)\n";
    assert_eq!(
        texts(&blocks(body)),
        [
            "Bumps go-tuf from 2.4.2 to 2.5.0.",
            "Release notes\n• Go 1.27 minimum (up from Go 1.25).\n• Sign rejects a <nil> key & more",
            "Uses Array<Int> still.",
        ]
    );
}

#[test]
fn a_bot_s_comment_line_stays_in_code() {
    assert_eq!(
        texts(&blocks(
            "```md\n[//]: # (kept)\n```\n[//]: # (hidden)\nafter"
        )),
        ["[//]: # (kept)", "after"]
    );
}

#[test]
fn html_marks_each_keep_their_meaning() {
    let style = |emphasis, strike| Style {
        emphasis,
        strike,
        ..Style::default()
    };
    for (html, emphasis, strike) in [
        ("<i>x</i>", true, false),
        ("<em>x</em>", true, false),
        ("<s>x</s>", false, true),
        ("<del>x</del>", false, true),
        ("<strike>x</strike>", false, true),
    ] {
        assert_eq!(
            blocks(&format!("<p>{html} y</p>")),
            vec![paragraph(vec![
                styled("x", style(emphasis, strike)),
                plain(" y")
            ])],
            "{html}"
        );
    }
}

#[test]
fn html_keeps_the_space_between_two_tags_in_a_paragraph() {
    assert_eq!(texts(&blocks("<p><b>a</b> <b>c</b></p>")), ["a c"]);
}

#[test]
fn html_code_and_links_are_not_searched_for_references() {
    assert_eq!(
        markdown::blocks("<p><code>#3 @octo</code></p>", Some(PULL)),
        vec![paragraph(vec![styled(
            "#3 @octo",
            Style {
                code: true,
                ..Style::default()
            }
        )])]
    );
    assert_eq!(
        markdown::blocks("<p><a href=\"https://x.dev\">see #3</a></p>", Some(PULL)),
        vec![paragraph(vec![linked("see #3", "https://x.dev")])]
    );
}

#[test]
fn headings_and_tables_in_list_items_keep_the_item_s_mark() {
    let read = blocks("- # Title\n- | a |\n  |---|\n  | b |\n- text");
    let marks: Vec<Option<Marker>> = read.iter().map(|block| block.marker).collect();
    assert_eq!(texts(&read), ["Title", "<table>", "text"]);
    assert_eq!(marks, [Some(Marker::Bullet); 3]);
}

#[test]
fn a_host_that_starts_or_ends_with_a_dot_is_not_a_link() {
    for text in ["https://.x.dev/a", "https://x.dev./a", "see https://x./a"] {
        let read = blocks(text);
        let Kind::Paragraph(inlines) = &read[0].kind else {
            panic!("{read:?}");
        };
        assert!(inlines.iter().all(|inline| inline.link.is_none()), "{text}");
    }
    assert_eq!(
        blocks("a https://x.dev b"),
        vec![paragraph(vec![
            plain("a "),
            linked("https://x.dev", "https://x.dev"),
            plain(" b")
        ])]
    );
}

#[test]
fn spaces_after_a_line_break_are_kept_in_code_only() {
    let code = Style {
        code: true,
        ..Style::default()
    };
    assert_eq!(
        blocks("<p><code>a<br> b</code> <a href=\"https://x.dev\">c<br> d</a></p>"),
        vec![paragraph(vec![
            styled("a\n b", code),
            plain(" "),
            linked("c\nd", "https://x.dev"),
        ])]
    );
}

#[test]
fn in_html_an_angle_before_a_digit_is_text_and_quotes_and_spaces_read() {
    assert_eq!(texts(&blocks("<p>x <3 y</p>")), ["x <3 y"]);
    assert_eq!(
        texts(&blocks("<p>&quot;a&quot; &apos;b&apos;&nbsp;c</p>")),
        ["\"a\" 'b' c"]
    );
}

#[test]
fn a_hash_or_an_at_sign_alone_is_text() {
    assert_eq!(
        markdown::blocks("a # b @ c", Some(PULL)),
        vec![paragraph(vec![plain("a # b @ c")])]
    );
}
