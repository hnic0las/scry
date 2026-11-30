import SwiftUI

/// What shows under a row of the diff: the comments written on its
/// lines, and the composer of a new one. Across the code area, never in
/// a gutter.
struct CommentCardsRow: View {
    @Bindable var viewModel: ChangesViewModel
    let cards: ChangesViewModel.RowCards
    let metrics: DiffMetrics

    /// As wide as the code, 720 pt at most.
    static let maximumWidth: CGFloat = 720

    /// Under the code in unified, where the code is wide enough for a
    /// card; under the whole row in split and in a narrow window.
    private var inset: CGFloat {
        metrics.layout == .unified && metrics.code >= 420 ? metrics.blame + metrics.gutter : 12
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if cards.composer {
                CommentComposer(viewModel: viewModel)
            }
            ForEach(cards.comments, id: \.comment.id) { placed in
                if viewModel.composer?.id == placed.comment.id {
                    CommentComposer(viewModel: viewModel)
                } else {
                    CommentCard(viewModel: viewModel, placed: placed)
                }
            }
        }
        .frame(maxWidth: Self.maximumWidth, alignment: .leading)
        .padding(.leading, inset)
        .padding(.trailing, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Theme.Surfaces.sidebar)
        .overlay(alignment: .top) { Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1) }
        .overlay(alignment: .bottom) { Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1) }
    }
}

/// The composer, in place under the last selected line: Markdown source,
/// saved as a private draft.
struct CommentComposer: View {
    @Bindable var viewModel: ChangesViewModel
    @FocusState private var focused: Bool

    private var text: Binding<String> {
        Binding(get: { viewModel.composer?.text ?? "" }, set: { viewModel.composer?.text = $0 })
    }

    var body: some View {
        let later = viewModel.composerLater
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "lock")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                Text(viewModel.composer?.id == nil ? "New comment" : "Edit comment")
                    .font(Metrics.captionBold)
                    .lineLimit(1)
                    .fixedSize()
                Text(viewModel.composerLines)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
            }
            TextEditor(text: text)
                .font(.system(size: 13))
                .scrollContentBackground(.hidden)
                .frame(minHeight: 54, maxHeight: 160)
                .fixedSize(horizontal: false, vertical: true)
                .focused($focused)
                .accessibilityLabel("Comment")
            if let later {
                HStack(alignment: .firstTextBaseline, spacing: 6) {
                    Image(systemName: "exclamationmark.triangle")
                        .foregroundStyle(Theme.Severity.warning)
                    Text("This line is changed again in \(Text(later.shortId).font(.system(size: 11, design: .monospaced))), a later commit of this branch. A comment here may be about code that is already gone.")
                        .fixedSize(horizontal: false, vertical: true)
                    Spacer(minLength: 4)
                    Button("Go to \(later.shortId)") { viewModel.showLater(later) }
                        .buttonStyle(.link)
                }
                .font(Metrics.caption)
            }
            if let error = viewModel.commentError {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 8) {
                Text("Private draft · Markdown")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Button("Cancel") { viewModel.cancelComment() }
                    .fixedSize()
                    .keyboardShortcut(.cancelAction)
                    .help("Close without saving (esc)")
                if later == nil {
                    Button("Save") { Task { await viewModel.saveComment() } }
                        .keyboardShortcut(.return, modifiers: .command)
                        .buttonStyle(.borderedProminent)
                        .disabled(!viewModel.canSaveComment)
                        .help("Keep this comment on this Mac (⌘↩)")
                } else {
                    Button("Save Anyway") { Task { await viewModel.saveComment() } }
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(!viewModel.canSaveComment)
                        .help("Keep this comment on this Mac (⌘↩)")
                }
            }
            .controlSize(.small)
        }
        .padding(12)
        .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
        .overlay(
            RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Interaction.focus, lineWidth: 2)
        )
        .onAppear { focused = true }
        .confirmationDialog(
            "Discard this comment?", isPresented: $viewModel.asksToDiscardComment
        ) {
            Button("Discard", role: .destructive) { viewModel.discardComment() }
            Button("Keep Writing", role: .cancel) {}
        } message: {
            Text("What you typed is not saved.")
        }
    }
}

/// A saved comment under its lines: a private draft, with Edit, Delete
/// and Mark Done; folded to one line once done.
struct CommentCard: View {
    @Bindable var viewModel: ChangesViewModel
    let placed: PlacedComment

    private var comment: LineComment { placed.comment }

    /// "lines 14–16".
    private var lines: String {
        comment.first == comment.last ? "line \(comment.first)" : "lines \(comment.first)–\(comment.last)"
    }

