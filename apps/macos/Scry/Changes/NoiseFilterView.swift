import SwiftUI

/// "Hide noise", under the filter field: off, it still says how much
/// noise there is.
struct NoiseSwitch: View {
    @Bindable var viewModel: ChangesViewModel

    var body: some View {
        HStack(spacing: 6) {
            Toggle("Hide noise", isOn: $viewModel.hidesNoise)
                .toggleStyle(.switch)
                .controlSize(.mini)
                .font(Metrics.callout)
            Spacer(minLength: 4)
            Text(viewModel.noiseSummary)
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .monospacedDigit()
                .lineLimit(1)
        }
        .help(Shortcut.hideNoise.help(
            "Leave lock files, generated and vendored code, test data, renames with no change, binaries and your own rules out of the list"
        ))
    }
}

/// "Hidden as noise · 9", at the end of the list: one line per kind,
/// which shows its files when clicked. Nothing is hidden silently.
struct NoiseSection: View {
    @Bindable var viewModel: ChangesViewModel

    var body: some View {
        let groups = viewModel.noiseGroups
        VStack(alignment: .leading, spacing: 0) {
            Rectangle().fill(Theme.Surfaces.hairline).frame(height: 1)
                .padding(.top, 8)
            Text("Hidden as noise · \(groups.reduce(0) { $0 + $1.files.count })")
                .font(Metrics.captionBold)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .monospacedDigit()
                .padding(.horizontal, 12)
                .padding(.top, 10)
                .padding(.bottom, 4)
                .accessibilityAddTraits(.isHeader)
            ForEach(groups) { group in
                NoiseCategoryRow(group: group) { viewModel.toggle(group.category) }
                if group.open {
                    if group.category == .rule {
                        ForEach(viewModel.noiseRules, id: \.pattern) { rule in
                            NoiseRuleRow(rule: rule) { Task { await viewModel.remove(rule) } }
                        }
                    }
                    ForEach(group.files, id: \.self) { file in
                        ChangesFileRow(
                            file: file, selected: file == viewModel.selected,
                            depth: 1, underFolder: false,
                            reason: file.noise?.reason,
                            select: { Task { await viewModel.select(file) } }
                        )
                        .opacity(0.72)
                    }
                    if group.category == .rule {
                        Button("Add a Rule…") { viewModel.addRule() }
                            .buttonStyle(.link)
                            .font(Metrics.caption)
                            .padding(.leading, 12 + ChangesFolderRow.indent)
                            .padding(.vertical, 5)
                            .popover(isPresented: draftShown(for: nil), arrowEdge: .trailing) {
                                NoiseRulePopover(viewModel: viewModel)
                            }
                    }
                }
            }
            if let error = viewModel.ruleError, viewModel.ruleDraft == nil {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .padding(.horizontal, 12)
                    .padding(.top, 4)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private func draftShown(for file: ChangesFile?) -> Binding<Bool> {
        viewModel.ruleDraftShown(for: file)
    }
}

extension ChangesViewModel {
    /// Whether the rule being written is the one asked on `file`; `nil`
    /// for "Add a Rule…". Set to no, the draft is dropped.
    func ruleDraftShown(for file: ChangesFile?) -> Binding<Bool> {
        Binding(
            get: { [weak self] in
                guard let draft = self?.ruleDraft else { return false }
                return draft.file?.path == file?.path && draft.file?.group == file?.group
            },
            set: { [weak self] shown in
                if !shown { self?.ruleDraft = nil }
            }
        )
    }
}

/// A kind of hidden files and how many: a click shows them, alone.
struct NoiseCategoryRow: View {
    let group: ChangesViewModel.NoiseGroup
    let toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 4) {
                Image(systemName: "chevron.right")
                    .font(.system(size: 9, weight: .semibold))
                    .rotationEffect(.degrees(group.open ? 90 : 0))
                    .frame(width: 10)
                Text(group.title)
                Spacer()
                Text("\(group.files.count)").monospacedDigit()
            }
            .font(Metrics.callout)
            .foregroundStyle(Theme.Surfaces.textSecondary)
            .padding(.horizontal, 12)
            .frame(height: 24)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .help(group.open ? "Hide these files again" : "Show these files; they stay out of the list")
        .accessibilityLabel("\(group.title), \(group.files.count == 1 ? "1 file" : "\(group.files.count) files")")
        .accessibilityValue(group.open ? "expanded" : "collapsed")
    }
}

/// One of the user's rules: its pattern, how many files it names here,
/// and a button to remove it.
struct NoiseRuleRow: View {
    let rule: NoiseRule
    let remove: () -> Void

