import SwiftUI

/// The sheet that posts a review: what it says of the pull request, its
/// text, and the private comments that go with it, each with where it
/// lands. Nothing is sent before Post to GitHub.
struct ReviewSubmitSheet: View {
    @Bindable var viewModel: ReviewSubmitViewModel
    let cancel: () -> Void

    static let width: CGFloat = 560

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            VStack(alignment: .leading, spacing: 4) {
                Text("Submit review")
                    .font(.title3.weight(.semibold))
                Text(verbatim: subtitle)
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            VStack(alignment: .leading, spacing: 6) {
                Picker("Verdict", selection: $viewModel.verdict) {
                    ForEach(viewModel.verdicts, id: \.self) { verdict in
                        Text(ReviewSubmitViewModel.title(verdict)).tag(verdict)
                    }
                }
                .pickerStyle(.segmented)
                .labelsHidden()
                .fixedSize()
                .disabled(viewModel.verdicts.count == 1)
                if viewModel.pull.mine {
                    Text("It is your own pull request: you comment on it, and neither approve it nor request changes.")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
            VStack(alignment: .leading, spacing: 4) {
                Text("Text · Markdown")
                    .font(Metrics.captionBold)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                TextEditor(text: $viewModel.body)
                    .font(.system(size: 13))
                    .scrollContentBackground(.hidden)
                    .padding(6)
                    .frame(height: 96)
                    .background(RoundedRectangle(cornerRadius: 6).fill(Theme.Surfaces.pane))
                    .overlay(RoundedRectangle(cornerRadius: 6).stroke(Theme.Surfaces.controlBorder))
                    .accessibilityLabel("Review text")
            }
            comments
            if let error = viewModel.error {
                Text(error)
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.Severity.error)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if let after = viewModel.afterPosting {
                Text(verbatim: after)
                    .font(Metrics.callout)
                    .foregroundStyle(Theme.States.needsReview)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            if viewModel.offersInText, !viewModel.taken {
                Toggle("Put every comment in the review’s text, none on lines", isOn: $viewModel.allInText)
                    .toggleStyle(.checkbox)
                    .font(Metrics.callout)
                    .help("GitHub refuses a whole review when it does not find the lines of one comment; in the text, each comment goes under its file’s name and line")
            }
            HStack(spacing: 10) {
                if viewModel.sending {
                    ProgressView().controlSize(.small)
                    Text("Posting…")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                } else {
                    Text(viewModel.summary)
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                        .lineLimit(2)
                }
                Spacer(minLength: 8)
                // A review being posted cannot be taken back.
                Button(viewModel.taken ? "Close" : "Cancel", action: cancel)
                    .keyboardShortcut(.cancelAction)
                    .disabled(viewModel.sending)
                // Not the default button: posting is never one Return away.
                Button("Post to GitHub") { Task { await viewModel.post() } }
                    .keyboardShortcut(.return, modifiers: .command)
                    .buttonStyle(.borderedProminent)
                    .disabled(!viewModel.canPost)
                    .help("Post this review on GitHub (⌘↩)")
            }
        }
        .padding(20)
        .frame(width: Self.width)
        .interactiveDismissDisabled(viewModel.sending)
        .task { await viewModel.load() }
    }

    /// "On #7 · Greet by name, as me. Everyone who can read the pull
    /// request will see it."
    private var subtitle: String {
        let who = viewModel.pull.viewer.isEmpty ? "" : ", as \(viewModel.pull.viewer)"
        return "On #\(viewModel.pull.number) · \(viewModel.pull.title)\(who). Everyone who can read the pull request will see it."
    }

    @ViewBuilder
    private var comments: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(verbatim: "Your comments · \(viewModel.included.count) of \(viewModel.drafts.count)")
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .monospacedDigit()
            if viewModel.loading {
                ProgressView().controlSize(.small)
            } else if viewModel.drafts.isEmpty {
                Text("No private comment waits. Comments marked done are not posted.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
            } else {
                ScrollView(.vertical) {
                    VStack(spacing: 0) {
                        ForEach(viewModel.drafts, id: \.comment.id) { draft in
                            row(draft)
                        }
                    }
                }
                .frame(maxHeight: 190)
                .background(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).fill(Theme.Surfaces.pane))
                .overlay(RoundedRectangle(cornerRadius: Metrics.cardCornerRadius).stroke(Theme.Surfaces.hairline))
                Text("A comment posted leaves your drafts; one left out stays private.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
            }
        }
    }

    private func row(_ draft: DraftLanding) -> some View {
        Toggle(isOn: Binding(get: { viewModel.isIncluded(draft) }, set: { _ in viewModel.toggle(draft) })) {
            VStack(alignment: .leading, spacing: 2) {
                HStack(spacing: 6) {
                    Text(verbatim: ReviewSubmitViewModel.label(draft))
                        .font(.system(size: 11, design: .monospaced))
                    Text(verbatim: ReviewSubmitViewModel.landing(draft))
                        .font(Metrics.caption)
                        .foregroundStyle(draft.onLines ? Theme.Surfaces.textSecondary : Theme.States.needsReview)
                }
                .lineLimit(1)
                Text(CommentCard.rendered(draft.comment.text))
                    .font(Metrics.callout)
                    .lineLimit(2)
                    .multilineTextAlignment(.leading)
            }
            .frame(maxWidth: .infinity, alignment: .leading)
        }
        .toggleStyle(.checkbox)
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
    }
}
