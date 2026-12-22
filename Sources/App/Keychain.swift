#if canImport(AppKit)
import Foundation
import Security

/// Bitbucket tokens, kept in the macOS login Keychain and cached in memory while the app runs.
final class Credentials: @unchecked Sendable {
    private struct Saved: Codable { var email: String; var token: String }
    private static let service = "PR Tracker"
    private let lock = NSLock()
    private var cache: [String: Credential?] = [:]

    /// Hosts that have a token. Only names are kept in preferences, never tokens.
    var hosts: [String] {
        get { UserDefaults.standard.stringArray(forKey: "hosts") ?? [] }
        set { UserDefaults.standard.set(newValue, forKey: "hosts") }
    }

    private func query(_ host: String) -> [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: Self.service,
         kSecAttrAccount as String: host]
    }

    func credential(for host: String) -> Credential? {
        lock.lock()
        defer { lock.unlock() }
        if let known = cache[host] { return known }
        var q = query(host)
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        var found: Credential?
        if SecItemCopyMatching(q as CFDictionary, &item) == errSecSuccess, let data = item as? Data,
           let saved = try? JSONDecoder().decode(Saved.self, from: data) {
            found = Credential(email: saved.email, token: saved.token)
        }
        cache.updateValue(found, forKey: host)
        return found
    }

    /// Returns false if the Keychain refused.
    func save(_ credential: Credential, for host: String) -> Bool {
        guard let data = try? JSONEncoder().encode(Saved(email: credential.email, token: credential.token)) else { return false }
        SecItemDelete(query(host) as CFDictionary)
        var q = query(host)
        q[kSecValueData as String] = data
        q[kSecAttrLabel as String] = "PR Tracker (\(host))"
        guard SecItemAdd(q as CFDictionary, nil) == errSecSuccess else { return false }
        lock.lock()
        cache.updateValue(credential, forKey: host)
        lock.unlock()
        if !hosts.contains(host) { hosts.append(host) }
        return true
    }

    func remove(_ host: String) {
        SecItemDelete(query(host) as CFDictionary)
        lock.lock()
        cache.updateValue(nil, forKey: host)
        lock.unlock()
        hosts.removeAll { $0 == host }
    }
}
#endif
