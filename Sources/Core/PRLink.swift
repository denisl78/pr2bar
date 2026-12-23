import Foundation

enum Service: String {
    case bitbucket, github
    var name: String { self == .github ? "GitHub" : "Bitbucket" }
}

/// A pull request link, from Bitbucket Cloud, GitHub, or a company's own Bitbucket or GitHub server.
struct PRLink: Equatable {
    var service = Service.bitbucket
    var host: String          // "bitbucket.org", "github.com" or "git.company.com"
    var contextPath: String   // Data Center only, e.g. "/bitbucket"; usually empty
    var project: String       // workspace, project key, "~user", or GitHub owner
    var slug: String
    var number: Int

    var isCloud: Bool { host == "bitbucket.org" }
    var repo: String { "\(project)/\(slug)" }

    var url: String {
        if service == .github { return "https://\(host)/\(project)/\(slug)/pull/\(number)" }
        if isCloud { return "https://bitbucket.org/\(project)/\(slug)/pull-requests/\(number)" }
        let owner = project.hasPrefix("~") ? "users/\(project.dropFirst())" : "projects/\(project)"
        return "https://\(host)\(contextPath)/\(owner)/repos/\(slug)/pull-requests/\(number)"
    }

    var key: String { String(url.dropFirst("https://".count)).lowercased() }

    private static let cloud = try! NSRegularExpression(
        pattern: #"https?://(?:www\.)?bitbucket\.org/([^/\s<>"'|]+)/([^/\s<>"'|]+)/pull-requests/(\d+)"#,
        options: [.caseInsensitive])
    private static let server = try! NSRegularExpression(
        pattern: #"https?://([a-z0-9.\-]+(?::\d+)?)((?:/[^/\s<>"'|]+)*?)/(projects|users)/([^/\s<>"'|]+)/repos/([^/\s<>"'|]+)/pull-requests/(\d+)"#,
        options: [.caseInsensitive])
    /// github.com, and GitHub Enterprise on any other address.
    private static let github = try! NSRegularExpression(
        pattern: #"https?://(?:www\.)?([a-z0-9.\-]+(?::\d+)?)/([^/\s<>"'|]+)/([^/\s<>"'|]+)/pull/(\d+)"#,
        options: [.caseInsensitive])

    /// Finds every pull request link in any text, in order, without duplicates.
    static func find(in text: String) -> [PRLink] {
        let ns = text as NSString
        let all = NSRange(location: 0, length: ns.length)
        var hits: [(Int, PRLink)] = []

        for m in cloud.matches(in: text, options: [], range: all) {
            guard let n = Int(ns.substring(with: m.range(at: 3))) else { continue }
            hits.append((m.range.location, PRLink(host: "bitbucket.org", contextPath: "",
                                                  project: ns.substring(with: m.range(at: 1)),
                                                  slug: ns.substring(with: m.range(at: 2)), number: n)))
        }
        for m in server.matches(in: text, options: [], range: all) {
            guard let n = Int(ns.substring(with: m.range(at: 6))) else { continue }
            let host = ns.substring(with: m.range(at: 1)).lowercased()
            let isUser = ns.substring(with: m.range(at: 3)).lowercased() == "users"
            let owner = ns.substring(with: m.range(at: 4))
            let project = isUser && !owner.hasPrefix("~") ? "~" + owner : owner
            hits.append((m.range.location, PRLink(host: host, contextPath: ns.substring(with: m.range(at: 2)),
                                                  project: project,
                                                  slug: ns.substring(with: m.range(at: 5)), number: n)))
        }
        for m in github.matches(in: text, options: [], range: all) {
            guard let n = Int(ns.substring(with: m.range(at: 4))) else { continue }
            hits.append((m.range.location, PRLink(service: .github, host: ns.substring(with: m.range(at: 1)).lowercased(), contextPath: "",
                                                  project: ns.substring(with: m.range(at: 2)),
                                                  slug: ns.substring(with: m.range(at: 3)), number: n)))
        }
        var seen = Set<String>()
        return hits.sorted { $0.0 < $1.0 }.map(\.1).filter { seen.insert($0.key).inserted }
    }
}
