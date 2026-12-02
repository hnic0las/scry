import SwiftUI

/// "Agent review" at the top of a review's inspector: asking Claude Code
/// to review the range on screen, and where that stands. The agent
/// proposes; nothing is kept until the user says so.
struct AgentReviewBlock: View {
    @Bindable var viewModel: ChangesViewModel
    let state: ChangesViewModel.ReviewState

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            Text("Agent review")
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
            switch state {
            case .notAsked(let watching):
                // Each on its line: side by side, the inspector cuts the
                // button's title.
                reviewButton("Review with Claude")
                Presence(watching: watching)
                detail("Claude Code reads the range on screen and proposes findings. You keep or dismiss each one. Nothing is posted.")
            case .waiting(let seconds, let range):
                ReviewBox(strip: .dashed) {
                    HStack {
                        ProgressView().controlSize(.small)
                        Text("Claude Code is reviewing…").font(Metrics.headline)
                        Spacer()
                        Text(Self.elapsed(seconds))
                            .font(Metrics.callout)
                            .monospacedDigit()
                            .foregroundStyle(Theme.Surfaces.textSecondary)
                    }
                    detail("\(range). This can take a few minutes. Keep reading: the findings arrive here when it is done.")
                    Button("Cancel") { Task { await viewModel.cancelReview() } }
                }
                earlier
            case .noSession:
                ReviewBox(strip: nil) {
                    HStack(spacing: 6) {
                        PresenceDot(watching: false)
                        Text("Waiting for Claude Code").font(Metrics.headline)
                    }
                    detail("The review is queued. Open Claude Code in this repository and it starts right away.")
                    HStack {
                        Button("Cancel") { Task { await viewModel.cancelReview() } }
                        SettingsLink { Text("Plugin not set up? Settings › Agent…") }
                            .buttonStyle(.link)
                    }
                }
                earlier
            case .noAnswer:
                ReviewBox(strip: nil) {
                    Label {
                        Text("No answer from Claude Code").font(Metrics.headline)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.Severity.warning)
                    }
                    detail("Nothing came back after half an hour. Look at your Claude Code session: it may be busy or waiting for you. A session opened now would not pick this ask up: cancel it and ask again.")
                    Button("Cancel") { Task { await viewModel.cancelReview() } }
                }
                earlier
            case .answered(let answer):
                ReviewBox(strip: .solid) {
                    reviewedBy(answer)
                    Text(viewModel.findingsSummary + (viewModel.pendingFindingCount > 0
                        ? " Each one waits for you: keep it as your comment, or dismiss it." : ""))
                        .font(Metrics.callout)
                        .fixedSize(horizontal: false, vertical: true)
                    if !answer.text.isEmpty {
                        Text(CommentCard.rendered(answer.text))
                            .font(Metrics.callout)
                            .foregroundStyle(Theme.Surfaces.textSecondary)
                            .fixedSize(horizontal: false, vertical: true)
                            .textSelection(.enabled)
                    }
                    footer(answer)
                }
                findingActions
            case .stale(let answer):
                ReviewBox(strip: .stale) {
                    Label {
                        Text("About an earlier branch").font(Metrics.captionBold)
                    } icon: {
                        Image(systemName: "clock").foregroundStyle(Theme.Surfaces.textSecondary)
                    }
                    detail("The branch changed after this review. Its findings are kept; those on changed lines are marked outdated.")
                    Text(viewModel.findingsSummary)
                        .font(Metrics.callout)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                    Text("Reviewed by \(answer.by) · \(Moment.relative(answer.at, now: viewModel.session.reviewNow))")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .help(Moment.exact(answer.at))
                    HStack {
                        Spacer()
                        reviewButton("Review Again")
                    }
                }
                findingActions
            case .failed(let answer):
                ReviewBox(strip: nil) {
                    Label {
                        Text("Claude Code reported a problem").font(Metrics.headline)
                    } icon: {
                        Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.Severity.warning)
                    }
                    detail("Look at your Claude Code session, then ask again.")
                    Text(answer.text)
                        .font(Metrics.code)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                        .textSelection(.enabled)
                    Text("\(answer.byName) · \(Moment.relative(answer.at, now: viewModel.session.reviewNow))")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                    HStack {
                        Spacer()
                        reviewButton("Review Again")
                    }
                }
            }
            if let error = viewModel.reviewError {
                Text(error)
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.Severity.error)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Agent review")
    }

    /// "42 s", "3 min".
    static func elapsed(_ seconds: Int) -> String {
        seconds < 60 ? "\(seconds) s" : "\(seconds / 60) min"
    }

    private func reviewButton(_ title: String) -> some View {
        Button { Task { await viewModel.reviewWithAgent() } } label: {
            Label(title, systemImage: "sparkle")
        }
        .fixedSize()
        .help(Shortcut.reviewWithClaude.help("Ask Claude Code to review \(viewModel.reviewScope)"))
    }

    private func reviewedBy(_ answer: AgentReviewAnswer) -> some View {
        Label {
            Text("Reviewed by \(Text(answer.by).font(.system(size: 11, design: .monospaced)))")
                .font(Metrics.captionBold)
        } icon: {
            Image(systemName: "sparkle").foregroundStyle(Theme.Provenance.agent)
        }
    }

    private func footer(_ answer: AgentReviewAnswer) -> some View {
        HStack {
            Text(Moment.relative(answer.at, now: viewModel.session.reviewNow))
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .help(Moment.exact(answer.at))
            Spacer()
            reviewButton("Review Again")
        }
    }

    /// While asked again: the last review, quiet.
    @ViewBuilder
    private var earlier: some View {
        if let answer = viewModel.agentReview?.answer, !answer.failed {
            detail("Until then, the last review: \(viewModel.findingsSummary)")
            findingActions
        }
    }

    /// "Dismiss All Pending" and "Show dismissed · 2".
    @ViewBuilder
    private var findingActions: some View {
        let dismissed = viewModel.dismissedFindingCount
        if viewModel.pendingFindingCount > 0 || dismissed > 0 {
            HStack(spacing: 10) {
                if viewModel.pendingFindingCount > 0 {
                    Button("Dismiss All Pending") { Task { await viewModel.dismissPendingFindings() } }
                        .controlSize(.small)
                        .help("Dismiss every finding you have not kept")
                }
                Spacer(minLength: 0)
                if dismissed > 0 {
                    Toggle("Show dismissed · \(dismissed)", isOn: $viewModel.showsDismissedFindings)
                        .toggleStyle(.button)
                        .controlSize(.mini)
                        .help("Bring the dismissed findings back, dimmed, each with Restore")
                }
            }
        }
    }

    private func detail(_ text: String) -> some View {
        Text(text)
            .font(Metrics.callout)
            .foregroundStyle(Theme.Surfaces.textSecondary)
            .fixedSize(horizontal: false, vertical: true)
    }
}

