import AppKit
import SwiftUI

/// Settings › GitHub: where `gh` is and which accounts it is signed in
/// with. Read only: signing in and out is done with `gh`.
struct GithubSettingsView: View {
    @Bindable var viewModel: GithubSettingsViewModel

    var body: some View {
        Form {
            Section {
                Picker("Reach GitHub with", selection: $viewModel.mode) {
                    Text("gh, GitHub’s command").tag(GithubAccessMode.gh)
                    Text("A personal access token").tag(GithubAccessMode.token)
                }
                .pickerStyle(.radioGroup)
            }
            Section(viewModel.mode == .gh ? "Connection" : "Token") {
                VStack(alignment: .leading, spacing: 6) {
                    Label {
                        Text(viewModel.title).font(Metrics.headline)
                    } icon: {
                        glyph
                    }
                    if !viewModel.detail.isEmpty {
                        note(viewModel.detail)
                    }
                }
                ForEach(viewModel.commands, id: \.self) { command in
                    HStack {
                        CodeLine(text: command)
                        Button("Copy") { copy(command) }
                            .controlSize(.small)
                    }
                }
                if viewModel.mode == .gh {
                    HStack {
                        Button("Check Again") { Task { await viewModel.refresh() } }
                            .disabled(viewModel.isLooking)
                        if viewModel.isLooking, viewModel.connection != nil {
                            ProgressView().controlSize(.small)
                        }
                    }
                }
            }
            if viewModel.mode == .gh {
                if !viewModel.accounts.isEmpty {
                    Section("Accounts") {
                        ForEach(viewModel.accounts, id: \.self) { account in
                            LabeledContent {
                                Text(GithubSettingsViewModel.state(of: account))
                                    .foregroundStyle(account.signedIn && account.active
                                        ? Theme.Surfaces.text : Theme.Surfaces.textSecondary)
                            } label: {
                                Text("\(account.login) · \(account.host)")
                                if !account.scopes.isEmpty {
                                    Text(account.scopes)
                                        .font(Metrics.caption)
                                        .foregroundStyle(Theme.Surfaces.textSecondary)
                                        .help("What this sign-in may do on GitHub, as gh says it")
                                }
                            }
                        }
                    }
                }
            } else {
                tokens
            }
            Section {
                Label {
                    Text(viewModel.mode == .gh
                        ? "Scry keeps no token and has no account of its own: what it reads and posts on GitHub goes through gh, as you. Nothing is posted without a button that says so. To change account, use gh auth switch or gh auth login in a terminal."
                        : "The token is kept in your Keychain and sent to its host only. Scry acts as the token’s owner, within what the token allows. Nothing is posted without a button that says so. Fetching a pull request’s commits still uses git and its own credentials.")
                        .font(Metrics.caption)
                        .foregroundStyle(Theme.Surfaces.textSecondary)
                } icon: {
                    Image(systemName: "info.circle").foregroundStyle(Theme.Surfaces.textSecondary)
                }
            }
        }
        .formStyle(.grouped)
        .fixedSize(horizontal: false, vertical: true)
        .task { await viewModel.refresh() }
        // Signed in from a terminal meanwhile.
        .onReceive(NotificationCenter.default.publisher(for: NSApplication.didBecomeActiveNotification)) { _ in
            Task { await viewModel.refresh() }
        }
    }

    /// The tokens kept, and the fields to give one.
    @ViewBuilder
    private var tokens: some View {
        if !viewModel.tokens.isEmpty {
            Section("Tokens kept") {
                ForEach(viewModel.tokens) { token in
                    LabeledContent {
                        Button("Remove") { viewModel.removeToken(host: token.host) }
                            .controlSize(.small)
                            .help("Take this token out of the Keychain. It is not revoked on GitHub.")
                    } label: {
                        Text(token.login.map { "\($0) · \(token.host)" } ?? token.host)
                    }
                }
            }
        }
        Section {
            TextField("Host", text: $viewModel.newHost, prompt: Text("github.com"))
                .autocorrectionDisabled()
            SecureField("Token", text: $viewModel.newToken, prompt: Text("github_pat_… or ghp_…"))
                .onSubmit { Task { await viewModel.saveToken() } }
            if let error = viewModel.tokenError {
                Text(error)
                    .font(Metrics.caption)
                    .foregroundStyle(Theme.Severity.error)
                    .textSelection(.enabled)
                    .fixedSize(horizontal: false, vertical: true)
            }
            HStack {
                Button("Check and Save") { Task { await viewModel.saveToken() } }
                    .disabled(!viewModel.canSaveToken)
                    .help("Ask GitHub whose token this is, then keep it in the Keychain")
                if viewModel.isSaving {
                    ProgressView().controlSize(.small)
                }
                if let kind = GithubSettingsViewModel.kind(of: viewModel.newToken) {
                    note(kind)
                }
            }
        } header: {
            Text(viewModel.tokens.isEmpty ? "Add a token" : "Add or replace a token")
        } footer: {
            note("Classic token: the repo scope, and read:org to see the teams asked for a review. Fine-grained token: Pull requests read and write, Contents read, for one owner; a host keeps one token, so repositories of another owner on the same host need a classic one. Read-only permissions are enough to read: posting a review then fails with GitHub’s message.")
        }
    }

    @ViewBuilder
    private var glyph: some View {
        switch viewModel.glyph {
        case .looking:
            ProgressView().controlSize(.small)
        case .ready:
            Image(systemName: "checkmark.circle").foregroundStyle(Theme.States.resolved)
        case .warning:
            Image(systemName: "exclamationmark.triangle").foregroundStyle(Theme.Severity.warning)
        case .missing:
            Image(systemName: "xmark.circle").foregroundStyle(Theme.Surfaces.textSecondary)
        }
    }

    private func note(_ text: String) -> some View {
        Text(text)
            .font(Metrics.caption)
            .foregroundStyle(Theme.Surfaces.textSecondary)
            .textSelection(.enabled)
            .fixedSize(horizontal: false, vertical: true)
    }

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }
}
