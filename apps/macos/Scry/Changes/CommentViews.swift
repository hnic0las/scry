import SwiftUI

/// What shows under a row of the diff: the agent's findings on its
/// lines, the comments written on them, and the composer of a new one. Across the code area, never in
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
            ForEach(cards.findings, id: \.finding.id) { placed in
                let finding = placed.finding
                FindingCard(
                    placed: placed,
                    by: viewModel.agentReview?.answer?.by ?? "agent",
                    inHand: viewModel.findingInHand?.finding.id == finding.id,
                    canKeep: viewModel.composer == nil,
                    keep: { Task { await viewModel.keep(finding) } },
                    dismiss: { Task { await viewModel.dismiss(finding) } },
                    restore: { Task { await viewModel.restore(finding) } }
                )
            }
            if cards.composer {
                composer
            }
            ForEach(cards.comments, id: \.comment.id) { placed in
                if viewModel.composer?.id == placed.comment.id {
                    composer
                } else {
                    let comment = placed.comment
                    CommentCard(
                        placed: placed,
                        age: viewModel.age(of: comment),
                        inHand: viewModel.commentInHand?.comment.id == comment.id,
                        canEdit: viewModel.composer == nil && viewModel.reply == nil,
                        session: viewModel.session,
                        edit: { viewModel.edit(placed) },
                        delete: { viewModel.commentToDelete = comment },
                        setDone: { done in Task { await viewModel.setDone(comment, done) } }
                    )
                }
            }
            ForEach(cards.threads, id: \.thread.id) { placed in
                let thread = placed.thread
                ThreadCard(
                    placed: placed,
                    folded: viewModel.isFolded(thread),
                    replying: viewModel.reply?.thread == thread.id,
                    reply: Binding(get: { viewModel.reply?.text ?? "" }, set: { viewModel.reply?.text = $0 }),
                    canSendReply: viewModel.canSendReply,
                    canReply: viewModel.canReply(thread),
                    canStartReply: viewModel.threadSending == nil && viewModel.composer == nil,
                    sendingReply: viewModel.replySending.flatMap { $0.thread == thread.id ? $0.text : nil },
                    resolving: viewModel.threadSending == thread.id && viewModel.replySending == nil,
                    canResolve: viewModel.threadSending == nil,
                    error: viewModel.threadError.flatMap { $0.thread == thread.id ? $0.message : nil },
                    session: viewModel.session,
                    toggleFold: { viewModel.toggleFold(thread) },
                    startReply: { viewModel.startReply(thread) },
                    cancelReply: { viewModel.cancelReply() },
                    sendReply: { Task { await viewModel.sendReply() } },
                    setResolved: { resolved in Task { await viewModel.setResolved(thread, resolved) } }
                )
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

    private var composer: some View {
        CommentComposer(
            text: Binding(get: { viewModel.composer?.text ?? "" }, set: { viewModel.composer?.text = $0 }),
            editing: viewModel.composer?.id != nil,
            lines: viewModel.composerLines,
            later: viewModel.composerLater,
            error: viewModel.commentError,
            canSave: viewModel.canSaveComment && !viewModel.savingComment,
            showLater: { viewModel.showLater($0) },
            cancel: { viewModel.cancelComment() },
            save: { Task { await viewModel.saveComment() } }
        )
    }
}

/// The composer, in place under the last selected line: Markdown source,
/// saved as a private draft.
struct CommentComposer: View {
    @Binding var text: String
    /// A saved comment being edited, not a new one.
    let editing: Bool
    /// "lines 10–13 · new side".
    let lines: String
    /// The later commit that changes these lines again, in one commit
    /// of a review.
    let later: LaterLines?
    let error: String?
    let canSave: Bool
    let showLater: (LaterLines) -> Void
    let cancel: () -> Void
    let save: () -> Void
    @FocusState private var focused: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "lock")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                Text(editing ? "Edit comment" : "New comment")
                    .font(Metrics.captionBold)
                    .lineLimit(1)
                    .fixedSize()
                Text(lines)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
            }
            TextEditor(text: $text)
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
                    Button("Go to \(later.shortId)") { showLater(later) }
                        .buttonStyle(.link)
                }
                .font(Metrics.caption)
            }
            if let error {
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
                Button("Cancel", action: cancel)
                    .fixedSize()
                    .keyboardShortcut(.cancelAction)
                    .help("Close without saving (esc)")
                if later == nil {
                    Button("Save", action: save)
                        .keyboardShortcut(.return, modifiers: .command)
                        .buttonStyle(.borderedProminent)
                        .disabled(!canSave)
                        .help("Keep this comment on this Mac (⌘↩)")
                } else {
                    Button("Save Anyway", action: save)
                        .keyboardShortcut(.return, modifiers: .command)
                        .disabled(!canSave)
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
    }
}

