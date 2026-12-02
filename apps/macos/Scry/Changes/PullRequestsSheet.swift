import SwiftUI

/// The sheet of a repository's open pull requests: the queue on the
/// left, the selected one on the right, and Review to read its code.
struct PullRequestsSheet: View {
    @Bindable var viewModel: PullRequestsViewModel
    let cancel: () -> Void

    static let size = CGSize(width: 880, height: 560)
    static let listWidth: CGFloat = 320

    var body: some View {
        VStack(spacing: 0) {
            HStack(spacing: 0) {
                list
                    .frame(width: Self.listWidth)
                    .background(Theme.Surfaces.sidebar)
                Rectangle().fill(Theme.Surfaces.hairline).frame(width: 1)
                detail
                    .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
                    .background(Theme.Surfaces.pane)
            }
            Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1)
            footer
        }
        .frame(width: Self.size.width, height: Self.size.height)
        .task { await viewModel.load() }
    }

    // MARK: The queue

    private var list: some View {
        VStack(alignment: .leading, spacing: 0) {
            VStack(alignment: .leading, spacing: 2) {
                Text("Pull requests")
                    .font(.title3.weight(.semibold))
                Text(viewModel.repository)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
            }
            .padding(.horizontal, 14)
            .padding(.top, 14)
            .padding(.bottom, 8)
            TextField("Filter by title, author or number", text: $viewModel.filter)
                .textFieldStyle(.roundedBorder)
                .controlSize(.small)
                .padding(.horizontal, 12)
                .padding(.bottom, 8)
                .disabled(viewModel.queue == nil)
            Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1)
            if let error = viewModel.error {
                message(error, color: Theme.Severity.error)
            } else if viewModel.queue == nil {
                HStack(spacing: 8) {
                    ProgressView().controlSize(.small)
                    Text("Reading GitHub…").foregroundStyle(Theme.Surfaces.textSecondary)
                }
                .font(Metrics.callout)
                .padding(14)
                Spacer(minLength: 0)
            } else if viewModel.queue?.pulls.isEmpty == true {
                message("No pull request is open in this repository.", color: Theme.Surfaces.textSecondary)
            } else if viewModel.sections.isEmpty {
                VStack(alignment: .leading, spacing: 8) {
                    Text("No pull request listed matches the filter.")
                        .font(Metrics.callout)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                    if let number = viewModel.numberAsked {
                        Button { Task { await viewModel.select(number) } } label: {
                            Text(verbatim: "Read #\(number)")
                        }
                        .controlSize(.small)
                        .help("Read this pull request from GitHub, open or not")
                    }
                }
                .padding(14)
                Spacer(minLength: 0)
            } else {
                ScrollView(.vertical) {
                    LazyVStack(alignment: .leading, spacing: 0) {
                        ForEach(viewModel.sections) { section in
                            Text("\(section.title) · \(section.rows.count)")
                                .font(Metrics.captionBold)
                                .foregroundStyle(Theme.Surfaces.textSecondary)
                                .monospacedDigit()
                                .padding(.horizontal, 14)
                                .padding(.top, 10)
                                .padding(.bottom, 4)
                            ForEach(section.rows, id: \.number) { row in
                                PullRowView(row: row, selected: row.number == viewModel.selection)
                                    .contentShape(Rectangle())
                                    .onTapGesture(count: 2) {
                                        Task {
                                            await viewModel.select(row.number)
                                            await viewModel.confirm()
                                        }
                                    }
                                    .onTapGesture { Task { await viewModel.select(row.number) } }
                                    .accessibilityAddTraits(row.number == viewModel.selection ? .isSelected : [])
                            }
                        }
                        if let more = viewModel.moreText {
                            Text(more)
                                .font(Metrics.caption)
                                .foregroundStyle(Theme.Surfaces.textTertiary)
                                .padding(14)
                        }
                    }
                    .padding(.bottom, 8)
                }
            }
        }
    }

    private func message(_ text: String, color: Color) -> some View {
        VStack(alignment: .leading) {
            Text(text)
                .font(Metrics.callout)
                .foregroundStyle(color)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .padding(14)
            Spacer(minLength: 0)
        }
    }

    // MARK: The pull request

    @ViewBuilder
    private var detail: some View {
        if let number = viewModel.selection {
            ScrollView(.vertical) {
                VStack(alignment: .leading, spacing: 14) {
                    if let row = viewModel.selectedRow { PullHeader(row: row, page: viewModel.page) }
                    if let error = viewModel.pageError {
                        Text(error)
                            .font(Metrics.callout)
                            .foregroundStyle(Theme.Severity.error)
                            .textSelection(.enabled)
                            .fixedSize(horizontal: false, vertical: true)
                    } else if let page = viewModel.page {
                        PullPageBody(page: page)
                    } else {
                        HStack(spacing: 8) {
                            ProgressView().controlSize(.small)
                            Text(verbatim: "Reading #\(number)…").foregroundStyle(Theme.Surfaces.textSecondary)
                        }
                        .font(Metrics.callout)
                    }
                }
                .padding(18)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
        } else if viewModel.error == nil, viewModel.queue != nil {
            Text("Select a pull request to read it.")
                .font(Metrics.callout)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .padding(18)
        }
    }

    private var footer: some View {
        HStack(spacing: 10) {
            Button { Task { await viewModel.load() } } label: {
                Image(systemName: "arrow.clockwise")
            }
            .disabled(viewModel.loading)
            .help("Read GitHub again")
            .accessibilityLabel("Refresh")
            if viewModel.opening {
                ProgressView().controlSize(.small)
                Text("Fetching the commits…")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
            } else if let error = viewModel.openError {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .lineLimit(2)
                    .textSelection(.enabled)
            } else {
                Text("Read only: nothing is posted to GitHub. The commits are fetched beside your branches, none of which moves.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(2)
            }
            Spacer(minLength: 8)
            Button("Cancel", action: cancel)
                .keyboardShortcut(.cancelAction)
            Button("Review") { Task { await viewModel.confirm() } }
                .keyboardShortcut(.defaultAction)
                .disabled(!viewModel.canOpen)
                .help("Fetch its commits and read the code")
        }
        .padding(.horizontal, 14)
        .padding(.vertical, 10)
    }
}

/// One pull request of the queue.
struct PullRowView: View {
    let row: PullRow
    let selected: Bool

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            HStack(spacing: 6) {
                Text(row.title)
                    .font(.system(size: 12, weight: .semibold))
                    .foregroundStyle(Theme.Surfaces.text)
                    .lineLimit(1)
                Spacer(minLength: 4)
                PullCheckMark(state: row.checks)
                PullDecisionMark(decision: row.decision)
            }
            HStack(spacing: 5) {
                // Verbatim: a number is not grouped by thousands.
                Text(verbatim: "#\(row.number) · \(row.author.isEmpty ? "ghost" : row.author) · \(row.age)")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
                if row.draft { PullTag(title: "Draft", color: Theme.Surfaces.textSecondary) }
                Spacer(minLength: 4)
                ChangesCounts(added: row.added, removed: row.removed)
            }
        }
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            RoundedRectangle(cornerRadius: 5).fill(selected ? Theme.Interaction.selection : Color.clear)
        )
        .padding(.horizontal, 4)
        .accessibilityElement(children: .combine)
    }
}

