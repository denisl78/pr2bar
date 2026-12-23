import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

struct Credential {
    /// Atlassian account email for Bitbucket Cloud; empty for every other kind of token.
    var email: String
    var token: String
}

enum ServiceError: Error {
    case noCredential(String), badCredential, noAccess, notFound, rateLimited(TimeInterval), offline, server(Int), badAnswer
    case missingScope, needsSSO, needsUserScope
    case mergeNeedsScope, mergeRefused(String), mergeUnclear

    func message(_ service: Service) -> String {
        let name = service.name
        switch self {
        case .noCredential(let host): return "Add a token for \(host)"
        case .badCredential: return "\(name) rejected the token"
        case .noAccess: return "The token has no access to this pull request"
        case .notFound: return "Not found, or the token can't see it"
        case .rateLimited: return "\(name)'s request limit was reached"
        case .offline: return "Can't reach \(name)"
        case .server(let code): return "\(name) answered with error \(code)"
        case .badAnswer: return "\(name) sent an unexpected answer"
        case .missingScope: return "This token is missing the repo scope"
        case .needsUserScope: return "To find your pull requests, the token also needs read:user:bitbucket"
        case .needsSSO: return "Authorize the token for this organization in GitHub's token settings (Configure SSO)"
        case .mergeNeedsScope:
            return "This token can't merge. It needs " + (service == .github ? "the repo scope" : "write:pullrequest:bitbucket")
        case .mergeRefused(let reason): return "\(name) didn't merge it: \(reason)"
        case .mergeUnclear: return "\(name) didn't confirm the merge. Check the pull request before trying again"
        }
    }
}

/// Access to Bitbucket and GitHub. Everything is a read, except `merge`, which runs only after the user confirms it.
/// What each service needs is in BitbucketClient.swift and GitHubClient.swift.
final class PRClient: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    private let credential: (String) -> Credential?
    /// Overridden only by the tests.
    let baseOverride: String?
    let retryDelay: TimeInterval
    private var session: URLSession!

    init(baseOverride: String? = nil, retryDelay: TimeInterval = 2.5, credential: @escaping (String) -> Credential?) {
        self.credential = credential
        self.baseOverride = baseOverride
        self.retryDelay = retryDelay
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

    // MARK: What the app asks for

    enum MergeAnswer { case merged, accepted }

    func snapshot(for link: PRLink) async throws -> Snapshot {
        switch link.service {
        case .github: return try await githubSnapshot(link)
        case .bitbucket: return link.isCloud ? try await cloud(link) : try await server(link)
        }
    }

    /// Sent once and never retried. `accepted` means the service took it on, in a merge queue or in the background.
    /// `head` is the commit the user confirmed.
    func merge(_ link: PRLink, head: String?) async throws -> MergeAnswer {
        link.service == .github ? try await githubMerge(link, head: head) : try await bitbucketMerge(link)
    }

    /// The user's open pull requests, and the ones that ask for their review.
    func discover(_ service: Service, host: String, search: Search) async throws -> Findings {
        if service == .github { return try await githubDiscover(host: host, search: search) }
        return host == "bitbucket.org" ? try await cloudDiscover(search) : try await serverDiscover(host: host, search: search)
    }

    /// Tries a token. nil means it works.
    func verify(_ service: Service, host: String, contextPath: String, credential: Credential) async -> ServiceError? {
        do {
            if service == .github { try await githubVerify(host: host, credential: credential) }
            else { try await bitbucketVerify(host: host, contextPath: contextPath, credential: credential) }
            return nil
        } catch let e as ServiceError { return e }
        catch { return .offline }
    }

    // MARK: Requests

    func escape(_ s: String) -> String {
        s.removingPercentEncoding.flatMap { $0.addingPercentEncoding(withAllowedCharacters: Self.pathPart) } ?? s
    }
    private static let pathPart = CharacterSet(charactersIn:
        "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-._~")

    func credentials(for host: String) throws -> Credential {
        guard let found = credential(host) else { throw ServiceError.noCredential(host) }
        return found
    }

    func authorized(_ url: URL, _ cred: Credential) -> URLRequest {
        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        let auth = cred.email.isEmpty ? "Bearer \(cred.token)"
            : "Basic " + Data("\(cred.email):\(cred.token)".utf8).base64EncodedString()
        request.setValue(auth, forHTTPHeaderField: "Authorization")
        return request
    }

    func send(_ request: URLRequest) async throws -> (Data, HTTPURLResponse) {
        try await withCheckedThrowingContinuation { done in
            session.dataTask(with: request) { data, response, _ in
                if let data, let http = response as? HTTPURLResponse { done.resume(returning: (data, http)) }
                else { done.resume(throwing: ServiceError.offline) }
            }.resume()
        }
    }

    func get(_ string: String, host: String, using given: Credential? = nil) async throws -> JSONValue {
        let cred = try given ?? credentials(for: host)
        guard let url = URL(string: string) else { throw ServiceError.badAnswer }
        let (data, response) = try await send(authorized(url, cred))
        switch response.statusCode {
        case 200..<300:
            let json = JSONValue(data: data)
            guard json.exists else { throw ServiceError.badAnswer }
            return json
        case 401: throw ServiceError.badCredential
        case 403: throw ServiceError.noAccess
        case 404, 410: throw ServiceError.notFound
        case 429:
            let wait = response.value(forHTTPHeaderField: "Retry-After").flatMap { TimeInterval($0) }
            throw ServiceError.rateLimited(max(60, wait ?? 600))
        default: throw ServiceError.server(response.statusCode)
        }
    }
}