/// A saved comment under its lines: a private draft, with Edit, Delete
/// and Mark Done; folded to one line once done.
struct CommentCard: View {
    let placed: PlacedComment
    /// "12 min ago".
    let age: String
    /// It is the one ⌥⌘R marks done: the keys show.
    let inHand: Bool
    let canEdit: Bool
    /// What the agent was asked about it.
    let session: ReviewSessionModel
    let edit: () -> Void
    let delete: () -> Void
    let setDone: (Bool) -> Void

    private var comment: LineComment { placed.comment }

    /// "lines 14–16": where it shows now, which moved with the code.
    private var lines: String {
        placed.first == placed.last ? "line \(placed.first)" : "lines \(placed.first)–\(placed.last)"
    }

    /// Where it was written, for an outdated one.
    private var writtenOn: String {
        comment.first == comment.last ? "line \(comment.first)" : "lines \(comment.first)–\(comment.last)"
    }

    /// " · from a finding by claude-code", for a comment kept from one.
    private var origin: String {
        guard let from = comment.from else { return "" }
        let name = from.split(separator: " ").first.map(String.init) ?? from
        return " · from a finding by \(name)"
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
                Text("You · \(age) · \(placed.outdated ? "was on \(writtenOn)" : lines)\(origin)")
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
                Spacer(minLength: 4)
                // In the header, whose text gives way: in the footer it
                // would make the card wider than a narrow window.
                AdviceMenu(session: session, subject: comment.id)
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
            AdviceBlocks(session: session, subject: comment.id)
            HStack(spacing: 12) {
                Text(placed.outdated
                    ? "The lines changed since. Shown where they were."
                    : "Only you see it · stays on this Mac")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Button("Edit", action: edit)
                    .buttonStyle(.plain)
                    .fixedSize()
                    .disabled(!canEdit)
                Button("Delete", action: delete)
                    .buttonStyle(.plain)
                    .fixedSize()
                Button { setDone(true) } label: {
                    HStack(spacing: 5) {
                        Text("Mark Done")
                        if inHand {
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
            Button("Reopen") { setDone(false) }
                .buttonStyle(.link)
                .font(Metrics.caption)
        }
        .padding(.horizontal, 12)
        .frame(height: 28)
    }

    /// The comment's Markdown as it reads: emphasis, code and links;
    /// line breaks kept. A text that is not Markdown shows as typed.
    static func rendered(_ text: String) -> AttributedString {
        if let done = renderedCache[text] { return done }
        let options = AttributedString.MarkdownParsingOptions(interpretedSyntax: .inlineOnlyPreservingWhitespace)
        let done = (try? AttributedString(markdown: text, options: options)) ?? AttributedString(text)
        // Read once per text, not at each drawing of the card.
        if renderedCache.count > 500 { renderedCache.removeAll() }
        renderedCache[text] = done
        return done
    }

    @MainActor private static var renderedCache: [String: AttributedString] = [:]
}

/// A thread of the pull request under its lines, as GitHub has it: the
/// first comment and the replies. Read only; a resolved one is folded
/// to one line.
struct ThreadCard: View {
    let placed: PlacedThread
    /// Resolved, it shows as one line until unfolded.
    let folded: Bool
    /// The reply being written is this thread's.
    let replying: Bool
    @Binding var reply: String
    let canSendReply: Bool
    /// A reply can go to it: not while a review of the user's waits on
    /// GitHub.
    let canReply: Bool
    /// Nothing else is being sent or written.
    let canStartReply: Bool
    /// The reply being sent in it: shown as its last comment, greyed.
    var sendingReply: String?
    /// It is being resolved, or opened again.
    var resolving = false
    let canResolve: Bool
    /// Why GitHub did not take the last one.
    let error: String?
    /// What the agent was asked about it.
    let session: ReviewSessionModel
    let toggleFold: () -> Void
    let startReply: () -> Void
    let cancelReply: () -> Void
    let sendReply: () -> Void
    let setResolved: (Bool) -> Void
    @Environment(\.openURL) private var openURL
    @FocusState private var replyFocused: Bool

    private var thread: ReviewThread { placed.thread }

    /// "line 14", "lines 14–16", "the file".
    private var lines: String {
        if thread.last == 0 { return "the file" }
        return placed.first == placed.last ? "line \(placed.first)" : "lines \(placed.first)–\(placed.last)"
    }

    var body: some View {
        Group {
            if folded { foldedRow } else { open }
        }
        .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
        .overlay(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Surfaces.controlBorder))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Thread on \(lines)")
    }

    private var open: some View {
        VStack(alignment: .leading, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "bubble.left.and.bubble.right")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                Text("Thread").font(Metrics.captionBold).lineLimit(1).fixedSize()
                Text(placed.outdated && thread.last != 0 ? "was on \(lines)" : lines)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
                if thread.resolved { tag("Resolved", Theme.Surfaces.textSecondary) }
                if placed.outdated { tag("Outdated", Theme.States.needsReview) }
                Spacer(minLength: 4)
                AdviceMenu(session: session, subject: thread.id)
                if thread.resolved {
                    Button("Fold", action: toggleFold)
                        .buttonStyle(.link)
                        .font(Metrics.caption)
                }
            }
            if placed.outdated, !thread.on.isEmpty {
                // The text it was written on.
                Text(thread.on.joined(separator: "\n"))
                    .font(Metrics.code)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(8)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 5).fill(Theme.Surfaces.sidebar))
            }
            ForEach(Array(thread.comments.enumerated()), id: \.offset) { index, comment in
                VStack(alignment: .leading, spacing: 3) {
                    HStack(spacing: 5) {
                        Text(comment.mine ? "You" : comment.author.isEmpty ? "ghost" : comment.author)
                            .font(Metrics.captionBold)
                        Text(comment.age == "now" ? "just now" : "\(comment.age) ago")
                            .font(Metrics.caption)
                            .foregroundStyle(Theme.Surfaces.textSecondary)
                            .monospacedDigit()
                        if comment.pending {
                            tag("Pending", Theme.States.needsReview)
                                .help("In a review you started on GitHub and have not submitted: only you see it")
                        }
                    }
                    .lineLimit(1)
                    Text(CommentCard.rendered(comment.text))
                        .font(.system(size: 13))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
                .padding(.leading, index == 0 ? 0 : 12)
                .overlay(alignment: .leading) {
                    if index > 0 { Rectangle().fill(Theme.Surfaces.hairline).frame(width: 2) }
                }
            }
            if let sendingReply {
                sendingCell(sendingReply)
            }
            AdviceBlocks(session: session, subject: thread.id)
            if replying {
                replyField
            }
            if let error {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack(spacing: 12) {
                if placed.outdated {
                    Text("The lines changed since. Shown where they were.")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .lineLimit(2)
                        .fixedSize(horizontal: false, vertical: true)
                }
                Spacer(minLength: 4)
                if let url = thread.comments.first.flatMap({ URL(string: $0.url) }) {
                    Button("Open on GitHub") { openURL(url) }
                        .buttonStyle(.plain)
                        .fixedSize()
                }
                if thread.canResolve {
                    Button { setResolved(!thread.resolved) } label: {
                        // The same width while GitHub answers: the row
                        // does not move under the pointer.
                        Text(thread.resolved ? "Unresolve" : "Resolve")
                            .opacity(resolving ? 0 : 1)
                            .overlay {
                                if resolving { ProgressView().controlSize(.mini) }
                            }
                    }
                    .buttonStyle(.plain)
                    .fixedSize()
                    .disabled(!canResolve)
                    .help(thread.resolved ? "Open this thread again on GitHub" : "Mark this thread resolved on GitHub")
                    .accessibilityLabel(resolving
                        ? (thread.resolved ? "Opening again" : "Resolving")
                        : (thread.resolved ? "Unresolve" : "Resolve"))
                }
                if thread.canReply, !replying {
                    Button("Reply", action: startReply)
                        .controlSize(.small)
                        .fixedSize()
                        .disabled(!canStartReply || !canReply)
                        .help(canReply
                            ? "Write a reply; it is posted on GitHub when you send it"
                            : "A review of yours waits on GitHub: a reply would join it and nobody would see it")
                }
            }
            .font(Metrics.caption)
        }
        .padding(12)
    }