/// A box with the agent's provenance strip on its left edge: dashed
/// while asked or pending, solid once answered, grey dashed once stale.
struct ReviewBox<Content: View>: View {
    enum Strip {
        case dashed
        case solid
        case stale
    }

    let strip: Strip?
    var padding: CGFloat = 10
    var spacing: CGFloat = 6
    @ViewBuilder let content: () -> Content

    var body: some View {
        VStack(alignment: .leading, spacing: spacing, content: content)
            .padding(padding)
            .padding(.leading, strip == nil ? 0 : 3)
            .frame(maxWidth: .infinity, alignment: .leading)
            .background(
                RoundedRectangle(cornerRadius: Metrics.cardCornerRadius)
                    .fill(Theme.Surfaces.pane)
                    .stroke(Theme.Surfaces.hairline)
            )
            .overlay(alignment: .leading) {
                if let strip {
                    AgentStripLine()
                        .stroke(
                            strip == .stale ? Theme.Sides.base : Theme.Provenance.agent,
                            style: StrokeStyle(lineWidth: 3, lineCap: .round, dash: strip == .solid ? [] : [4, 4])
                        )
                        .frame(width: 3)
                        .padding(.vertical, 8)
                        .padding(.leading, 5)
                }
            }
    }
}

private struct AgentStripLine: Shape {
    func path(in rect: CGRect) -> Path {
        var path = Path()
        path.move(to: CGPoint(x: rect.midX, y: rect.minY))
        path.addLine(to: CGPoint(x: rect.midX, y: rect.maxY))
        return path
    }
}

