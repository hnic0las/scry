import SwiftUI

/// How much of a commit was read: an empty ring, a part of it, or a full
/// one with a check. Not a control: it follows the files' "Viewed" marks.
struct ReviewRing: View {
    let ring: BranchRing

    static let size: CGFloat = 14

    var body: some View {
        ZStack {
            switch ring {
            case .empty:
                Circle().stroke(Theme.Surfaces.controlBorder, lineWidth: 1)
            case .part:
                Circle().stroke(Theme.Interaction.accent, lineWidth: 1.5)
                HalfDisc().fill(Theme.Interaction.accent).padding(2.5)
            case .full:
                Circle().fill(Theme.Interaction.accent)
                Image(systemName: "checkmark")
                    .font(.system(size: 8, weight: .bold))
                    .foregroundStyle(.white)
            }
        }
        .frame(width: Self.size, height: Self.size)
        .accessibilityLabel(ring == .full ? "Read" : ring == .part ? "Partly read" : "Not read")
    }

    /// The left half of a disc.
    private struct HalfDisc: Shape {
        func path(in rect: CGRect) -> Path {
            var path = Path()
            let centre = CGPoint(x: rect.midX, y: rect.midY)
            path.move(to: centre)
            path.addArc(
                center: centre, radius: rect.width / 2, startAngle: .degrees(90), endAngle: .degrees(270),
                clockwise: false
            )
            path.closeSubpath()
            return path
        }
    }
}

/// The top of the sidebar in a review: which branch against which base,
/// and the way to change them.
struct ReviewSidebarHeader: View {
    let viewModel: ChangesViewModel
    let review: BranchReviewModel