    /// The reply on its way to GitHub, as the thread's last comment,
    /// greyed, until GitHub's answer takes its place.
    private func sendingCell(_ text: String) -> some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 5) {
                Text("You").font(Metrics.captionBold)
                ProgressView().controlSize(.mini)
                Text("Sending…")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
            }
            .lineLimit(1)
            Text(CommentCard.rendered(text))
                .font(.system(size: 13))
                .fixedSize(horizontal: false, vertical: true)
        }
        .opacity(0.55)
        .padding(.leading, 12)
        .overlay(alignment: .leading) { Rectangle().fill(Theme.Surfaces.hairline).frame(width: 2) }
        .accessibilityElement(children: .combine)
        .accessibilityLabel("Your reply, being sent")
    }

    /// The reply, written in place; Post Reply sends it to GitHub.
    private var replyField: some View {
        VStack(alignment: .leading, spacing: 6) {
            TextEditor(text: $reply)
            .font(.system(size: 13))
            .scrollContentBackground(.hidden)
            .padding(4)
            .frame(minHeight: 48, maxHeight: 140)
            .fixedSize(horizontal: false, vertical: true)
            .background(RoundedRectangle(cornerRadius: 5).fill(Theme.Surfaces.sidebar))
            .overlay(RoundedRectangle(cornerRadius: 5).stroke(Theme.Interaction.focus, lineWidth: 1.5))
            .focused($replyFocused)
            .accessibilityLabel("Reply")
            HStack(spacing: 8) {
                Text("Posted on GitHub when you send it · Markdown")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                Spacer(minLength: 4)
                Button("Cancel", action: cancelReply)
                    .fixedSize()
                Button("Post Reply", action: sendReply)
                    // A comment's Save has ⌘↩ too: the two are never open at once.
                    .keyboardShortcut(.return, modifiers: .command)
                    .buttonStyle(.borderedProminent)
                    .fixedSize()
                    .disabled(!canSendReply)
                    .help("Post this reply on GitHub (⌘↩)")
            }
            .controlSize(.small)
        }
        .onAppear { replyFocused = true }
    }

    private var foldedRow: some View {
        HStack(spacing: 6) {
            Image(systemName: "checkmark")
                .font(.system(size: 10, weight: .semibold))
                .foregroundStyle(Theme.Surfaces.textSecondary)
            Text("Resolved")
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
            Text(summary)
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .lineLimit(1)
            Spacer(minLength: 4)
            Button("Show", action: toggleFold)
                .buttonStyle(.link)
                .font(Metrics.caption)
        }
        .padding(.horizontal, 12)
        .frame(height: 28)
    }

    /// "alex: Should this fall back to the old store?"
    private var summary: String {
        guard let first = thread.comments.first else { return "" }
        let text = first.text.replacingOccurrences(of: "\n", with: " ")
        return first.mine ? "You: \(text)" : first.author.isEmpty ? text : "\(first.author): \(text)"
    }

    private func tag(_ title: String, _ color: Color) -> some View {
        Text(title)
            .font(.system(size: 10, weight: .medium))
            .foregroundStyle(color)
            .padding(.horizontal, 5)
            .frame(height: 16)
            .overlay(Capsule().stroke(color.opacity(0.6)))
            .fixedSize()
    }
}