/// "High", "Medium" or "Low", with its glyph: the word always, the
/// colour beside it.
struct SeverityBadge: View {
    let severity: FindingSeverity

    private var word: String {
        switch severity {
        case .high: "High"
        case .medium: "Medium"
        case .low: "Low"
        }
    }

    private var glyph: String {
        switch severity {
        case .high: "exclamationmark.octagon"
        case .medium: "exclamationmark.triangle"
        case .low: "info.circle"
        }
    }

    private var colour: Color {
        switch severity {
        case .high: Theme.Severity.error
        case .medium: Theme.Severity.warning
        case .low: Theme.Severity.info
        }
    }

    var body: some View {
        HStack(spacing: 3) {
            Image(systemName: glyph).font(.system(size: 9, weight: .semibold))
            Text(word).font(.system(size: 10, weight: .medium))
        }
        .foregroundStyle(colour)
        .padding(.horizontal, 5)
        .frame(height: 16)
        .overlay(Capsule().stroke(colour.opacity(0.6)))
        .fixedSize()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel("\(word) severity")
    }
}

/// A finding of the agent under its lines: a proposal, with the dashed
/// agent strip, until the user keeps it as a comment or dismisses it.
struct FindingCard: View {
    let placed: PlacedFinding
    /// Who made it: "claude-code".
    let by: String
    /// It is the one ⌥⌘Y keeps and ⌥⌘⌫ dismisses: the keys show.
    let inHand: Bool
    /// Keep waits while a comment is being written.
    let canKeep: Bool
    let keep: () -> Void
    let dismiss: () -> Void
    let restore: () -> Void

    private var finding: ReviewFinding { placed.finding }
    private var dismissed: Bool { finding.state == .dismissed }

    /// "line 20", "lines 14–16".
    private var lines: String {
        placed.first == placed.last ? "line \(placed.first)" : "lines \(placed.first)–\(placed.last)"
    }

    var body: some View {
        ReviewBox(strip: .dashed, padding: 12, spacing: 8) {
            HStack(spacing: 6) {
                Image(systemName: "sparkle")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.Provenance.agent)
                Text("Finding").font(Metrics.captionBold).lineLimit(1).fixedSize()
                SeverityBadge(severity: finding.severity)
                Text("\(by) · \(placed.outdated ? "was on \(lines)" : lines) · \(dismissed ? "dismissed" : "pending")")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
                if placed.outdated {
                    Text("May be outdated")
                        .font(.system(size: 10, weight: .medium))
                        .foregroundStyle(Theme.States.needsReview)
                        .padding(.horizontal, 5)
                        .frame(height: 16)
                        .overlay(Capsule().stroke(Theme.States.needsReview.opacity(0.6)))
                        .fixedSize()
                }
            }
            if placed.outdated, !finding.on.isEmpty {
                // The text it was made on.
                Text(finding.on.joined(separator: "\n"))
                    .font(Metrics.code)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(8)
                    .padding(8)
                    .frame(maxWidth: .infinity, alignment: .leading)
                    .background(RoundedRectangle(cornerRadius: 5).fill(Theme.Surfaces.sidebar))
            }
            Text(CommentCard.rendered(finding.text))
                .font(.system(size: 13))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            // A narrow column drops the note, then the keys, before a
            // button is cut.
            ViewThatFits(in: .horizontal) {
                actions(note: true, keys: true)
                actions(note: false, keys: true)
                actions(note: false, keys: false)
            }
            .font(Metrics.caption)
        }
        .opacity(dismissed ? 0.6 : 1)
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Finding of the agent on \(lines), \(dismissed ? "dismissed" : "pending")")
    }

    private func actions(note: Bool, keys: Bool) -> some View {
        HStack(spacing: 12) {
            if note {
                Text(dismissed
                    ? "Dismissed: the next review is told to leave it out."
                    : "A proposal from the agent. Nothing is kept until you say so.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                    .fixedSize()
            }
            Spacer(minLength: 4)
            if dismissed {
                Button("Restore", action: restore)
                    .controlSize(.small)
                    .fixedSize()
                    .help("Make it a proposal again")
            } else {
                Button(action: dismiss) {
                    HStack(spacing: 5) {
                        Text("Dismiss")
                        if inHand, keys {
                            Text(Shortcut.dismissFinding.keys).foregroundStyle(Theme.Surfaces.textSecondary)
                        }
                    }
                }
                .buttonStyle(.plain)
                .fixedSize()
                .help(Shortcut.dismissFinding.help("It leaves the code and the list"))
                keep(primary: inHand, keys: keys)
            }
        }
    }

    @ViewBuilder
    private func keep(primary: Bool, keys: Bool) -> some View {
        let button = Button(action: keep) {
            HStack(spacing: 5) {
                Text("Keep as My Comment")
                if primary, keys { Text(Shortcut.keepFinding.keys).opacity(0.8) }
            }
        }
        .controlSize(.small)
        .fixedSize()
        .disabled(!canKeep)
        .help(Shortcut.keepFinding.help("It becomes a private draft of yours, which you can edit"))
        if primary { button.buttonStyle(.borderedProminent) } else { button }
    }
}