    var body: some View {
        VStack(alignment: .leading, spacing: 3) {
            Text(viewModel.header.title)
                .font(Metrics.headline)
                .lineLimit(1)
                .truncationMode(.middle)
                .help(review.info.branch)
            HStack(spacing: 4) {
                Text(review.info.pull == nil
                    ? "Against \(review.info.base) · \(review.commitsText) ·"
                    : "\(review.info.branch) into \(review.info.base) · \(review.commitsText) ·")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .lineLimit(1)
                    .truncationMode(.middle)
                    .help(review.info.pull.map { "Pull request #" + String($0.number) + ", as GitHub had it when it was opened" } ?? "")
                Button("Change…") { review.change() }
                    .buttonStyle(.link)
                    .font(Metrics.caption)
                    .help(review.info.pull == nil
                        ? "Review another branch, or against another base"
                        : "Read GitHub again, or another pull request")
            }
            HStack(spacing: 4) {
                if let reviewed = review.reviewedText {
                    Text("\(reviewed) ·")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .lineLimit(1)
                }
                if review.lastReview?.state == .nothing {
                    if review.canForgetReviewed {
                        Button("Forget") { Task { await review.forgetReviewed() } }
                            .buttonStyle(.link)
                            .font(Metrics.caption)
                            .help("Forget that you reviewed this branch")
                    } else {
                        Text("nothing new")
                            .font(Metrics.caption)
                            .foregroundStyle(Theme.Surfaces.textSecondary)
                    }
                } else {
                    Button("Mark as Reviewed") { Task { await review.markReviewed() } }
                        .buttonStyle(.link)
                        .font(Metrics.caption)
                        .help("Remember that you read this branch up to its last commit. When it changes, Scry shows what is new since, even after a rebase. Nothing is posted.")
                }
            }
            if let error = review.reviewedError {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .fixedSize(horizontal: false, vertical: true)
            }
            // The branch moved and could not be read again: what is on
            // screen is the review as it was.
            if let error = review.readError {
                Text("Not read again: \(error)")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.warning)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

/// The Range section: all changes, then the branch's commits, oldest
/// first. A click reads one commit, a shift-click the commits from the one
/// shown to that one. Folded, it shows the selected row only.
struct RangeSection: View {
    let viewModel: ChangesViewModel
    @Bindable var review: BranchReviewModel

    @FocusState private var focused: Bool

    static let rowHeight: CGFloat = 38
    /// Beyond this many rows the section scrolls on its own.
    static let visibleRows = 8

    private var ends: ClosedRange<Int>? { viewModel.range.ends }

    var body: some View {
        VStack(alignment: .leading, spacing: 0) {
            Button { review.folded.toggle() } label: {
                HStack(spacing: 6) {
                    Image(systemName: review.folded ? "chevron.right" : "chevron.down")
                        .font(.system(size: 9, weight: .semibold))
                        .frame(width: 10)
                    Text(viewModel.rangeTitle ?? "")
                        .font(Metrics.captionBold)
                        .lineLimit(1)
                    Spacer(minLength: 4)
                    Text(Shortcut.reviewRange.keys)
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textTertiary)
                }
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .padding(.horizontal, 12)
                .frame(height: 24)
                .contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .help(Shortcut.reviewRange.help(review.folded ? "Show every range" : "Show the selected range only"))
            .accessibilityLabel(viewModel.rangeTitle ?? "Range")
            .accessibilityValue(review.folded ? "folded" : "open")

            if review.folded {
                selectedRow
            } else {
                let count = review.info.commits.count + (review.sinceRow == nil ? 1 : 2)
                ScrollViewReader { proxy in
                    ScrollView(.vertical) {
                        VStack(spacing: 0) {
                            allRow
                            sinceRow
                            ForEach(review.info.commits.indices, id: \.self) { at in
                                commitRow(at).id(at)
                            }
                        }
                    }
                    .frame(height: CGFloat(min(count, Self.visibleRows)) * Self.rowHeight)
                    .onAppear {
                        if let end = ends?.upperBound { proxy.scrollTo(end, anchor: .center) }
                    }
                }
            }
        }
        .padding(.bottom, 6)
        .focusable()
        .focusEffectDisabled()
        .focused($focused)
        .onKeyPress(keys: [.upArrow, .downArrow]) { press in
            viewModel.moveRange(down: press.key == .downArrow, extending: press.modifiers.contains(.shift))
            return .handled
        }
        .onExitCommand { viewModel.showAllChanges() }
        // The request is the review's: the section of the next range,
        // a new view, takes the keyboard the arrows left in this one.
        .onChange(of: viewModel.rangeFocusRequest, initial: true) {
            if viewModel.takeRangeFocus() { focused = true }
        }
    }

    /// Folded: the one row of what is read.
    @ViewBuilder
    private var selectedRow: some View {
        switch viewModel.range {
        case .all: allRow
        case let range where range == review.sinceRange: sinceRow
        case .commit(let at): commitRow(Int(at))
        case .commits(let first, let end):
            RangeRow(
                ring: nil, number: nil,
                title: "Commits \(first + 1) to \(end + 1)",
                detail: "\(end - first + 1) commits", trailing: nil, state: .selected
            ) {}
        }
    }

    private var allRow: some View {
        RangeRow(
            ring: review.allRing, number: nil, title: "All changes",
            detail: review.commitsText, trailing: nil,
            state: viewModel.range == .all ? .selected : .plain
        ) { viewModel.showAllChanges() }
    }

    /// "Since your last review", under all changes: the commits not
    /// read then, when a review is remembered.
    @ViewBuilder
    private var sinceRow: some View {
        if let row = review.sinceRow {
            let range = review.sinceRange
            RangeRow(
                ring: nil, number: nil, title: row.title, detail: row.detail, trailing: nil,
                state: range == nil ? .dimmed : viewModel.range == range ? .selected : .plain
            ) {
                if let range { review.select(range, file: viewModel.selected?.path) }
            }
            .disabled(range == nil)
            .help(range == nil
                ? row.detail
                : "Read only what the branch gained since your last review. Commits are matched by what they change, so a rebase does not make them new.")
        }
    }

    private func commitRow(_ at: Int) -> some View {
        let commit = review.info.commits[at]
        let inside = ends?.contains(at) == true
        let state: RangeRow.State = commit.merge && !inside
            ? .dimmed
            : !inside ? .plain : ends?.count == 1 ? .selected : .inRange(
                first: at == ends?.lowerBound, last: at == ends?.upperBound
            )
        return RangeRow(
            ring: commit.merge ? nil : review.rings[safe: at] ?? .empty,
            number: at + 1,
            title: commit.subject,
            detail: commit.merge
                ? "\(commit.shortId) · a merge: nothing of its own"
                : "\(review.isNew(at) ? "New · " : "")\(commit.shortId) · \(commit.author) · \(commit.age)",
            trailing: commit.merge ? nil : commit.files == 1 ? "1 file" : "\(commit.files) files",
            state: state
        ) {
            viewModel.clickCommit(at, extending: NSEvent.modifierFlags.contains(.shift))
        }
        .help(commit.merge
            ? "A merge commit brings in other commits and changes nothing of its own: it is read with a range"
            : "\(commit.subject)\nShift-click for the commits from the one shown to this one")
    }
}

/// One row of the Range section.
struct RangeRow: View {
    enum State: Equatable {
        case plain, selected, dimmed
        /// One of several commits read together: tinted as one block.
        case inRange(first: Bool, last: Bool)
    }

    let ring: BranchRing?
    let number: Int?
    let title: String
    let detail: String
    let trailing: String?
    let state: State
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 8) {
                Group {
                    if let ring { ReviewRing(ring: ring) } else { Color.clear }
                }
                .frame(width: ReviewRing.size, height: ReviewRing.size)
                // The titles line up, with or without a number.
                Text(number.map(String.init) ?? "")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textTertiary)
                    .monospacedDigit()
                    .frame(width: 14, alignment: .trailing)
                VStack(alignment: .leading, spacing: 1) {
                    Text(title)
                        .font(.system(size: 12, weight: state == .plain || state == .dimmed ? .regular : .semibold))
                        .foregroundStyle(Theme.Surfaces.text)
                        .lineLimit(1)
                    Text(detail)
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .lineLimit(1)
                }
                Spacer(minLength: 4)
                if let trailing {
                    Text(trailing)
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .monospacedDigit()
                        .fixedSize()
                }
            }
            .padding(.horizontal, 8)
            .frame(height: RangeSection.rowHeight)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(state == .dimmed ? 0.55 : 1)
        .background(background)
        .padding(.horizontal, 4)
        .accessibilityAddTraits(state == .plain || state == .dimmed ? [] : .isSelected)
    }

