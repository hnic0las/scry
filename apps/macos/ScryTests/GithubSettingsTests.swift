import Foundation
import Testing
@testable import Scry

@MainActor
struct GithubSettingsTests {
    private func account(
        _ login: String, host: String = "github.com", active: Bool = true, signedIn: Bool = true
    ) -> GithubAccount {
        GithubAccount(host: host, login: login, active: active, signedIn: signedIn, scopes: "repo, read:org")
    }

    /// Tokens kept in memory: never the user's Keychain.
    final class Tokens: GithubTokenStore, @unchecked Sendable {
        var kept: [String: String] = [:]
        var refusal: Error?

        func hosts() -> [String] { kept.keys.sorted() }
        func token(for host: String) -> String? { kept[host] }

        func save(_ token: String, for host: String) throws {
            if let refusal { throw refusal }
            kept[host] = token
        }

        func remove(host: String) throws { kept[host] = nil }
    }

    /// What the core was told to reach GitHub with.
    final class Used {
        var calls: [(mode: GithubAccessMode, tokens: [String: String])] = []
    }

    private func model(_ connection: GithubConnection) async -> GithubSettingsViewModel {
        let viewModel = GithubSettingsViewModel(
            read: { connection }, defaults: .isolated, store: Tokens(), verify: { _, _ in "" }, use: { _, _ in }
        )
        #expect(viewModel.glyph == .looking && viewModel.title == "Looking for gh…")
        await viewModel.refresh()
        return viewModel
    }

    /// Without gh, Settings says what to install and how to sign in.
    @Test func withoutGhTheCommandsAreGiven() async {
        let viewModel = await model(GithubConnection(program: nil, version: "", accounts: [], problem: nil))
        #expect(viewModel.glyph == .missing)
        #expect(viewModel.title == "gh is not installed")
        #expect(viewModel.commands == ["brew install gh", "gh auth login"])
        #expect(!viewModel.isReady)
    }

    /// Signed in, it names the account; with two hosts it counts them,
    /// and an account not used is said so.
    @Test func theAccountSignedInIsNamed() async {
        let one = await model(GithubConnection(
            program: "/opt/homebrew/bin/gh", version: "2.103.3", accounts: [account("ann")], problem: nil
        ))
        #expect(one.glyph == .ready && one.isReady)
        #expect(one.title == "Signed in to github.com as ann")
        #expect(one.detail.hasPrefix("gh 2.103.3 is at /opt/homebrew/bin/gh."))
        #expect(one.commands.isEmpty)

        let two = await model(GithubConnection(
            program: "/opt/homebrew/bin/gh", version: "2.103.3",
            accounts: [account("ann"), account("old", active: false), account("ann", host: "ghe.acme.test")],
            problem: nil
        ))
        #expect(two.title == "Signed in to 2 hosts")
        #expect(two.accounts.map(GithubSettingsViewModel.state(of:)) == ["Active", "Not used", "Active"])
    }

    /// No account, or one whose sign-in no longer works: the command to
    /// run, for that host.
    @Test func aSignInToMakeIsSaid() async {
        let none = await model(GithubConnection(
            program: "/usr/local/bin/gh", version: "2.60.0", accounts: [], problem: nil
        ))
        #expect(none.glyph == .warning && none.title == "gh is not signed in")
        #expect(none.commands == ["gh auth login"])

        let expired = await model(GithubConnection(
            program: "/usr/local/bin/gh", version: "2.60.0",
            accounts: [account("ann"), account("ann", host: "ghe.acme.test", signedIn: false)], problem: nil
        ))
        #expect(expired.glyph == .warning && expired.isReady)
        #expect(expired.title == "Signed in to github.com as ann")
        #expect(expired.commands == ["gh auth login --hostname ghe.acme.test"])
        #expect(GithubSettingsViewModel.state(of: expired.accounts[1]) == "Signed out")

        let only = await model(GithubConnection(
            program: "/usr/local/bin/gh", version: "2.60.0",
            accounts: [account("ann", signedIn: false)], problem: nil
        ))
        #expect(only.title == "gh must sign in again" && !only.isReady)
    }

