import Foundation

/// Checks pull requests and records what changed.
final class Refresher {
    struct Outcome { var events: [ChangeEvent] = [] }

    private let store: Store
    private let client: PRClient
    /// Hosts whose request limit was reached, and when to ask them again. Others carry on.
    var pausedUntil: [String: Date] = [:]

    init(store: Store, client: PRClient) { self.store = store; self.client = client }

    /// Bitbucket Cloud allows roughly 1,000 requests an hour and a check costs three per open pull request.
    /// GitHub allows 5,000 and a check costs one or two. Long lists are checked a little less often, which
    /// stays under 600 an hour for Bitbucket and 2,000 for GitHub.
    static func interval(for state: AppState) -> TimeInterval {
        let open = state.prs.filter { !$0.isSettled }
        let github = open.filter { $0.service == .github }.count
        return max(TimeInterval(state.settings.intervalSeconds), Double((open.count - github) * 3) * 3600 / 600, Double(github * 2) * 3600 / 2000)
    }

    /// `onlyNew` checks just the pull requests that have never been checked.
    func run(onlyNew: Bool = false) async throws -> Outcome {
        let targets = try store.read().prs.filter {
            onlyNew ? ($0.snapshot == nil && $0.error == nil) : !$0.isSettled
        }
        let hosts = Dictionary(targets.map { ($0.key, $0.host) }, uniquingKeysWith: { a, _ in a })
        let started = Date()
        var outcome = Outcome()
        var results: [String: Result<Snapshot, ServiceError>] = [:]

        await withTaskGroup(of: (String, Result<Snapshot, ServiceError>).self) { tasks in
            var waiting = targets.makeIterator()
            func startNext() {
                while let pr = waiting.next() {
                    guard let link = PRLink.find(in: pr.url).first else { results[pr.key] = .failure(.badAnswer); continue }
                    if let until = pausedUntil[link.host], until > Date() {
                        results[pr.key] = .failure(.rateLimited(until.timeIntervalSinceNow))
                        continue
                    }
                    let client = self.client
                    tasks.addTask {
                        do { return (pr.key, .success(try await client.snapshot(for: link))) }
                        catch let e as ServiceError { return (pr.key, .failure(e)) }
                        catch { return (pr.key, .failure(.offline)) }
                    }
                    return
                }
            }
            for _ in 0..<4 { startNext() }
            for await (key, result) in tasks {
                results[key] = result
                if case .failure(.rateLimited(let wait)) = result {
                    if let host = hosts[key] { pausedUntil[host] = max(pausedUntil[host] ?? .distantPast, Date().addingTimeInterval(wait)) }
                }
                startNext()
            }
        }

        try store.edit { state in
            let waited = Set(state.prs.filter { state.blocker(of: $0) != nil }.map(\.key))
            for i in state.prs.indices {
                guard let result = results[state.prs[i].key] else { continue }
                // A merge finished while this check was under way: its answer is newer.
                if let known = state.prs[i].snapshot, known.fetchedAt > started { continue }
                switch result {
                case .success(let snapshot):
                    if let event = Changes.event(for: state.prs[i], new: snapshot) { outcome.events.append(event) }
                    state.prs[i].baseline = Changes.nextBaseline(old: state.prs[i].baseline, new: snapshot.status)
                    state.prs[i].snapshot = snapshot
                    state.prs[i].error = nil
                case .failure(let error):
                    state.prs[i].error = error.message(state.prs[i].service)
                }
            }
            // "Ready to merge" comes only when it's its turn: when the one it waits for is merged.
            outcome.events.removeAll { event in
                event.title == "Ready to merge" && state.prs.contains { $0.key == event.key && state.blocker(of: $0) != nil }
            }
            for pr in state.prs where waited.contains(pr.key) && state.isReady(pr) && !outcome.events.contains(where: { $0.key == pr.key }) {
                let first = state.prs.first { $0.key == pr.after }
                outcome.events.append(ChangeEvent(key: pr.key, url: pr.url, title: "Ready to merge", subtitle: pr.label,
                                                  body: [pr.snapshot?.title, first.map { "\($0.label) is merged" }].compactMap { $0 }.joined(separator: "\n")))
            }
            // Say so once when the last pull request of a group is merged.
            var announced = Set<String>()
            for e in outcome.events.indices.reversed() {
                guard let pr = state.prs.first(where: { $0.key == outcome.events[e].key }), pr.snapshot?.status == .merged,
                      let note = Self.groupDone(state, pr), announced.insert(pr.groupID ?? "").inserted else { continue }
                outcome.events[e].body += "\n" + note
            }
            if !onlyNew { state.lastRefresh = Date() }
        }
        return outcome
    }

    enum MergeOutcome: Equatable { case merged, accepted, stopped(String), needsScope(String) }

    /// Merges one pull request, but only if it still is what the user confirmed:
    /// same newest commit, same target branch, and ready. Checks it again right before merging.
    func merge(key: String, head: String?, target: String) async throws -> MergeOutcome {
        let state = try store.read()
        guard let pr = state.prs.first(where: { $0.key == key }), let link = PRLink.find(in: pr.url).first else {
            return .stopped("It is no longer in the list")
        }
        if let first = state.blocker(of: pr) { return .stopped("Not merged, \(first.label) has to be merged first") }
        do {
            let now = try await client.snapshot(for: link)
            try record(now, key: key)
            if now.status == .merged { return .stopped("It was already merged") }
            guard now.status == .ready else { return .stopped("Not merged, it changed: \(now.summary)") }
            guard now.head == head, now.targetBranch == target else {
                return .stopped("Not merged, it was updated since you last looked. Review it, then merge again")
            }
            let answer = try await client.merge(link, head: now.head)
            if let after = try? await client.snapshot(for: link) {
                try record(after, key: key)
                if after.status == .merged { return .merged }
            }
            return answer == .merged ? .merged : .accepted
        } catch ServiceError.mergeNeedsScope {
            return .needsScope(ServiceError.mergeNeedsScope.message(link.service))
        } catch let error as ServiceError {
            if let after = try? await client.snapshot(for: link) {
                try record(after, key: key)
                if after.status == .merged { return .merged }
            }
            return .stopped(error.message(link.service))
        }
    }

    private func record(_ snapshot: Snapshot, key: String) throws {
        try store.edit { state in
            guard let i = state.prs.firstIndex(where: { $0.key == key }) else { return }
            state.prs[i].snapshot = snapshot
            state.prs[i].baseline = Changes.nextBaseline(old: state.prs[i].baseline, new: snapshot.status)
            state.prs[i].error = nil
        }
    }

    private static func groupDone(_ state: AppState, _ pr: TrackedPR) -> String? {
        guard let id = pr.groupID, let group = state.groups.first(where: { $0.id == id }) else { return nil }
        let members = state.prs.filter { $0.groupID == id }
        guard members.count > 1, members.allSatisfy({ $0.snapshot?.status == .merged }) else { return nil }
        return "All \(members.count) in \(group.name) are merged"
    }
}