    @ViewBuilder
    private var background: some View {
        switch state {
        case .plain, .dimmed:
            Color.clear
        case .selected:
            RoundedRectangle(cornerRadius: 6).fill(Theme.Interaction.selection)
        case let .inRange(first, last):
            UnevenRoundedRectangle(
                topLeadingRadius: first ? 6 : 0, bottomLeadingRadius: last ? 6 : 0,
                bottomTrailingRadius: last ? 6 : 0, topTrailingRadius: first ? 6 : 0
            )
            .fill(Theme.Interaction.selection.opacity(0.6))
        }
    }
}

/// The filter field with, beside it, the two ways to show the files: one
/// after the other, or under their folders.
struct FileFilterBar: View {
    @Bindable var viewModel: ChangesViewModel
    @FocusState private var focused: Bool

    var body: some View {
        HStack(spacing: 8) {
            HStack(spacing: 5) {
                Image(systemName: "magnifyingglass")
                    .font(.system(size: 11))
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                TextField("Filter files", text: $viewModel.filterText)
                    .textFieldStyle(.plain)
                    .font(Metrics.callout)
                    .focused($focused)
                    .onExitCommand {
                        viewModel.filterText = ""
                        focused = false
                    }
                if viewModel.isFiltering {
                    Button { viewModel.filterText = "" } label: {
                        Image(systemName: "xmark.circle.fill")
                            .foregroundStyle(Theme.Surfaces.textTertiary)
                    }
                    .buttonStyle(.plain)
                    .help("Show every file")
                    .accessibilityLabel("Clear the filter")
                } else {
                    Text(Shortcut.filterFiles.keys)
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textTertiary)
                }
            }
            .padding(.horizontal, 7)
            .frame(height: 24)
            .background(RoundedRectangle(cornerRadius: 6).fill(Theme.Surfaces.pane))
            .overlay(
                RoundedRectangle(cornerRadius: 6)
                    .stroke(focused ? Theme.Interaction.focus : Theme.Surfaces.controlBorder, lineWidth: 1)
            )
            .help(Shortcut.filterFiles.help("Show only the files whose path holds these letters"))
            ListModeIcons(mode: $viewModel.listMode)
        }
        .onChange(of: viewModel.filterFocusRequest) { focused = true }
    }
}

/// The two segments beside the filter: the flat list, the list by folder.
struct ListModeIcons: View {
    @Binding var mode: ChangesViewModel.ListMode

    var body: some View {
        HStack(spacing: 0) {
            segment(.flat, symbol: "list.bullet", name: "List", help: "Show the files one after the other")
            Rectangle().fill(Theme.Surfaces.controlBorder).frame(width: 1)
            segment(.folders, symbol: "folder", name: "Folders", help: "Show the files under their folders")
        }
        .frame(height: 24)
        .background(RoundedRectangle(cornerRadius: 6).fill(Theme.Surfaces.pane))
        .clipShape(RoundedRectangle(cornerRadius: 6))
        .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.Surfaces.controlBorder, lineWidth: 1))
        .accessibilityElement(children: .contain)
        .accessibilityLabel("Show the files")
    }

    private func segment(
        _ value: ChangesViewModel.ListMode, symbol: String, name: String, help: String
    ) -> some View {
        Button { mode = value } label: {
            Image(systemName: symbol)
                .font(.system(size: 11, weight: .medium))
                .foregroundStyle(mode == value ? Theme.Surfaces.text : Theme.Surfaces.textSecondary)
                .frame(width: 28, height: 24)
                .background(mode == value ? Theme.Interaction.selection : Color.clear)
                .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(help)
        .accessibilityLabel(name)
        .accessibilityAddTraits(mode == value ? .isSelected : [])
    }
}