    /// What gh said when it could not list its accounts is shown as it
    /// is.
    @Test func aProblemIsShownAsGhSaidIt() async {
        let viewModel = await model(GithubConnection(
            program: "/usr/local/bin/gh", version: "2.20.0", accounts: [],
            problem: "This gh is too old to list its accounts: update it (brew upgrade gh)."
        ))
        #expect(viewModel.glyph == .warning)
        #expect(viewModel.title == "gh did not list its accounts")
        #expect(viewModel.detail == "This gh is too old to list its accounts: update it (brew upgrade gh).")
        #expect(viewModel.commands.isEmpty)
    }

    /// Choosing a token: one that GitHub knows is kept for its host and
    /// told to the core; one refused is not kept; removed, it is gone.
    /// Back to gh, no token is used.
    @Test func aTokenIsCheckedKeptAndUsed() async {
        let (store, used, defaults) = (Tokens(), Used(), UserDefaults.isolated)
        let make = {
            GithubSettingsViewModel(
                read: { GithubConnection(program: nil, version: "", accounts: [], problem: nil) },
                defaults: defaults, store: store,
                verify: { host, token in
                    guard token == "ghp_good" else {
                        throw ScryError.Failed(message: "GitHub could not be read: \(host) refused the token.")
                    }
                    return "ann"
                },
                use: { used.calls.append(($0, $1)) }
            )
        }
        let viewModel = make()
        await viewModel.refresh()
        #expect(viewModel.mode == .gh && viewModel.title == "gh is not installed")

        viewModel.mode = .token
        #expect(used.calls.last?.mode == .token && used.calls.last?.tokens.isEmpty == true)
        #expect(viewModel.glyph == .warning && viewModel.title == "No token yet")
        #expect(viewModel.commands.isEmpty && !viewModel.canSaveToken)

        // Refused by GitHub: nothing is kept.
        viewModel.newToken = "ghp_bad"
        #expect(viewModel.canSaveToken)
        await viewModel.saveToken()
        #expect(viewModel.tokenError == "GitHub could not be read: github.com refused the token.")
        #expect(store.kept.isEmpty && viewModel.newToken == "ghp_bad")

        // Taken: kept for the host as typed, cleaned.
        viewModel.newHost = " https://GitHub.com/ "
        viewModel.newToken = " ghp_good\n"
        await viewModel.saveToken()
        #expect(store.kept == ["github.com": "ghp_good"])
        #expect(viewModel.tokens == [.init(host: "github.com", login: "ann")])
        #expect(viewModel.title == "A token of ann for github.com" && viewModel.glyph == .ready)
        #expect(viewModel.newToken.isEmpty && viewModel.tokenError == nil)
        #expect(used.calls.last?.tokens == ["github.com": "ghp_good"])

        // Another window of Settings, or the next launch, finds it.
        let later = make()
        #expect(later.mode == .token)
        await later.refresh()
        #expect(later.tokens == [.init(host: "github.com", login: "ann")])

        // The Keychain refusing is said.
        store.refusal = KeychainTokenStore.Failure(status: -25308)
        viewModel.newHost = "ghe.acme.test"
        viewModel.newToken = "ghp_good"
        await viewModel.saveToken()
        #expect(viewModel.tokenError?.hasPrefix("The Keychain did not take it") == true)
        #expect(viewModel.tokens.count == 1)

        viewModel.removeToken(host: "github.com")
        #expect(store.kept.isEmpty && viewModel.tokens.isEmpty)
        #expect(used.calls.last?.tokens.isEmpty == true)

        viewModel.mode = .gh
        #expect(used.calls.last?.mode == .gh)
        #expect(GithubAccess.mode(in: defaults) == .gh)
    }

    @Test func aTokenSaysItsKindAndAHostIsCleaned() {
        #expect(GithubSettingsViewModel.kind(of: "github_pat_11AA") == "Fine-grained token")
        #expect(GithubSettingsViewModel.kind(of: " ghp_abc") == "Classic token")
        #expect(GithubSettingsViewModel.kind(of: "gho_abc") == nil)
        #expect(GithubSettingsViewModel.host(from: "https://ghe.acme.test/api/v3") == "ghe.acme.test")
        #expect(GithubSettingsViewModel.host(from: "  ") == "")
    }
}
