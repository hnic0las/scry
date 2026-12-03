import SwiftUI

/// Markdown as GitHub shows it in a conversation, read by the core into
/// blocks that this view only draws: paragraphs, headings, lists and
/// task lists, quotes, code coloured by its language, GitHub's suggested
/// changes, tables and rules. An image shows as a link to it; it is
/// never fetched.
struct MarkdownText: View {
    let text: String
    /// A GitHub page of the repository (the pull request, a comment):
    /// with it, `@login` and `#123` lead to GitHub.
    var page: String?
    /// The lines a suggested change would replace, shown above it.
    var replaced: [String] = []

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            ForEach(Array(Self.blocks(text, page: page).enumerated()), id: \.offset) { _, block in
                MarkdownBlockView(block: block, replaced: replaced)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    /// The core's blocks of `text`, read once per text, not at each
    /// drawing.
    @MainActor static func blocks(_ text: String, page: String?) -> [MarkdownBlock] {
        let key = Key(text: text, page: page)
        if let done = cache[key] { return done }
        let done = markdown(text: text, page: page)
        if cache.count > 500 { cache.removeAll() }
        cache[key] = done
        return done
    }

    /// `text` on a few lines, for a preview cut to its first lines: its
    /// inline marks kept, each block on its own line.
    @MainActor static func flat(_ text: String) -> AttributedString {
        var result = AttributedString()
        for block in blocks(text, page: nil) {
            var line = AttributedString()
            switch block.marker {
            case .bullet: line.append(AttributedString("• "))
            case .number(let number): line.append(AttributedString("\(number). "))
            case .task(let done): line.append(AttributedString(done ? "☑ " : "☐ "))
            case nil: break
            }
            switch block.kind {
            case .paragraph(let text), .heading(_, let text):
                line.append(attributed(text))
            case .code(_, let lines):
                var code = AttributedString(lines.map(\.text).joined(separator: "\n"))
                code.inlinePresentationIntent = .code
                line.append(code)
            case .suggestion(let lines):
                line.append(AttributedString(lines.isEmpty ? "Suggested change: delete the lines" : "Suggested change"))
            case .table(_, let rows):
                line.append(AttributedString(rows.map { row in
                    row.map { cell in cell.map(\.text).joined() }.joined(separator: " · ")
                }.joined(separator: "\n")))
            case .rule:
                continue
            }
            if !result.characters.isEmpty { result.append(AttributedString("\n")) }
            result.append(line)
        }
        return result
    }

    /// Runs of text with their marks and links.
    static func attributed(_ inlines: [MarkdownInline]) -> AttributedString {
        var result = AttributedString()
        for inline in inlines {
            var run = AttributedString(inline.text)
            var intent: InlinePresentationIntent = []
            if inline.strong { intent.insert(.stronglyEmphasized) }
            if inline.emphasis { intent.insert(.emphasized) }
            if inline.code { intent.insert(.code) }
            if inline.strike { intent.insert(.strikethrough) }
            if !intent.isEmpty { run.inlinePresentationIntent = intent }
            if let link = inline.link, let url = URL(string: link) { run.link = url }
            result.append(run)
        }
        return result
    }

    /// Runs of text, an image's with a picture before it.
    static func text(_ inlines: [MarkdownInline]) -> Text {
        guard inlines.contains(where: \.image) else { return Text(attributed(inlines)) }
        var result = Text("")
        for inline in inlines {
            if inline.image {
                result = Text("\(result)\(Image(systemName: "photo")) ")
            }
            result = Text("\(result)\(attributed([inline]))")
        }
        return result
    }

    private struct Key: Hashable {
        let text: String
        let page: String?
    }

    @MainActor private static var cache: [Key: [MarkdownBlock]] = [:]
}

/// One block where it stands: behind the bars of its quotes, after the
/// mark of its list item.
private struct MarkdownBlockView: View {
    let block: MarkdownBlock
    let replaced: [String]

