import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// github.com, GitHub Enterprise Cloud on ghe.com, and GitHub Enterprise Server.
extension PRClient {
    private func githubRoot(_ host: String, graphQL: Bool) -> String {
        if let baseOverride { return baseOverride + (graphQL ? "/graphql" : "") }
        if host == "github.com" || host.hasSuffix(".ghe.com") { return "https://api.\(host)" + (graphQL ? "/graphql" : "") }
        return "https://\(host)/api/" + (graphQL ? "graphql" : "v3")
    }

    // MARK: Status

    /// One request has everything: GitHub's own verdict (`mergeStateStatus`) and what explains it.
    static let githubQuery = """
    query($owner: String!, $name: String!, $number: Int!) {
      repository(owner: $owner, name: $name) {
        nameWithOwner viewerPermission viewerDefaultMergeMethod mergeCommitAllowed squashMergeAllowed rebaseMergeAllowed
        pullRequest(number: $number) {
          id title state isDraft mergeable mergeStateStatus reviewDecision
          isInMergeQueue isMergeQueueEnabled headRefName baseRefName headRefOid
          author { login ... on User { name } }
          latestOpinionatedReviews(first: 50) { nodes { state author { login ... on User { name } } } }
          reviewThreads(first: 100) { nodes { isResolved } }
          baseRef { refUpdateRule { requiredApprovingReviewCount requiredStatusCheckContexts requiresCodeOwnerReviews requiresConversationResolution requiresLinearHistory } }
          statusCheckRollup { \(githubContexts) }
        }
      }
    }
    """
    /// For pull requests with more than 100 checks.
    static let githubMoreChecksQuery = """
    query($owner: String!, $name: String!, $number: Int!, $after: String) {
      repository(owner: $owner, name: $name) { pullRequest(number: $number) { statusCheckRollup { \(githubContexts.replacingOccurrences(of: "first: 100", with: "first: 100, after: $after")) } } }
    }
    """
    private static let githubContexts = """
    contexts(first: 100) { pageInfo { hasNextPage endCursor } nodes { __typename
      ... on CheckRun { name status conclusion startedAt isRequired(pullRequestNumber: $number) checkSuite { workflowRun { event workflow { name } } } }
      ... on StatusContext { context contextState: state createdAt isRequired(pullRequestNumber: $number) } } }
    """
    static let githubEnqueue = """
    mutation($id: ID!, $head: GitObjectID) { enqueuePullRequest(input: { pullRequestId: $id, expectedHeadOid: $head }) { mergeQueueEntry { position } } }
    """

    func githubSnapshot(_ link: PRLink) async throws -> Snapshot {
        var answer = try await githubPR(link)
        // GitHub works out conflicts only when somebody asks, so the first answer is often "unknown".
        let pr = answer.repo["pullRequest"]
        if pr["state"].string == "OPEN", pr["mergeable"].string == "UNKNOWN" || pr["mergeStateStatus"].string == "UNKNOWN" {
            try? await Task.sleep(nanoseconds: UInt64(retryDelay * 1_000_000_000))
            if let second = try? await githubPR(link) { answer = second }
        }
        var contexts = answer.repo["pullRequest"]["statusCheckRollup"]["contexts"]
        var checks = contexts["nodes"].array
        var pages = 1
        while contexts["pageInfo"]["hasNextPage"].bool == true, let cursor = contexts["pageInfo"]["endCursor"].string, pages < 10 {
            let more = try await graphQL(Self.githubMoreChecksQuery, githubVariables(link).merging(["after": cursor]) { $1 }, host: link.host)
            contexts = more.data["repository"]["pullRequest"]["statusCheckRollup"]["contexts"]
            checks += contexts["nodes"].array
            pages += 1
        }
        return StatusMapper.github(repo: answer.repo, checks: checks, checksHidden: answer.checksHidden)
    }

    private func githubVariables(_ link: PRLink) -> [String: Any] {
        ["owner": link.project.removingPercentEncoding ?? link.project, "name": link.slug.removingPercentEncoding ?? link.slug, "number": link.number]
    }

