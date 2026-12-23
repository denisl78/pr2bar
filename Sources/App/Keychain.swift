#if canImport(AppKit)
import Foundation
import Security

/// Bitbucket and GitHub tokens, kept in the macOS login Keychain and cached in memory while the app runs.
final class Credentials: @unchecked Sendable {
    private struct Saved: Codable { var email: String; var token: String }
    private static let service = "pr2bar"
    /// The app's name before version 1.3. A token saved then is moved over when first needed.
    private static let oldService = "PR Tracker"
    private let lock = NSLock()
    private var cache: [String: Credential?] = [:]

    /// Hosts that have a token. Only names are kept in preferences, never tokens.
    var hosts: [String] {
        get {
            if let saved = UserDefaults.standard.stringArray(forKey: "hosts") { return saved }
            let old = MenuBarApp.oldIdentifiers.compactMap { UserDefaults(suiteName: $0)?.stringArray(forKey: "hosts") }.first ?? []
            UserDefaults.standard.set(old, forKey: "hosts")
            return old
        }
        set { UserDefaults.standard.set(newValue, forKey: "hosts") }
    }

    /// Which of those hosts are GitHub servers, for when no pull request in the list tells.
    var githubHosts: Set<String> {
        get { Set(UserDefaults.standard.stringArray(forKey: "githubHosts") ?? []) }
        set { UserDefaults.standard.set(newValue.sorted(), forKey: "githubHosts") }
    }

    private func query(_ host: String, service: String = Credentials.service) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: service,
         kSecAttrAccount as String: host]
    }

    func credential(for host: String) -> Credential? {
        lock.lock()
        defer { lock.unlock() }
        if let known = cache[host] { return known }
        var found = read(host, service: Self.service)
        if found == nil, let old = read(host, service: Self.oldService) {
            found = old
            if write(old, for: host) { SecItemDelete(query(host, service: Self.oldService) as CFDictionary) }
        }
        cache.updateValue(found, forKey: host)
        return found
    }

    private func read(_ host: String, service: String) -> Credential? {
        var q = query(host, service: service)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &item) == errSecSuccess, let data = item as? Data,
              let saved = try? JSONDecoder().decode(Saved.self, from: data) else { return nil }
        return Credential(email: saved.email, token: saved.token)
    }

    private func write(_ credential: Credential, for host: String) -> Bool {
        guard let data = try? JSONEncoder().encode(Saved(email: credential.email, token: credential.token)) else { return false }
        SecItemDelete(query(host) as CFDictionary)
        var q = query(host)
        q[kSecValueData as String] = data
        q[kSecAttrLabel as String] = "pr2bar (\(host))"
        return SecItemAdd(q as CFDictionary, nil) == errSecSuccess
    }

    /// Returns false if the Keychain refused.
    func save(_ credential: Credential, for host: String) -> Bool {
        guard write(credential, for: host) else { return false }
        SecItemDelete(query(host, service: Self.oldService) as CFDictionary)
        lock.lock()
        cache.updateValue(credential, forKey: host)
        lock.unlock()
        if !hosts.contains(host) { hosts.append(host) }
        return true
    }

    func remove(_ host: String) {
        SecItemDelete(query(host) as CFDictionary)
        SecItemDelete(query(host, service: Self.oldService) as CFDictionary)
        lock.lock()
        cache.updateValue(nil, forKey: host)
        lock.unlock()
        hosts.removeAll { $0 == host }
    }
}
#endif
