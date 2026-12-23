import Foundation

/// A status change worth telling the user about.
struct ChangeEvent: Equatable {
    var key: String
    var url: String
    var title: String      // "Ready to merge"
    var subtitle: String   // "payments-api #12"
    var body: String       // pull request title, then the reason
}

enum Changes {
    /// Compares the previous check with the new one. At most one event per pull request per check.
    static func event(for pr: TrackedPR, new: Snapshot) -> ChangeEvent? {
        guard let old = pr.snapshot else { return nil }   // first check: nothing to compare with
        let before = pr.baseline ?? old.status
        let github = pr.service == .github
        let failed = github ? "Checks failed" : "Build failed"
        var headline: String?
        var reason: String? = new.summary

        if new.status != before {
            switch new.status {
            case .merged: headline = "Merged"
            case .declined: headline = github ? "Closed" : "Declined"
            case .ready: headline = "Ready to merge"
            case .conflict: headline = "Merge conflict"
            case .blocked:
                headline = new.builds.failed > old.builds.failed ? failed
                    : before == .ready ? "No longer ready to merge"
                    : before == .conflict ? "Conflict resolved, still blocked" : "Blocked"
            case .draft: headline = "Back to draft"
            case .running, .unknown: break   // in-between states
            }
        }
        if headline == nil, !new.status.isFinal {
            let newChanges = new.changesRequestedBy.filter { !old.changesRequestedBy.contains($0) }
            let newApprovals = new.approvedBy.filter { !old.approvedBy.contains($0) }
            if new.builds.failed > 0, old.builds.failed == 0 { headline = failed }
            else if !newChanges.isEmpty { headline = "Changes requested by \(names(newChanges))" }
            else if !newApprovals.isEmpty { headline = "Approved by \(names(newApprovals))" }
        }
        guard let headline else { return nil }
        if reason == headline || new.status == .merged || new.status == .declined { reason = nil }
        let repo = pr.repo.split(separator: "/").last.map(String.init) ?? pr.repo
        return ChangeEvent(key: pr.key, url: pr.url, title: headline, subtitle: "\(repo) #\(pr.number)",
                           body: [new.title, reason].compactMap { $0 }.joined(separator: "\n"))
    }

    static func nextBaseline(old: Status?, new: Status) -> Status? {
        new == .unknown || new == .running ? (old ?? new) : new
    }
}