    var body: some View {
        Group {
            if comment.done { done } else { open }
        }
        .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
        .overlay(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Surfaces.controlBorder))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Private comment on \(lines)")
    }

    private var open: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "lock")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                Text("Private draft").font(Metrics.captionBold).lineLimit(1).fixedSize()
                Text("You · \(viewModel.age(of: comment)) · \(placed.outdated ? "was on \(lines)" : lines)")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
                if placed.outdated {
                    Text("Outdated")
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(Theme.States.needsReview)
                        .padding(.horizontal, 5)
                        .frame(height: 16)
                        .overlay(Capsule().stroke(Theme.States.needsReview.opacity(0.6)))
                }
            }
            if placed.outdated, !comment.on.isEmpty {
                // The text it was written on.
                Text(comment.on.joined(separator: "\n"))
                    .font(Metrics.code)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(8)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 5).fill(Theme.Surfaces.sidebar))
            }
            Text(CommentCard.rendered(comment.text))
                .font(.system(size: 13))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 12) {
                Text(placed.outdated
                    ? "The lines changed since. Shown where they were."
                    : "Only you see it · stays on this Mac")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Button("Edit") { viewModel.edit(placed) }
                    .buttonStyle(.plain)
                    .fixedSize()
                    .disabled(viewModel.composer != nil)
                Button("Delete") { viewModel.commentToDelete = comment }
                    .buttonStyle(.plain)
                    .fixedSize()
                Button { Task { await viewModel.setDone(comment, true) } } label: {
                    HStack(spacing: 5) {
                        Text("Mark Done")
                        if viewModel.commentInHand?.comment.id == comment.id {
                            Text(Shortcut.markCommentDone.keys).foregroundStyle(Theme.Surfaces.textSecondary)
                        }
                    }
                }
                .controlSize(.small)
                .fixedSize()
                .help(Shortcut.markCommentDone.help("Fold this comment: it is dealt with"))
            }
            .font(Metrics.caption)
        }
        .padding(12)
    }

    private var done: some View {
        HStack(spacing: 6) {
            Image(systemName: "checkmark")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Theme.Surfaces.textSecondary)
            Text("Done")
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
            Text(comment.text.replacingOccurrences(of: "\n", with: " "))
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .lineLimit(1)
            Spacer(minLength: 4)
            Button("Reopen") { Task { await viewModel.setDone(comment, false) } }
                .buttonStyle(.link)
                .font(Metrics.caption)
        }
        .padding(.horizontal, 12)
        .frame(height: 28)
    }

    /// The comment's Markdown as it reads: emphasis, code and links;
    /// line breaks kept. A text that is not Markdown shows as typed.
    static func rendered(_ text: String) -> AttributedString {
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        return (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
    }
}

/// The inspector's list of the review's comments: a click goes to one.
struct CommentsSection: View {
    @Bindable var viewModel: ChangesViewModel

    var body: some View {
        let listed = viewModel.listedComments
        let done = viewModel.doneCommentCount
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text("Comments · \(viewModel.reviewComments.count - done)")
                    .font(Metrics.captionBold)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                Spacer()
                if done > 0 {
                    Toggle("Done · \(done)", isOn: $viewModel.showsDoneComments)
                        .toggleStyle(.button)
                        .controlSize(.mini)
                        .help("List the comments marked done too")
                }
            }
            if listed.isEmpty {
                Text(viewModel.reviewComments.isEmpty
                    ? "Select lines by their numbers, then Comment (\(Shortcut.commentLines.keys)). Comments are private drafts: nothing is posted."
                    : "Every comment is done.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                VStack(spacing: 0) {
                    ForEach(listed) { one in
                        Button { Task { await viewModel.show(one.comment) } } label: {
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(spacing: 5) {
                                    Image(systemName: one.comment.done ? "checkmark" : "lock")
                                        .font(.system(size: 10))
                                    Text(one.label)
                                        .font(.system(size: 11, design: .monospaced))
                                        .lineLimit(1)
                                        .truncationMode(.middle)
                                    Spacer(minLength: 4)
                                    Text(one.comment.done ? "done" : one.reachable ? "draft" : "not in this range")
                                        .font(Metrics.caption)
                                }
                                .foregroundStyle(Theme.Surfaces.textSecondary)
                                Text(CommentCard.rendered(one.comment.text))
                                    .font(Metrics.callout)
                                    .foregroundStyle(Theme.Surfaces.text)
                                    .lineLimit(2)
                                    .multilineTextAlignment(.leading)
                            }
                            .padding(8)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .disabled(!one.reachable)
                        .opacity(one.reachable ? 1 : 0.6)
                        .help(one.reachable ? "Go to this comment" : "Its file does not change in the range on screen")
                    }
                }
                .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
                .overlay(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Surfaces.hairline))
            }
        }
    }
}

/// "💬 1" in a file's row: its comments not done.
struct CommentCount: View {
    let count: Int

    var body: some View {
        HStack(spacing: 2) {
            Image(systemName: "bubble.left").font(.system(size: 10))
            Text("\(count)").font(Metrics.caption).monospacedDigit()
        }
        .foregroundStyle(Theme.Surfaces.textSecondary)
        .help(count == 1 ? "1 comment to deal with" : "\(count) comments to deal with")
        .accessibilityLabel(count == 1 ? "1 comment" : "\(count) comments")
    }
}