    private func githubPR(_ link: PRLink) async throws -> (repo: JSONValue, checksHidden: Bool) {
        let (data, errors) = try await graphQL(Self.githubQuery, githubVariables(link), host: link.host)
        let repo = data["repository"]
        guard repo["pullRequest"]["state"].exists else { throw Self.githubProblem(errors) }
        // GitHub still answers when a token can't read some part, and lists what it left out.
        let hidden = errors.contains { $0["path"].array.contains { $0.string == "statusCheckRollup" } }
        return (repo, hidden)
    }

    private static func githubProblem(_ errors: [JSONValue]) -> ServiceError {
        for e in errors {
            if e["extensions"]["saml_failure"].bool == true || e["message"].string?.contains("SAML") == true { return .needsSSO }
            switch e["type"].string {
            case "NOT_FOUND": return .notFound
            case "FORBIDDEN": return .noAccess
            case "INSUFFICIENT_SCOPES": return .missingScope
            default: break
            }
        }
        return .badAnswer
    }

    // MARK: Finding pull requests

    static let githubSearch = """
    query($mine: String!, $asked: String!, $reviewed: String!) {
      mine: search(type: ISSUE, first: 50, query: $mine) { nodes { \(githubFound) } }
      asked: search(type: ISSUE, first: 50, query: $asked) { nodes { \(githubFound) } }
      reviewed: search(type: ISSUE, first: 50, query: $reviewed) { nodes { \(githubFound) } }
    }
    """
    private static let githubFound = """
    ... on PullRequest { url title isDraft createdAt author { login ... on User { name } } viewerLatestReview { state }
      timelineItems(itemTypes: [REVIEW_REQUESTED_EVENT], last: 1) { nodes { ... on ReviewRequestedEvent { createdAt } } } }
    """

    func githubDiscover(host: String, search: Search) async throws -> Findings {
        let open = "is:pr is:open archived:false "
        let (data, errors) = try await graphQL(Self.githubSearch, ["mine": open + "author:@me", "asked": open + "draft:false review-requested:@me",
                                                                    "reviewed": open + "reviewed-by:@me review:changes_requested"], host: host)
        guard data["mine"].exists else { throw Self.githubProblem(errors) }
        func found(_ list: String, changesAsked: Bool = false) -> [FoundPR] {
            data[list]["nodes"].array.compactMap { pr in
                if changesAsked, pr["viewerLatestReview"]["state"].string != "CHANGES_REQUESTED" { return nil }   // somebody else did
                let asked = list == "asked" ? pr["timelineItems"]["nodes"].array.first?["createdAt"].string : nil
                return FoundPR(link: pr["url"].string, host: host, title: pr["title"].string,
                               author: pr["author"]["name"].string.flatMap { $0.isEmpty ? nil : $0 } ?? pr["author"]["login"].string,
                               since: serviceDate(asked ?? pr["createdAt"].string), draft: pr["isDraft"].bool ?? false, changesAsked: changesAsked)
            }
        }
        var out = Findings()
        if search.mine { out.mine = found("mine") }
        if search.reviews {
            let asked = found("asked"), keys = Set(asked.map(\.key))   // asked again after changes: it's the user's turn
            out.reviews = asked + found("reviewed", changesAsked: true).filter { !keys.contains($0.key) }
        }
        return out
    }

    // MARK: Merging