/// "✦ 2" in a file's row: the findings that wait for the user.
struct FindingCount: View {
    let count: Int

    var body: some View {
        HStack(spacing: 2) {
            Image(systemName: "sparkle").font(.system(size: 10))
            Text("\(count)").font(Metrics.caption).monospacedDigit()
        }
        .foregroundStyle(Theme.Provenance.agent)
        .help(count == 1 ? "1 finding of the agent waits for you" : "\(count) findings of the agent wait for you")
        .accessibilityLabel(count == 1 ? "1 pending finding" : "\(count) pending findings")
    }
}

/// ⇧⌥⌘↓ and ⇧⌥⌘↑ in the window it is in. SwiftUI's key equivalents do
/// not tell these from ⌥⌘↓ and ⌥⌘↑ (next and previous change), which
/// took them: the keys are read before, with every modifier counted.
struct ItemStepKeys: NSViewRepresentable {
    /// Goes to the next item, or to the previous one.
    let step: (_ forward: Bool) -> Void

    func makeNSView(context: Context) -> MonitorView {
        MonitorView(step: step)
    }

    func updateNSView(_ view: MonitorView, context: Context) {
        view.step = step
    }

    final class MonitorView: NSView {
        var step: (Bool) -> Void
        private var monitor: Any?

        init(step: @escaping (Bool) -> Void) {
            self.step = step
            super.init(frame: .zero)
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError("not in a nib") }

        // Clicks go to the views above.
        override func hitTest(_ point: NSPoint) -> NSView? { nil }

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            if let monitor { NSEvent.removeMonitor(monitor) }
            monitor = nil
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
                // Not `?? event`: that would hand back a key taken here.
                guard let self else { return event }
                return self.handle(event)
            }
        }

        private func handle(_ event: NSEvent) -> NSEvent? {
            guard let window, event.window === window,
                  let forward = Self.direction(keyCode: event.keyCode, modifiers: event.modifierFlags)
            else { return event }
            step(forward)
            return nil
        }

        /// Down is forward, up is back; `nil` for any other key, or
        /// other modifiers than shift, option and command.
        static func direction(keyCode: UInt16, modifiers: NSEvent.ModifierFlags) -> Bool? {
            let held = modifiers.intersection([.shift, .option, .command, .control])
            guard held == [.shift, .option, .command] else { return nil }
            switch keyCode {
            case 125: return true
            case 126: return false
            default: return nil
            }
        }
    }
}