    var body: some View {
        HStack(spacing: 6) {
            Text(rule.pattern)
                .font(.system(size: 12, design: .monospaced))
                .foregroundStyle(Theme.Surfaces.text)
                .lineLimit(1)
                .truncationMode(.middle)
            Text(rule.files == 1 ? "1 file here" : "\(rule.files) files here")
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .monospacedDigit()
                .lineLimit(1)
                .layoutPriority(1)
            Spacer(minLength: 4)
            Button(action: remove) {
                Image(systemName: "minus.circle")
                    .foregroundStyle(Theme.Surfaces.textSecondary)
            }
            .buttonStyle(.plain)
            .help("Remove this rule: its files come back to the list")
            .accessibilityLabel("Remove the rule \(rule.pattern)")
        }
        .padding(.leading, 12 + ChangesFolderRow.indent)
        .padding(.trailing, 12)
        .frame(height: 24)
    }
}

/// "Hide files like this one": a pattern Scry proposes, to change if it
/// is too wide, with what it names in this change.
struct NoiseRulePopover: View {
    @Bindable var viewModel: ChangesViewModel
    @FocusState private var focused: Bool

    static let width: CGFloat = 340

    private var pattern: Binding<String> {
        Binding(
            get: { viewModel.ruleDraft?.pattern ?? "" },
            set: { viewModel.ruleDraft?.pattern = $0 }
        )
    }

    var body: some View {
        let draft = viewModel.ruleDraft
        VStack(alignment: .leading, spacing: 10) {
            if let file = draft?.file {
                Text("From \(Text(file.name).font(.system(size: 11, design: .monospaced))). Scry proposes a pattern; change it if it is too wide.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            } else {
                Text("A pattern as in .gitignore: *.md, docs/, Tests/**/*.json.")
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Surfaces.textSecondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
            TextField("Pattern", text: pattern)
                .textFieldStyle(.roundedBorder)
                .font(.system(size: 12, design: .monospaced))
                .focused($focused)
                .onSubmit { Task { await viewModel.saveRule() } }
                .accessibilityLabel("Pattern")
            if let proposals = draft?.proposals {
                HStack(spacing: 6) {
                    chip("Only this file", proposals.file)
                    if let folder = proposals.folder { chip("This folder", folder) }
                    if let kind = proposals.kind, let end = proposals.extension {
                        chip("Every \(end) file", kind)
                    }
                }
            }
            Text("\(viewModel.ruleMatchesText) Kept for this repository, on this Mac.")
                .font(Metrics.caption)
                .foregroundStyle(Theme.Surfaces.textSecondary)
                .fixedSize(horizontal: false, vertical: true)
            if let error = viewModel.ruleError {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Spacer()
                Button("Cancel") { viewModel.ruleDraft = nil }
                    .keyboardShortcut(.cancelAction)
                Button(viewModel.ruleConfirmTitle) { Task { await viewModel.saveRule() } }
                    .keyboardShortcut(.defaultAction)
                    .disabled(!viewModel.canSaveRule)
            }
        }
        .padding(14)
        .frame(width: Self.width)
        .onAppear { focused = true }
    }

    private func chip(_ title: String, _ value: String) -> some View {
        let chosen = viewModel.ruleDraft?.pattern == value
        return Button(title) { viewModel.ruleDraft?.pattern = value }
            .buttonStyle(.plain)
            .font(Metrics.caption)
            .foregroundStyle(chosen ? Theme.Surfaces.text : Theme.Surfaces.textSecondary)
            .padding(.horizontal, 8)
            .frame(height: 20)
            .background(Capsule().fill(chosen ? Theme.Interaction.selection : Theme.Surfaces.pane))
            .overlay(Capsule().stroke(Theme.Surfaces.controlBorder, lineWidth: 1))
            .help("Use the pattern \(value)")
    }
}