/// Where the checks stand: a mark, and nothing when none runs.
struct PullCheckMark: View {
    let state: PullCheckState

    var body: some View {
        switch state {
        case .passed: mark("checkmark.circle.fill", Theme.States.resolved, "Checks passed")
        case .failed: mark("xmark.circle.fill", Theme.Severity.error, "Checks failed")
        case .pending: mark("clock", Theme.States.needsReview, "Checks running")
        case .skipped: mark("minus.circle", Theme.Surfaces.textSecondary, "Check skipped")
        case .none: EmptyView()
        }
    }

    private func mark(_ symbol: String, _ color: Color, _ label: String) -> some View {
        Image(systemName: symbol)
            .font(.system(size: 11))
            .foregroundStyle(color)
            .help(label)
            .accessibilityLabel(label)
    }
}

/// What the reviews add up to.
struct PullDecisionMark: View {
    let decision: PullDecision

    var body: some View {
        switch decision {
        case .approved: mark("checkmark.seal.fill", Theme.States.resolved, "Approved")
        case .changesRequested: mark("exclamationmark.bubble.fill", Theme.Severity.error, "Changes requested")
        case .required: mark("eye", Theme.Surfaces.textSecondary, "Review required")
        case .none: EmptyView()
        }
    }

    private func mark(_ symbol: String, _ color: Color, _ label: String) -> some View {
        Image(systemName: symbol)
            .font(.system(size: 11))
            .foregroundStyle(color)
            .help(label)
            .accessibilityLabel(label)
    }
}

struct PullTag: View {
    let title: String
    let color: Color

    var body: some View {
        Text(title)
            .font(.system(size: 10, weight: .medium))
            .foregroundStyle(color)
            .padding(.horizontal, 5)
            .frame(height: 16)
            .overlay(Capsule().stroke(color.opacity(0.6)))
            .fixedSize()
    }
}

