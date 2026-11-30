import Foundation
import Observation

/// Settings › GitHub: how Scry reaches GitHub. The user chooses between
/// `gh`, GitHub's own command, with the account it is signed in with,
/// and a personal access token of their own, kept in the Keychain.
@MainActor
@Observable
final class GithubSettingsViewModel {
    /// The mark beside the headline.
    enum Glyph: Equatable {
        case looking, ready, warning, missing
    }

    /// A token kept for a host.
    struct Token: Equatable, Identifiable {
        let host: String
        /// Whose it is, as GitHub said when it was saved.
        let login: String?

        var id: String { host }
    }

    /// What reaches GitHub: applied as soon as chosen.
    var mode: GithubAccessMode {
        didSet {
            guard mode != oldValue else { return }
            defaults.set(mode.rawValue, forKey: GithubAccess.modeKey)
            apply()
            if mode == .token { readTokens() }
        }
    }

    /// `gh` as last read; `nil` until then.
    private(set) var connection: GithubConnection?
    private(set) var isLooking = false

    /// The tokens kept, by host.
    private(set) var tokens: [Token] = []
    /// The host of the token being added.
    var newHost = "github.com"
    var newToken = ""
    /// The token is being checked with GitHub.
    private(set) var isSaving = false
    /// Why the token was not kept, or not removed.
    private(set) var tokenError: String?

    @ObservationIgnored private let read: @Sendable () -> GithubConnection
    @ObservationIgnored private let defaults: UserDefaults
    @ObservationIgnored private let store: GithubTokenStore
    /// The login a token is of on a host, asked of GitHub.
    @ObservationIgnored private let verify: @Sendable (String, String) throws -> String
    /// Tells the core what to reach GitHub with.
    @ObservationIgnored private let use: (GithubAccessMode, [String: String]) -> Void
    /// The latest reading asked: an older answer is dropped.
    @ObservationIgnored private var request = 0

    static let install = "brew install gh"
    static let signIn = "gh auth login"

    init(
        read: @escaping @Sendable () -> GithubConnection = { githubConnection() },
        defaults: UserDefaults = .standard,
        store: GithubTokenStore = KeychainTokenStore(),
        verify: @escaping @Sendable (String, String) throws -> String = {
            try githubTokenLogin(host: $0, token: $1)
        },
        use: @escaping (GithubAccessMode, [String: String]) -> Void = { mode, tokens in
            switch mode {
            case .gh: githubUseGh()
            case .token: githubUseTokens(tokens: tokens)
            }
        }
    ) {
        self.read = read
        self.defaults = defaults
        self.store = store
        self.verify = verify
        self.use = use
        mode = GithubAccess.mode(in: defaults)
    }

    /// Reads where things stand again: `gh`, which checks each account
    /// with GitHub and can take a second, or the tokens kept.
    func refresh() async {
        if mode == .token { readTokens() }
        request += 1
        let asked = request
        isLooking = true
        let read = read
        let found = await Task.detached { read() }.value
        guard asked == request else { return }
        connection = found
        isLooking = false
    }

    private func apply() {
        use(mode, mode == .token ? store.all() : [:])
    }

    // MARK: gh

    var accounts: [GithubAccount] { connection?.accounts ?? [] }

    /// `gh` is there and at least one account is signed in.
    var isReady: Bool { accounts.contains(where: \.signedIn) }

    var glyph: Glyph {
        if mode == .token { return tokens.isEmpty ? .warning : .ready }
        guard let connection else { return .looking }
        if connection.program == nil { return .missing }
        if connection.problem != nil || accounts.contains(where: { !$0.signedIn }) { return .warning }
        return isReady ? .ready : .warning
    }

    var title: String {
        if mode == .token {
            switch tokens.count {
            case 0: return "No token yet"
            case 1: return tokens[0].login.map { "A token of \($0) for \(tokens[0].host)" } ?? "A token for \(tokens[0].host)"
            default: return "Tokens for \(tokens.count) hosts"
            }
        }
        guard let connection else { return "Looking for gh…" }
        guard connection.program != nil else { return "gh is not installed" }
        if connection.problem != nil { return "gh did not list its accounts" }
        let active = accounts.filter { $0.active && $0.signedIn }
        switch active.count {
        case 0: return accounts.isEmpty ? "gh is not signed in" : "gh must sign in again"
        case 1: return "Signed in to \(active[0].host) as \(active[0].login)"
        default: return "Signed in to \(active.count) hosts"
        }
    }

