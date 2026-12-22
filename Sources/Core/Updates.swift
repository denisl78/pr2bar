import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Looks for a newer version on GitHub. The request carries no information about the user.
struct Release: Equatable {
    var tag: String        // "v1.7.0"
    var version: String { String(tag.dropFirst()) }
    var page: String { "https://github.com/idanso/pr2bar/releases/tag/\(tag)" }

    /// Only tags like v1.2.3, because the tag also goes to the installer.
    init?(tag: String) {
        guard tag.range(of: #"\Av[0-9]+\.[0-9]+\.[0-9]+\z"#, options: .regularExpression) != nil else { return nil }
        self.tag = tag
    }

    private static func numbers(_ version: String) -> [Int] { version.split(separator: ".").map { Int($0) ?? 0 } }

    func isNewer(than version: String) -> Bool {
        Self.numbers(version).lexicographicallyPrecedes(Self.numbers(self.version))
    }

    static func latest(from url: String = "https://api.github.com/repos/idanso/pr2bar/releases/latest") async -> Release? {
        guard let url = URL(string: url) else { return nil }
        var request = URLRequest(url: url, cachePolicy: .reloadIgnoringLocalCacheData, timeoutInterval: 20)
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        return await withCheckedContinuation { done in
            URLSession.shared.dataTask(with: request) { data, response, _ in
                guard let data, (response as? HTTPURLResponse)?.statusCode == 200 else { return done.resume(returning: nil) }
                let json = JSONValue(data: data)
                let usable = json["draft"].bool != true && json["prerelease"].bool != true
                done.resume(returning: usable ? json["tag_name"].string.flatMap(Release.init) : nil)
            }.resume()
        }
    }
}