/// The top of a pull request's page: what the queue already knows, then
/// its state once the page is read.
struct PullHeader: View {
    let row: PullRow
    let page: PullPage?
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline, spacing: 6) {
                Text(row.title)
                    .font(.title3.weight(.semibold))
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
                Text(verbatim: "#\(row.number)")
                    .font(.title3)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
            }
            HStack(spacing: 6) {
                state
                Text(PullRequestsViewModel.sentence(row))
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(2)
                    .textSelection(.enabled)
            }
            HStack(spacing: 8) {
                ChangesCounts(added: row.added, removed: row.removed)
                Text(facts)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .monospacedDigit()
                    .lineLimit(1)
                Spacer(minLength: 4)
                if let url = page.flatMap({ URL(string: $0.url) }) {
                    Button("Open on GitHub") { openURL(url) }
                        .buttonStyle(.link)
                        .font(Metrics.caption)
                }
            }
            if let labels = page?.labels, !labels.isEmpty {
                HStack(spacing: 4) {
                    ForEach(labels, id: \.self) { PullTag(title: $0, color: Theme.Surfaces.textSecondary) }
                }
            }
        }
    }

    @ViewBuilder
    private var state: some View {
        switch page?.state {
        case .merged: PullTag(title: "Merged", color: Theme.Provenance.agent)
        case .closed: PullTag(title: "Closed", color: Theme.Severity.error)
        default:
            if row.draft {
                PullTag(title: "Draft", color: Theme.Surfaces.textSecondary)
            } else {
                PullTag(title: "Open", color: Theme.States.resolved)
            }
        }
    }

    /// "14 files · changed 3 d ago · 3 threads, 2 open".
    private var facts: String {
        var parts = [row.files == 1 ? "1 file" : "\(row.files) files"]
        parts.append(row.age == "now" ? "changed just now" : "changed \(row.age) ago")
        if let threads = page.flatMap(PullRequestsViewModel.threads) { parts.append(threads) }
        return parts.joined(separator: " · ")
    }
}

/// What the page adds to the header: the description, who reviews, the
/// checks, and what was said outside the code.
struct PullPageBody: View {
    let page: PullPage
    @Environment(\.openURL) private var openURL

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            if !page.notices.isEmpty {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(page.notices, id: \.self) { notice in
                        Text(notice)
                    }
                }
                .font(Metrics.caption)
                .foregroundStyle(Theme.States.needsReview)
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
            }
            section("Description") {
                if page.body.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty {
                    Text("No description.")
                        .foregroundStyle(Theme.Surfaces.textTertiary)
                } else {
                    Text(CommentCard.rendered(PullRequestsViewModel.readable(page.body)))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            if !page.reviewers.isEmpty {
                section("Reviewers") {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(page.reviewers, id: \.name) { reviewer in
                            HStack(spacing: 6) {
                                verdictMark(reviewer.verdict)
                                Text(reviewer.name)
                                Text(PullRequestsViewModel.verdict(reviewer.verdict))
                                    .foregroundStyle(Theme.Surfaces.textSecondary)
                            }
                        }
                    }
                }
            }
            if !page.checks.isEmpty {
                section("Checks · \(PullRequestsViewModel.checks(page.checks))") {
                    VStack(alignment: .leading, spacing: 4) {
                        ForEach(Array(page.checks.enumerated()), id: \.offset) { _, check in
                            HStack(spacing: 6) {
                                PullCheckMark(state: check.state).frame(width: 14)
                                if let url = URL(string: check.url), !check.url.isEmpty {
                                    Button(check.name) { openURL(url) }.buttonStyle(.link)
                                } else {
                                    Text(check.name)
                                }
                            }
                            .lineLimit(1)
                        }
                    }
                }
            }
            if !page.remarks.isEmpty {
                section("Conversation · \(page.remarks.count)") {
                    VStack(alignment: .leading, spacing: 10) {
                        ForEach(Array(page.remarks.enumerated()), id: \.offset) { _, remark in
                            VStack(alignment: .leading, spacing: 3) {
                                HStack(spacing: 5) {
                                    Text(remark.author.isEmpty ? "ghost" : remark.author).font(Metrics.captionBold)
                                    if let verdict = remark.verdict {
                                        Text(PullRequestsViewModel.verdict(verdict))
                                            .font(Metrics.caption)
                                            .foregroundStyle(color(verdict))
                                    }
                                    Text(remark.age == "now" ? "just now" : "\(remark.age) ago")
                                        .font(Metrics.caption)
                                        .foregroundStyle(Theme.Surfaces.textSecondary)
                                        .monospacedDigit()
                                }
                                if !remark.text.isEmpty {
                                    Text(CommentCard.rendered(PullRequestsViewModel.readable(remark.text)))
                                        .textSelection(.enabled)
                                        .fixedSize(horizontal: false, vertical: true)
                                }
                            }
                        }
                    }
                }
            }
        }
        .font(.system(size: 13))
    }

    private func section(_ title: String, @ViewBuilder content: () -> some View) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(title)
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .monospacedDigit()
            content()
        }
        .frame(maxWidth: .infinity, alignment: .leading)
    }

    private func color(_ verdict: PullVerdict) -> Color {
        switch verdict {
        case .approved: Theme.States.resolved
        case .changesRequested: Theme.Severity.error
        case .asked, .commented, .dismissed: Theme.Surfaces.textSecondary
        }
    }

    private func verdictMark(_ verdict: PullVerdict) -> some View {
        let symbol = switch verdict {
        case .approved: "checkmark.circle.fill"
        case .changesRequested: "exclamationmark.circle.fill"
        case .asked: "circle.dotted"
        case .commented: "bubble.left"
        case .dismissed: "minus.circle"
        }
        return Image(systemName: symbol)
            .font(.system(size: 11))
            .foregroundStyle(color(verdict))
            .frame(width: 14)
            .accessibilityHidden(true)
    }
}
