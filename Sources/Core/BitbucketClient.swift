import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct Credential {
    /// Atlassian account email for Bitbucket Cloud; empty for Data Center tokens.
    var email: String
    var token: String
}

enum BitbucketError: Error {
    case noCredential(String), badCredential, noAccess, notFound, rateLimited(TimeInterval), offline, server(Int), badAnswer
    case mergeNeedsScope, mergeRefused(String), mergeUnclear

    var message: String {
        switch self {
        case .noCredential(let host): return "Add a token for \(host)"
        case .badCredential: return "Bitbucket rejected the token"
        case .noAccess: return "The token has no access to this pull request"
        case .notFound: return "Not found, or the token can't see it"
        case .rateLimited: return "Bitbucket's request limit was reached"
        case .offline: return "Can't reach Bitbucket"
        case .server(let code): return "Bitbucket answered with error \(code)"
        case .badAnswer: return "Bitbucket sent an unexpected answer"
        case .mergeNeedsScope: return "This token can't merge. It needs write:pullrequest:bitbucket"
        case .mergeRefused(let reason): return "Bitbucket didn't merge it: \(reason)"
        case .mergeUnclear: return "Bitbucket didn't confirm the merge. Check the pull request before trying again"
        }
    }
}

/// Bitbucket access. Everything is a read, except `merge`, which runs only after the user confirms it.
final class BitbucketClient: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let credential: (String) -> Credential?
    /// Overridden only by the tests.
    private let baseOverride: String?
    private var session: URLSession!

    init(baseOverride: String? = nil, credential: @escaping (String) -> Credential?) {
        self.credential = credential
        self.baseOverride = baseOverride
        super.init()
        let config = URLSessionConfiguration.ephemeral
        config.timeoutIntervalForRequest = 25
        config.httpCookieStorage = nil
        session = URLSession(configuration: config, delegate: self, delegateQueue: nil)
    }

    /// The token must never follow a redirect to another server.
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping (URLRequest?) -> Void) {
        let same = request.url?.host == task.originalRequest?.url?.host && request.url?.scheme == task.originalRequest?.url?.scheme
        completionHandler(same && task.originalRequest?.httpMethod == "GET" ? request : nil)
    }

    func snapshot(for link: PRLink) async throws -> Snapshot {
        link.isCloud ? try await cloud(link) : try await server(link)
    }

    private func escape(_ s: String) -> String {
        s.removingPercentEncoding.flatMap { $0.addingPercentEncoding(withAllowedCharacters: Self.pathPart) } ?? s
    }
    private static let pathPart = CharacterSet(charactersIn:
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")

    // MARK: Cloud

    private func cloud(_ link: PRLink) async throws -> Snapshot {
        let base = (baseOverride ?? "https://api.bitbucket.org")
            + "/2.0/repositories/\(escape(link.project))/\(escape(link.slug))/pullrequests/\(link.number)"
        let pr = try await get(base, host: link.host)
        guard pr["state"].exists else { throw BitbucketError.badAnswer }
        guard ["OPEN", "DRAFT", "QUEUED"].contains(pr["state"].string ?? "") else {
            return StatusMapper.cloud(pr: pr, mergeability: nil, builds: Builds())
        }
        async let checks = optional(base + "/mergeability/checks?pagelen=50", host: link.host)
        async let statuses = optional(base + "/statuses?pagelen=50", host: link.host)
        let (c, s) = try await (checks, statuses)
        var builds = Builds()
        for item in s?["values"].array ?? [] {
            switch item["state"].string ?? "" {
            case "SUCCESSFUL": builds.passed += 1
            case "FAILED": builds.failed += 1
            case "INPROGRESS": builds.running += 1
            default: break   // STOPPED
            }
        }
        return StatusMapper.cloud(pr: pr, mergeability: c?["values"].exists == true ? c : nil, builds: builds)
    }

    // MARK: Data Center

    private func server(_ link: PRLink) async throws -> Snapshot {
        let root = baseOverride ?? "https://\(link.host)\(link.contextPath)"
        let base = root + "/rest/api/1.0/projects/\(escape(link.project))/repos/\(escape(link.slug))/pull-requests/\(link.number)"
        let pr = try await get(base, host: link.host)
        guard pr["state"].exists else { throw BitbucketError.badAnswer }
        guard pr["state"].string == "OPEN" else { return StatusMapper.server(pr: pr, merge: nil, builds: Builds()) }
        async let merge = optional(base + "/merge", host: link.host)
        var stats: JSONValue?
        if let commit = pr["fromRef"]["latestCommit"].string {
            stats = try await optional(root + "/rest/build-status/1.0/commits/stats/\(escape(commit))", host: link.host)
        }
        let builds = Builds(passed: stats?["successful"].int ?? 0, failed: stats?["failed"].int ?? 0,
                            running: stats?["inProgress"].int ?? 0)
        return StatusMapper.server(pr: pr, merge: try await merge, builds: builds)
    }

    // MARK: Merging

    enum MergeAnswer { case merged, accepted }

    /// Merges with the repository's default strategy. Sent once and never retried.
    /// `accepted` means Bitbucket took it on, in a merge queue or in the background.
    func merge(_ link: PRLink) async throws -> MergeAnswer {
        let url: String
        var body: Data?
        if link.isCloud {
            let base = (baseOverride ?? "https://api.bitbucket.org")
                + "/2.0/repositories/\(escape(link.project))/\(escape(link.slug))/pullrequests/\(link.number)"
            url = base + "/merge"
            // Without a body Bitbucket applies the repository's defaults; name the strategy when we know it.
            if let strategy = try await get(base, host: link.host)["destination"]["branch"]["default_merge_strategy"].string {
                body = try? JSONSerialization.data(withJSONObject: ["merge_strategy": strategy])
            }
        } else {
            let base = (baseOverride ?? "https://\(link.host)\(link.contextPath)")
                + "/rest/api/1.0/projects/\(escape(link.project))/repos/\(escape(link.slug))/pull-requests/\(link.number)"
            guard let version = try await get(base, host: link.host)["version"].int else { throw BitbucketError.badAnswer }
            url = base + "/merge?version=\(version)"
        }
        guard let cred = credential(link.host) else { throw BitbucketError.noCredential(link.host) }
        guard let target = URL(string: url) else { throw BitbucketError.badAnswer }
        var request = authorized(target, cred)
        request.httpMethod = "POST"
        request.timeoutInterval = 90
        request.setValue("no-check", forHTTPHeaderField: "X-Atlassian-Token")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        guard let (data, response) = try? await send(request) else { throw BitbucketError.mergeUnclear }
        let json = JSONValue(data: data)
        let reason = json["error"]["message"].string ?? json["errors"].array.first?["message"].string
        switch response.statusCode {
        case 200: return json["state"].string == "MERGED" ? .merged : .accepted
        case 201..<300: return .accepted
        case 401: throw BitbucketError.badCredential
        case 403:
            if link.isCloud, reason?.lowercased().contains("scope") == true { throw BitbucketError.mergeNeedsScope }
            throw BitbucketError.mergeRefused(reason ?? "you may not have merge access")
        case 429: throw BitbucketError.mergeRefused("too many requests, try again later")
        case 400..<500: throw BitbucketError.mergeRefused(reason ?? "error \(response.statusCode)")
        default: throw BitbucketError.mergeUnclear   // it may still have gone through
        }
    }

    // MARK: Requests

    /// Tries a token. A 403 still means the token itself is valid, just narrowly scoped.
    func verify(host: String, contextPath: String, credential: Credential) async -> BitbucketError? {
        let url: String
        if host == "bitbucket.org" { url = (baseOverride ?? "https://api.bitbucket.org") + "/2.0/user" }
        else { url = (baseOverride ?? "https://\(host)\(contextPath)") + "/rest/api/1.0/profile/recent/repos?limit=1" }
        do { _ = try await get(url, host: host, using: credential); return nil }
        catch BitbucketError.noAccess { return nil }
        catch let e as BitbucketError { return e }
        catch { return .offline }
    }

    /// For extra details: a refusal gives nil, but a bad token, rate limit or lost network still counts as a failure.
    private func optional(_ url: String, host: String) async throws -> JSONValue? {
        do { return try await get(url, host: host) }
        catch BitbucketError.noAccess { return nil }
        catch BitbucketError.notFound { return nil }
        catch BitbucketError.server { return nil }
        catch BitbucketError.badAnswer { return nil }
    }

    private func authorized(_ url: URL, _ cred: Credential) -> URLRequest {
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let auth = cred.email.isEmpty ? "Bearer \(cred.token)"
            : "Basic " + Data("\(cred.email):\(cred.token)".utf8).base64EncodedString()
        request.setValue(auth, forHTTPHeaderField: "Authorization")
        return request
    }

    private func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        try await withCheckedThrowingContinuation { done in
            session.dataTask(with: request) { data, response, _ in
                if let data, let http = response as? HTTPURLResponse { done.resume(returning: (data, http)) }
                else { done.resume(throwing: BitbucketError.offline) }
            }.resume()
        }
    }

    private func get(_ string: String, host: String, using given: Credential? = nil) async throws -> JSONValue {
        guard let cred = given ?? credential(host) else { throw BitbucketError.noCredential(host) }
        guard let url = URL(string: string) else { throw BitbucketError.badAnswer }
        let (data, response) = try await send(authorized(url, cred))
        switch response.statusCode {
        case 200..<300:
            let json = JSONValue(data: data)
            guard json.exists else { throw BitbucketError.badAnswer }
            return json
        case 401: throw BitbucketError.badCredential
        case 403: throw BitbucketError.noAccess
        case 404, 410: throw BitbucketError.notFound
        case 429:
            let wait = response.value(forHTTPHeaderField: "Retry-After").flatMap { TimeInterval($0) }
            throw BitbucketError.rateLimited(max(60, wait ?? 600))
        default: throw BitbucketError.server(response.statusCode)
        }
    }
}