/// Something the user must know about the pull request on GitHub
/// before they post: what it is, a way to GitHub, and Read Again.
struct PullNote: View {
    let text: String
    let link: URL?
    let readAgain: () -> Void
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(verbatim: text)
                .font(Metrics.caption)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            HStack(spacing: 10) {
                if let link {
                    Button("Open on GitHub") { openURL(link) }
                }
                Button("Read Again", action: readAgain)
                    .help("Ask GitHub for the pull request again")
            }
            .controlSize(.small)
        }
        .padding(8)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: 6).fill(Theme.States.needsReview.opacity(0.12)))
        .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.States.needsReview.opacity(0.5)))
        .accessibilityElement(children: .contain)
    }
}

/// The inspector's one list of a review: the user's comments and the
/// agent's findings together, in reading order. A click goes to one.
struct CommentsSection: View {
    @Bindable var viewModel: ChangesViewModel

    var body: some View {
        let items = viewModel.reviewItems
        let findings = viewModel.pendingFindingCount
        let hasFindings = !(viewModel.agentReview?.findings.isEmpty ?? true)
        let hasThreads = !viewModel.reviewThreads.isEmpty
        let waiting = viewModel.mineCount + findings + viewModel.openThreadCount
        VStack(alignment: .leading, spacing: 8) {
            if let pull = viewModel.pull {
                Button("Submit Review…") { viewModel.startSubmit() }
                    .disabled(viewModel.composer != nil || pull.pending != nil)
                    .help(pull.pending == nil
                        ? "Choose a verdict and which of your comments to post on GitHub; nothing is sent before you confirm"
                        : "A review of yours waits on GitHub: submit or discard it there first")
                if let pending = pull.pending {
                    PullNote(
                        text: ChangesViewModel.pendingNote(pending), link: URL(string: pending.url),
                        readAgain: { Task { await viewModel.readPullAgain() } }
                    )
                }
                if let note = viewModel.postedNote {
                    PullNote(
                        text: note, link: URL(string: pull.url),
                        readAgain: { Task { await viewModel.readPullAgain() } }
                    )
                }
            }
            Text(hasFindings
                ? "Comments and findings · \(waiting)"
                : hasThreads ? "Comments and threads · \(waiting)" : "Comments · \(viewModel.mineCount)")
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .monospacedDigit()
            if hasFindings || hasThreads || viewModel.doneCommentCount > 0 {
                HStack(spacing: 4) {
                    chip(.all, "All")
                    chip(.mine, "Mine · \(viewModel.mineCount + viewModel.myOpenThreadCount)")
                    if hasFindings { chip(.findings, "Findings · \(findings)") }
                    if hasThreads { chip(.threads, "Threads · \(viewModel.reviewThreads.count)") }
                    if viewModel.doneCommentCount > 0 { chip(.done, "Done · \(viewModel.doneCommentCount)") }
                    Spacer(minLength: 0)
                }
            }
            if items.isEmpty {
                Text(empty)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                VStack(spacing: 0) {
                    ForEach(items) { item in
                        row(item)
                    }
                }
                .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
                .overlay(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Surfaces.hairline))
            }
        }
    }

    private var empty: String {
        switch viewModel.itemFilter {
        case .findings: "No finding waits for you."
        case .done: "No comment is marked done."
        case .threads: "This pull request has no thread."
        case .all, .mine:
            viewModel.reviewComments.isEmpty
                ? "Select lines by their numbers, then Comment (\(Shortcut.commentLines.keys)). Comments are private drafts: nothing is posted\(viewModel.pull == nil ? "" : " before you submit a review")."
                : "Every comment is done."
        }
    }

    private func chip(_ filter: ChangesViewModel.ItemFilter, _ title: String) -> some View {
        let on = viewModel.itemFilter == filter
        return Button { viewModel.itemFilter = filter } label: {
            Text(title)
                .font(Metrics.caption)
                .monospacedDigit()
                .lineLimit(1)
                .foregroundStyle(on ? Theme.Surfaces.text : Theme.Surfaces.textSecondary)
                .padding(.horizontal, 7)
                .frame(height: 20)
                .background(Capsule().fill(on ? Theme.Interaction.selection : Color.clear))
                .overlay(Capsule().stroke(Theme.Surfaces.controlBorder))
                .contentShape(Capsule())
        }
        .buttonStyle(.plain)
        .fixedSize()
        .accessibilityAddTraits(on ? .isSelected : [])
    }

    private func row(_ item: ChangesViewModel.ReviewItem) -> some View {
        Button { Task { await viewModel.show(item) } } label: {
            VStack(alignment: .leading, spacing: 3) {
                HStack(spacing: 5) {
                    switch item.kind {
                    case .comment(let comment):
                        Image(systemName: comment.done ? "checkmark" : "lock").font(.system(size: 10))
                    case .finding(let finding):
                        Image(systemName: "sparkle")
                            .font(.system(size: 10))
                            .foregroundStyle(Theme.Provenance.agent)
                        SeverityBadge(severity: finding.severity)
                    case .thread(let thread):
                        Image(systemName: thread.resolved ? "checkmark" : "bubble.left.and.bubble.right")
                            .font(.system(size: 10))
                        if thread.comments.first?.mine == true {
                            Text("You").font(Metrics.captionBold)
                        }
                    }
                    Text(item.label)
                        .font(.system(size: 11, design: .monospaced))
                        .lineLimit(1)
                        .truncationMode(.middle)
                    Spacer(minLength: 4)
                    Text(item.state).font(Metrics.caption).lineLimit(1).fixedSize()
                }
                .foregroundStyle(Theme.Surfaces.textSecondary)
                Text(CommentCard.rendered(item.text))
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.Surfaces.text)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
            .padding(8)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(item.id == viewModel.itemShown ? Theme.Interaction.selection.opacity(0.5) : Color.clear)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(!item.reachable)
        .opacity(item.reachable ? 1 : 0.6)
        .help(item.reachable ? "Go to it in the code" : "Its file does not change in the range on screen")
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
