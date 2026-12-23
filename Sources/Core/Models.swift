import Foundation

/// The one status shown for a pull request.
enum Status: String, Codable {
    case ready, running, blocked, conflict, draft, merged, declined, unknown

    /// Merged, declined or closed.
    var isFinal: Bool { self == .merged || self == .declined }

    /// Can it be merged right now? nil means the service could not say.
    var mergeable: Bool? {
        switch self {
        case .ready: return true
        case .unknown: return nil
        default: return false
        }
    }
}

enum CheckState: String, Codable { case pass, fail, pending, unknown, skipped }

/// One line of the merge check list.
struct Check: Codable, Equatable {
    var label: String
    var state: CheckState
    var detail: String?
    /// True when this check is what currently prevents merging.
    var blocking: Bool
}

struct Builds: Codable, Equatable {
    var passed = 0, failed = 0, running = 0
    var total: Int { passed + failed + running }
}

/// What Bitbucket or GitHub said about a pull request the last time it was checked.
struct Snapshot: Codable, Equatable {
    var title: String
    var author: String
    var sourceBranch: String
    var targetBranch: String
    var status: Status
    var summary: String
    var checks: [Check]
    var builds: Builds
    var approvedBy: [String]
    var changesRequestedBy: [String]
    var fetchedAt: Date
    /// The newest commit, so a merge never includes code the user hasn't seen the status of.
    var head: String?
    /// GitHub only: how the Merge button merges it: "merge", "squash", "rebase" or "queue".
    var mergeMethod: String?
}

struct TrackedPR: Codable {
    var key: String
    var url: String
    var repo: String
    var number: Int
    var host: String
    var groupID: String?
    var addedAt: Date
    var snapshot: Snapshot?
    /// Why the last check failed. The previous snapshot is kept.
    var error: String?
    /// The last definite status, so a brief "unknown" or "running" never causes a repeat notification.
    var baseline: Status?
    /// The coding agent session it was added from, if any.
    var session: AgentSession?
    /// The pull request that has to be merged before this one.
    var after: String?

    /// "payments-api #12"
    var label: String { "\(repo.split(separator: "/").last.map(String.init) ?? repo) #\(number)" }
    var service: Service { PRLink.find(in: url).first?.service ?? .bitbucket }
    /// Nothing more can happen to it, so it isn't checked again. A closed pull request on GitHub can be reopened.
    var isSettled: Bool {
        guard let status = snapshot?.status, status.isFinal else { return false }
        return status == .merged || service != .github
    }
}

struct Group: Codable {
    var id: String
    var name: String
    var collapsed: Bool
}

struct Settings: Codable {
    var intervalSeconds = 120
    var notifications = true
}

struct AppState: Codable {
    var version = 1
    var groups: [Group] = []
    var prs: [TrackedPR] = []
    var settings = Settings()
    /// Set by the MCP server to ask the running app for an immediate check.
    var refreshRequestedAt: Date?
    var lastRefresh: Date?
}

struct Removed {
    var groups: [Group] = []
    var prs: [TrackedPR] = []
    var isEmpty: Bool { groups.isEmpty && prs.isEmpty }
}

// MARK: - Edits shared by the app and the MCP server

extension AppState {
    struct AddResult { var added: [String] = []; var moved: [String] = []; var unchanged: [String] = [] }

    mutating func add(_ links: [PRLink], groupID: String?, session: AgentSession? = nil) -> AddResult {
        var result = AddResult()
        for link in links {
            if let i = prs.firstIndex(where: { $0.key == link.key }) {
                if let groupID, prs[i].groupID != groupID {
                    prs[i].groupID = groupID
                    result.moved.append(link.key)
                } else {
                    result.unchanged.append(link.key)
                }
            } else {
                prs.append(TrackedPR(key: link.key, url: link.url, repo: link.repo, number: link.number,
                                     host: link.host, groupID: groupID, addedAt: Date(), session: session))
                result.added.append(link.key)
            }
        }
        return result
    }

    mutating func move(_ keys: [String], groupID: String?) {
        for i in prs.indices where keys.contains(prs[i].key) { prs[i].groupID = groupID }
    }

    mutating func remove(_ keys: [String]) -> Removed {
        let gone = prs.filter { keys.contains($0.key) }
        prs.removeAll { keys.contains($0.key) }
        return Removed(prs: gone)
    }

    /// Removes a group. Its pull requests are removed too, or kept without a group.
    mutating func removeGroup(_ id: String, keepPRs: Bool) -> Removed {
        guard let group = groups.first(where: { $0.id == id }) else { return Removed() }
        groups.removeAll { $0.id == id }
        let members = prs.filter { $0.groupID == id }
        if keepPRs {
            move(members.map(\.key), groupID: nil)
            return Removed()
        }
        prs.removeAll { $0.groupID == id }
        return Removed(groups: [group], prs: members)
    }

    mutating func restore(_ removed: Removed) {
        for g in removed.groups where !groups.contains(where: { $0.id == g.id }) { groups.append(g) }
        for var p in removed.prs where !prs.contains(where: { $0.key == p.key }) {
            if let id = p.groupID, !groups.contains(where: { $0.id == id }) { p.groupID = nil }
            prs.append(p)
        }
    }

    // MARK: Merge order

    /// The pull request this one still waits for. Nothing once that is merged or no longer in the list.
    func blocker(of pr: TrackedPR) -> TrackedPR? {
        guard let key = pr.after, pr.snapshot?.status.isFinal != true, let first = prs.first(where: { $0.key == key }),
              first.snapshot?.status != .merged else { return nil }
        return first
    }
    func isReady(_ pr: TrackedPR) -> Bool { pr.snapshot?.status == .ready && blocker(of: pr) == nil }

    /// Returns false, and changes nothing, if the two would end up waiting for each other.
    mutating func setAfter(_ key: String, _ first: String?) -> Bool {
        guard let i = prs.firstIndex(where: { $0.key == key }) else { return false }
        var next = first, seen = Set<String>()
        while let k = next, seen.insert(k).inserted {
            if k == key { return false }
            next = prs.first { $0.key == k }?.after
        }
        if let first, !prs.contains(where: { $0.key == first }) { return false }
        prs[i].after = first
        return true
    }

    func group(named name: String) -> Group? {
        let wanted = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return groups.first { $0.name.caseInsensitiveCompare(wanted) == .orderedSame }
    }

    /// Finds the group with this name, or creates it. Returns nil for an empty name.
    mutating func groupID(named name: String) -> String? {
        let clean = name.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !clean.isEmpty else { return nil }
        if let found = group(named: clean) { return found.id }
        let new = Group(id: UUID().uuidString, name: clean, collapsed: false)
        groups.append(new)
        return new.id
    }

    /// Accepts a link, "repo#12", or "workspace/repo#12".
    func keys(matching reference: String) -> [String] {
        let links = PRLink.find(in: reference)
        if !links.isEmpty { return links.map(\.key).filter { k in prs.contains { $0.key == k } } }
        let ref = reference.trimmingCharacters(in: .whitespacesAndNewlines).lowercased()
        return prs.filter {
            let full = "\($0.repo)#\($0.number)".lowercased()
            return full == ref || full.hasSuffix("/" + ref)
        }.map(\.key)
    }
}