    /// What is under the headline.
    var detail: String {
        if mode == .token {
            return tokens.isEmpty
                ? "Give a personal access token below: until then Scry cannot read pull requests. The review of a local branch needs none."
                : "Scry asks GitHub’s API itself with the token of each repository’s host, and never runs gh."
        }
        guard let connection else { return "" }
        guard let program = connection.program else {
            return "Scry reads and writes pull requests through gh, GitHub’s own command. Install it, then sign in, or use a token instead. The review of a local branch needs neither."
        }
        if let problem = connection.problem { return problem }
        let version = connection.version.isEmpty ? "" : " \(connection.version)"
        if accounts.isEmpty {
            return "gh\(version) is at \(program) and is signed in to no account. Sign in from a terminal."
        }
        if accounts.contains(where: { !$0.signedIn }) {
            return "gh\(version) is at \(program). An account’s sign-in no longer works: sign in again from a terminal."
        }
        return "gh\(version) is at \(program). Scry uses the account gh uses, for the host of each repository’s remote."
    }

    /// The commands to copy, when something is to be done with `gh`.
    var commands: [String] {
        guard mode == .gh, let connection else { return [] }
        if connection.program == nil { return [Self.install, Self.signIn] }
        if connection.problem != nil { return [] }
        if accounts.isEmpty { return [Self.signIn] }
        return accounts.filter { !$0.signedIn }.map { "gh auth login --hostname \($0.host)" }
    }

    /// "Active", "Not used", "Signed out": where one account stands.
    static func state(of account: GithubAccount) -> String {
        if !account.signedIn { return "Signed out" }
        return account.active ? "Active" : "Not used"
    }

    // MARK: Tokens

    private func readTokens() {
        let logins = defaults.dictionary(forKey: GithubAccess.loginsKey) as? [String: String] ?? [:]
        tokens = store.hosts().map { Token(host: $0, login: logins[$0]) }
    }

    /// The host as GitHub names it: no scheme, no path, lower case.
    static func host(from typed: String) -> String {
        var host = typed.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        for scheme in ["https://", "http://"] where host.hasPrefix(scheme) {
            host.removeFirst(scheme.count)
        }
        return host.split(separator: "/").first.map(String.init) ?? ""
    }

    /// "Fine-grained token", "Classic token": told by how it starts.
    static func kind(of token: String) -> String? {
        let token = token.trimmingCharacters(in: .whitespacesAndNewlines)
        if token.hasPrefix("github_pat_") { return "Fine-grained token" }
        if token.hasPrefix("ghp_") { return "Classic token" }
        return nil
    }

    var canSaveToken: Bool {
        !isSaving && !Self.host(from: newHost).isEmpty
            && !newToken.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    /// Check and Save: GitHub is asked whose token it is; one that works
    /// is kept in the Keychain, in place of the host's earlier one.
    func saveToken() async {
        guard canSaveToken else { return }
        let host = Self.host(from: newHost)
        let token = newToken.trimmingCharacters(in: .whitespacesAndNewlines)
        isSaving = true
        tokenError = nil
        let verify = verify
        let checked = await Task.detached { Result { try verify(host, token) } }.value
        isSaving = false
        do {
            let login = try checked.get()
            try store.save(token, for: host)
            var logins = defaults.dictionary(forKey: GithubAccess.loginsKey) as? [String: String] ?? [:]
            logins[host] = login
            defaults.set(logins, forKey: GithubAccess.loginsKey)
            newToken = ""
            readTokens()
            apply()
        } catch {
            tokenError = error.message
        }
    }

    /// Remove: the token leaves the Keychain; it is not revoked on
    /// GitHub.
    func removeToken(host: String) {
        do {
            try store.remove(host: host)
            var logins = defaults.dictionary(forKey: GithubAccess.loginsKey) as? [String: String] ?? [:]
            logins[host] = nil
            defaults.set(logins, forKey: GithubAccess.loginsKey)
            tokenError = nil
        } catch {
            tokenError = error.message
        }
        readTokens()
        apply()
    }
}