/// "changed again in a1b2c3d →", at the end of the first line of a run
/// that a later commit of the branch changes again.
struct ChangedLaterButton: View {
    let run: LaterLines
    let action: () -> Void

    var body: some View {
        Button(action: action) {
            HStack(spacing: 4) {
                Text("changed again in \(run.shortId)")
                Image(systemName: "arrow.right").font(.system(size: 8, weight: .semibold))
            }
            .font(.system(size: 10, design: .monospaced))
            .foregroundStyle(Theme.Surfaces.text)
            .padding(.horizontal, 6)
            .frame(height: Metrics.rowHeight - 4)
            .background(RoundedRectangle(cornerRadius: 4).fill(Theme.Surfaces.pane))
            .overlay(RoundedRectangle(cornerRadius: 4).stroke(Theme.Surfaces.controlBorder, lineWidth: 1))
        }
        .buttonStyle(.plain)
        .padding(.trailing, 8)
        .help("A later commit of this branch changes these lines again")
        .accessibilityLabel("Changed again in commit \(run.shortId): go to it")
    }
}

/// The sheet that starts a review: the branch, the base, and what the
/// review would read.
struct ReviewStartSheet: View {
    @Bindable var viewModel: ReviewStartViewModel
    let cancel: () -> Void

    static let width: CGFloat = 520

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Review a branch")
                    .font(.title3.weight(.semibold))
                Text("In \(viewModel.repository). Nothing is pushed or posted: this only reads the repository.")
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            Grid(alignment: .leadingFirstTextBaseline, horizontalSpacing: 12, verticalSpacing: 10) {
                GridRow {
                    Text("Branch")
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .gridColumnAlignment(.trailing)
                    picker(
                        "Branch", selection: viewModel.branch,
                        note: { $0.current ? "current" : $0.remote ? "remote" : nil }
                    ) { name in Task { await viewModel.choose(branch: name) } }
                }
                GridRow {
                    Text("Against")
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                    VStack(alignment: .leading, spacing: 6) {
                        picker(
                            "Against", selection: viewModel.base,
                            note: { $0.name == viewModel.foundBase ? "found from git" : $0.remote ? "remote" : nil }
                        ) { name in Task { await viewModel.choose(base: name) } }
                        if let explanation = viewModel.explanation {
                            Text(explanation)
                                .font(Metrics.caption)
                                .foregroundStyle(Theme.Surfaces.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        } else if viewModel.base == nil, viewModel.options != nil {
                            Text("Git knows no base for this branch: choose the branch it should be compared with.")
                                .font(Metrics.caption)
                                .foregroundStyle(Theme.Surfaces.textSecondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
            }
            summary
            HStack {
                Spacer()
                Button("Cancel", action: cancel)
                    .keyboardShortcut(.cancelAction)
                Button("Review") { viewModel.confirm() }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!viewModel.canStart)
            }
        }
        .padding(20)
        .frame(width: Self.width)
        .task { await viewModel.load() }
    }

    @ViewBuilder
    private var summary: some View {
        HStack(spacing: 8) {
            if let error = viewModel.error {
                Text(error)
                    .foregroundStyle(Theme.Severity.error)
                    .fixedSize(horizontal: false, vertical: true)
            } else if let text = viewModel.summaryText {
                Text(text)
                Spacer(minLength: 8)
                if let summary = viewModel.summary, summary.commits > 0 {
                    ChangesCounts(added: summary.added, removed: summary.removed)
                }
            } else if viewModel.reading || viewModel.options == nil {
                ProgressView().controlSize(.small)
                Text("Reading the branch…").foregroundStyle(Theme.Surfaces.textSecondary)
            } else {
                Text("Choose a branch and what to compare it with.")
                    .foregroundStyle(Theme.Surfaces.textSecondary)
            }
        }
        .font(Metrics.callout)
        .padding(.horizontal, 12)
        .frame(minHeight: 36)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
        .overlay(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Surfaces.hairline))
    }

    private func picker(
        _ title: String, selection: String?, note: @escaping (BranchChoice) -> String?,
        choose: @escaping (String) -> Void
    ) -> some View {
        Picker(title, selection: Binding(get: { selection ?? "" }, set: { choose($0) })) {
            if selection == nil { Text("Choose…").tag("") }
            ForEach(viewModel.branches, id: \.name) { branch in
                Text(note(branch).map { "\(branch.name)  —  \($0)" } ?? branch.name).tag(branch.name)
            }
        }
        .labelsHidden()
        .frame(maxWidth: .infinity, alignment: .leading)
        .disabled(viewModel.options == nil)
        .accessibilityLabel(title)
    }
}