    private static let indent: CGFloat = 18

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 0) {
            if block.depth > 0 {
                Color.clear.frame(width: Self.indent * CGFloat(block.depth - 1), height: 1)
                marker
                    .frame(minWidth: Self.indent, alignment: .leading)
            }
            content
                .foregroundStyle(block.quotes > 0 ? Theme.Surfaces.textSecondary : Theme.Surfaces.text)
        }
        .padding(.leading, Self.quoteWidth * CGFloat(block.quotes))
        .overlay(alignment: .leading) {
            HStack(spacing: Self.quoteWidth - 3) {
                ForEach(0..<Int(block.quotes), id: \.self) { _ in
                    Rectangle().fill(Theme.Surfaces.hairline).frame(width: 3)
                }
            }
        }
        .fixedSize(horizontal: false, vertical: true)
    }

    private static let quoteWidth: CGFloat = 12

    @ViewBuilder
    private var marker: some View {
        switch block.marker {
        case .bullet:
            Text("•").foregroundStyle(Theme.Surfaces.textSecondary)
        case .number(let number):
            Text("\(number).").monospacedDigit().foregroundStyle(Theme.Surfaces.textSecondary)
                .padding(.trailing, 4)
        case .task(let done):
            Image(systemName: done ? "checkmark.square.fill" : "square")
                .foregroundStyle(done ? Theme.Interaction.accent : Theme.Surfaces.textSecondary)
                .accessibilityLabel(done ? "Done" : "To do")
        case nil:
            Color.clear.frame(width: 1, height: 1)
        }
    }

    @ViewBuilder
    private var content: some View {
        switch block.kind {
        case .paragraph(let text):
            MarkdownText.text(text)
                .fixedSize(horizontal: false, vertical: true)
        case .heading(let level, let text):
            MarkdownText.text(text)
                .font(.system(size: level == 1 ? 17 : level == 2 ? 15 : 13, weight: .semibold))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
        case .code(_, let lines):
            ScrollView(.horizontal, showsIndicators: false) {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                        Text(CodeText.highlighted(text: line.text, spans: line.spans, words: [], wordTint: nil))
                    }
                }
                .font(Metrics.code)
                .padding(8)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(RoundedRectangle(cornerRadius: 5).fill(Theme.Surfaces.sidebar))
        case .suggestion(let lines):
            suggestion(lines)
        case .table(let alignments, let rows):
            table(alignments, rows)
        case .rule:
            Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1)
                .frame(maxWidth: .infinity)
                .padding(.vertical, 2)
        }
    }

    /// GitHub's suggested change, as the small diff it makes: the lines
    /// it replaces, then its own.
    private func suggestion(_ lines: [String]) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            Text(lines.isEmpty ? "Suggested change: delete the lines" : "Suggested change")
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .padding(.horizontal, 8)
                .padding(.vertical, 4)
            ForEach(Array(replaced.enumerated()), id: \.offset) { _, line in
                diffLine("-", line, Theme.Diff.removed)
            }
            ForEach(Array(lines.enumerated()), id: \.offset) { _, line in
                diffLine("+", line, Theme.Diff.added)
            }
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 5).fill(Theme.Surfaces.sidebar))
        .clipShape(RoundedRectangle(cornerRadius: 5))
        .overlay(RoundedRectangle(cornerRadius: 5).strokeBorder(Theme.Surfaces.hairline))
    }

    private func diffLine(_ sign: String, _ line: String, _ tint: Color) -> some View {
        HStack(spacing: 6) {
            Text(sign).foregroundStyle(Theme.Surfaces.textSecondary)
            Text(line.isEmpty ? " " : line)
        }
        .font(Metrics.code)
        .lineLimit(1)
        .padding(.horizontal, 8)
        .padding(.vertical, 1)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(tint)
    }

    private func table(_ alignments: [MarkdownAlign], _ rows: [[[MarkdownInline]]]) -> some View {
        ScrollView(.horizontal, showsIndicators: false) {
            Grid(alignment: .leading, horizontalSpacing: 14, verticalSpacing: 4) {
                ForEach(Array(rows.enumerated()), id: \.offset) { index, row in
                    GridRow {
                        ForEach(Array(row.enumerated()), id: \.offset) { column, cell in
                            MarkdownText.text(cell)
                                .fontWeight(index == 0 ? .semibold : nil)
                                .gridColumnAlignment(Self.alignment(alignments, column))
                        }
                    }
                    if index == 0 {
                        Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1)
                            .gridCellUnsizedAxes(.horizontal)
                    }
                }
            }
            .padding(.vertical, 2)
        }
    }

    private static func alignment(_ alignments: [MarkdownAlign], _ column: Int) -> HorizontalAlignment {
        guard column < alignments.count else { return .leading }
        switch alignments[column] {
        case .center: return .center
        case .right: return .trailing
        case .none, .left: return .leading
        }
    }
}
