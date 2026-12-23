import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif

/// Bitbucket Cloud and Data Center.
extension PRClient {
    // MARK: Cloud

    func cloud(_ link: PRLink) async throws -> Snapshot {
        let base = (baseOverride ?? "https://api.bitbucket.org")
            + "/2.0/repositories/\(escape(link.project))/\(escape(link.slug))/pullrequests/\(link.number)"
        let pr = try await get(base, host: link.host)
        guard pr["state"].exists else { throw ServiceError.badAnswer }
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

    func server(_ link: PRLink) async throws -> Snapshot {
        let root = baseOverride ?? "https://\(link.host)\(link.contextPath)"
        let base = root + "/rest/api/1.0/projects/\(escape(link.project))/repos/\(escape(link.slug))/pull-requests/\(link.number)"
        let pr = try await get(base, host: link.host)
        guard pr["state"].exists else { throw ServiceError.badAnswer }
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

    /// Merges with the repository's default strategy.
    func bitbucketMerge(_ link: PRLink) async throws -> MergeAnswer {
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
            guard let version = try await get(base, host: link.host)["version"].int else { throw ServiceError.badAnswer }
            url = base + "/merge?version=\(version)"
        }
        guard let target = URL(string: url) else { throw ServiceError.badAnswer }
        var request = authorized(target, try credentials(for: link.host))
        request.httpMethod = "POST"
        request.timeoutInterval = 90
        request.setValue("no-check", forHTTPHeaderField: "X-Atlassian-Token")
        if let body {
            request.httpBody = body
            request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        }
        guard let (data, response) = try? await send(request) else { throw ServiceError.mergeUnclear }
        let json = JSONValue(data: data)
        let reason = json["error"]["message"].string ?? json["errors"].array.first?["message"].string
        switch response.statusCode {
        case 200: return json["state"].string == "MERGED" ? .merged : .accepted
        case 201..<300: return .accepted
        case 401: throw ServiceError.badCredential
        case 403:
            if link.isCloud, reason?.lowercased().contains("scope") == true { throw ServiceError.mergeNeedsScope }
            throw ServiceError.mergeRefused(reason ?? "you may not have merge access")
        case 429: throw ServiceError.mergeRefused("too many requests, try again later")
        case 400..<500: throw ServiceError.mergeRefused(reason ?? "error \(response.statusCode)")
        default: throw ServiceError.mergeUnclear   // it may still have gone through
        }
    }

    // MARK: Requests

    /// A 403 still means the token itself is valid, just narrowly scoped.
    func bitbucketVerify(host: String, contextPath: String, credential: Credential) async throws {
        let url = host == "bitbucket.org" ? (baseOverride ?? "https://api.bitbucket.org") + "/2.0/user"
            : (baseOverride ?? "https://\(host)\(contextPath)") + "/rest/api/1.0/profile/recent/repos?limit=1"
        do { _ = try await get(url, host: host, using: credential) } catch ServiceError.noAccess {}
    }

    /// For extra details: a refusal gives nil, but a bad token, rate limit or lost network still counts as a failure.
    private func optional(_ url: String, host: String) async throws -> JSONValue? {
        do { return try await get(url, host: host) }
        catch ServiceError.noAccess { return nil }
        catch ServiceError.notFound { return nil }
        catch ServiceError.server { return nil }
        catch ServiceError.badAnswer { return nil }
    }
}