    /// Merges the way GitHub's own button would for this person, or joins the branch's merge queue.
    func githubMerge(_ link: PRLink, head: String?) async throws -> MergeAnswer {
        let repo = try await githubPR(link).repo
        guard let head, let id = repo["pullRequest"]["id"].string, let method = StatusMapper.githubMergeMethod(repo) else { throw ServiceError.badAnswer }
        if method == "queue" {
            let answer: (data: JSONValue, errors: [JSONValue])
            do { answer = try await graphQL(Self.githubEnqueue, ["id": id, "head": head], host: link.host) }
            catch ServiceError.offline { throw ServiceError.mergeUnclear }
            catch ServiceError.server { throw ServiceError.mergeUnclear }
            guard let error = answer.errors.first else { return .accepted }
            if ["FORBIDDEN", "INSUFFICIENT_SCOPES"].contains(error["type"].string ?? "") { throw ServiceError.mergeNeedsScope }
            throw ServiceError.mergeRefused(error["message"].string ?? "no reason given")
        }
        // The repository may have been renamed since the link was made, and a merge never follows a redirect.
        let name = (repo["nameWithOwner"].string ?? link.repo).split(separator: "/").map { escape(String($0)) }.joined(separator: "/")
        guard let url = URL(string: githubRoot(link.host, graphQL: false) + "/repos/\(name)/pulls/\(link.number)/merge") else { throw ServiceError.badAnswer }
        var request = githubRequest(url, try credentials(for: link.host))
        request.httpMethod = "PUT"
        request.timeoutInterval = 90
        request.httpBody = try? JSONSerialization.data(withJSONObject: ["sha": head, "merge_method": method])
        guard let (data, response) = try? await send(request) else { throw ServiceError.mergeUnclear }
        let json = JSONValue(data: data)
        let reason = json["message"].string
        switch response.statusCode {
        case 200: return json["merged"].bool == true ? .merged : .accepted
        case 201..<300: return .accepted
        case 401: throw ServiceError.badCredential
        case 403 where reason?.contains("not accessible") != true: throw ServiceError.mergeRefused(reason ?? "you may not have write access")
        case 403, 404: throw ServiceError.mergeNeedsScope   // it could be read a moment ago
        case 429: throw ServiceError.mergeRefused("too many requests, try again later")
        case 400..<500: throw ServiceError.mergeRefused(reason ?? "error \(response.statusCode)")
        default: throw ServiceError.mergeUnclear
        }
    }

    // MARK: Requests

    func githubVerify(host: String, credential: Credential) async throws {
        var scopes: String?
        let (data, _) = try await graphQL("query { viewer { login } }", [:], host: host, using: credential) {
            scopes = $0.value(forHTTPHeaderField: "X-OAuth-Scopes")
        }
        guard data["viewer"]["login"].exists else { throw ServiceError.badAnswer }
        // Only classic tokens list their scopes. Without this one, private repositories look like they don't exist.
        if let scopes, !scopes.split(separator: ",").contains(where: { ["repo", "public_repo"].contains($0.trimmingCharacters(in: .whitespaces)) }) {
            throw ServiceError.missingScope
        }
    }

    private func githubRequest(_ url: URL, _ credential: Credential) -> URLRequest {
        var request = authorized(url, Credential(email: "", token: credential.token))
        request.setValue("application/vnd.github+json", forHTTPHeaderField: "Accept")
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue("pr2bar", forHTTPHeaderField: "User-Agent")
        return request
    }

    private func graphQL(_ query: String, _ variables: [String: Any], host: String, using given: Credential? = nil,
                         response inspect: (HTTPURLResponse) -> Void = { _ in }) async throws -> (data: JSONValue, errors: [JSONValue]) {
        guard let url = URL(string: githubRoot(host, graphQL: true)) else { throw ServiceError.badAnswer }
        var request = githubRequest(url, try given ?? credentials(for: host))
        request.httpMethod = "POST"
        request.httpBody = try? JSONSerialization.data(withJSONObject: ["query": query, "variables": variables])
        let (data, response) = try await send(request)
        inspect(response)
        func header(_ name: String) -> TimeInterval? { response.value(forHTTPHeaderField: name).flatMap(TimeInterval.init) }
        /// GitHub names either a wait or the time its limit starts again.
        func limit() -> ServiceError {
            let reset = header("X-RateLimit-Remaining") == 0 ? header("X-RateLimit-Reset").map { $0 - Date().timeIntervalSince1970 } : nil
            return .rateLimited(min(3600, max(60, header("Retry-After") ?? reset ?? 600)))
        }
        switch response.statusCode {
        case 200..<300:
            let json = JSONValue(data: data)
            let errors = json["errors"].array
            if errors.contains(where: { ["RATE_LIMITED", "RATE_LIMIT"].contains($0["type"].string ?? "") }) { throw limit() }
            guard json["data"].exists || !errors.isEmpty else { throw ServiceError.badAnswer }
            return (json["data"], errors)
        case 401: throw ServiceError.badCredential
        case 403 where response.value(forHTTPHeaderField: "X-GitHub-SSO") != nil: throw ServiceError.needsSSO
        case 403 where header("Retry-After") == nil && header("X-RateLimit-Remaining") != 0
            && !String(decoding: data, as: UTF8.self).contains("rate limit"): throw ServiceError.noAccess
        case 403, 429: throw limit()
        case 404: throw ServiceError.notFound
        default: throw ServiceError.server(response.statusCode)
        }
    }
}
