import Foundation
import Security

/// How Scry reaches GitHub: the user chooses in Settings › GitHub.
enum GithubAccessMode: String, Sendable {
    /// Through `gh`, GitHub's own command, as the account it is signed
    /// in with.
    case gh
    /// With a personal access token per host, kept in the Keychain.
    case token
}

/// Where the tokens are kept: the Keychain in the app, a test's own
/// otherwise, which must never read the user's.
protocol GithubTokenStore: Sendable {
    /// The hosts a token is kept for, by name.
    func hosts() -> [String]
    func token(for host: String) -> String?
    func save(_ token: String, for host: String) throws
    func remove(host: String) throws
}

extension GithubTokenStore {
    /// Every token kept, by host.
    func all() -> [String: String] {
        // The Keychain may keep a host twice: the first token counts.
        Dictionary(hosts().compactMap { host in token(for: host).map { (host, $0) } }, uniquingKeysWith: { first, _ in first })
    }
}

/// The user's login Keychain: one generic password per host.
struct KeychainTokenStore: GithubTokenStore {
    static let service = "io.github.hnic0las.scry.github-token"

    struct Failure: LocalizedError {
        let status: OSStatus

        var errorDescription: String? {
            let said = SecCopyErrorMessageString(status, nil) as String? ?? "error \(status)"
            return "The Keychain did not take it: \(said)"
        }
    }

    private func query(_ host: String? = nil) -> [String: Any] {
        var query: [String: Any] = [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: Self.service]
        if let host { query[kSecAttrAccount as String] = host }
        return query
    }

    func hosts() -> [String] {
        var query = query()
        query[kSecMatchLimit as String] = kSecMatchLimitAll
        query[kSecReturnAttributes as String] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess,
              let items = found as? [[String: Any]]
        else { return [] }
        return items.compactMap { $0[kSecAttrAccount as String] as? String }.sorted()
    }

    func token(for host: String) -> String? {
        var query = query(host)
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        query[kSecReturnData as String] = true
        var found: CFTypeRef?
        guard SecItemCopyMatching(query as CFDictionary, &found) == errSecSuccess, let data = found as? Data
        else { return nil }
        return String(data: data, encoding: .utf8)
    }

    func save(_ token: String, for host: String) throws {
        let data = Data(token.utf8)
        var status = SecItemUpdate(query(host) as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if status == errSecItemNotFound {
            var item = query(host)
            item[kSecValueData as String] = data
            item[kSecAttrLabel as String] = "Scry: GitHub token for \(host)"
            status = SecItemAdd(item as CFDictionary, nil)
        }
        guard status == errSecSuccess else { throw Failure(status: status) }
    }

    func remove(host: String) throws {
        let status = SecItemDelete(query(host) as CFDictionary)
        guard status == errSecSuccess || status == errSecItemNotFound else { throw Failure(status: status) }
    }
}

/// The choice between `gh` and tokens, kept in the preferences, and
/// told to the core, which reaches GitHub.
enum GithubAccess {
    static let modeKey = "githubAccess"
    /// The login each token is of, by host: shown in Settings without
    /// asking GitHub again. Not a secret.
    static let loginsKey = "githubTokenLogins"

    static func mode(in defaults: UserDefaults) -> GithubAccessMode {
        defaults.string(forKey: modeKey).flatMap(GithubAccessMode.init) ?? .gh
    }

    /// Tells the core how to reach GitHub: at launch, and when Settings
    /// change it. The Keychain is read only when tokens are chosen.
    static func apply(
        defaults: UserDefaults = .standard, store: GithubTokenStore = KeychainTokenStore()
    ) {
        switch mode(in: defaults) {
        case .gh: githubUseGh()
        case .token: githubUseTokens(tokens: store.all())
        }
    }
}
