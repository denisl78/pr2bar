import Foundation

/// Checks pull requests and records what changed.
final class Refresher {
    struct Outcome { var events: [ChangeEvent] = []; var waitBeforeNext: TimeInterval? }

    private let store: Store
    private let client: BitbucketClient

    init(store: Store, client: BitbucketClient) { self.store = store; self.client = client }

    /// Bitbucket Cloud allows roughly 1,000 requests an hour and a check costs three per open
    /// pull request, so long lists are checked a little less often. This stays under 600 an hour.
    static func interval(for state: AppState) -> TimeInterval {
        let open = state.prs.filter { $0.snapshot?.status.isFinal != true }.count
        return max(TimeInterval(state.settings.intervalSeconds), Double(open * 3) * 3600 / 600)
    }

    /// `onlyNew` checks just the pull requests that have never been checked.
    func run(onlyNew: Bool = false) async throws -> Outcome {
        let targets = try store.read().prs.filter {
            onlyNew ? ($0.snapshot == nil && $0.error == nil) : $0.snapshot?.status.isFinal != true
        }
        let started = Date()
        var outcome = Outcome()
        var results: [String: Result<Snapshot, BitbucketError>] = [:]

        await withTaskGroup(of: (String, Result<Snapshot, BitbucketError>).self) { tasks in
            var waiting = targets.makeIterator()
            func startNext() {
                while let pr = waiting.next() {
                    guard let link = PRLink.find(in: pr.url).first else { results[pr.key] = .failure(.badAnswer); continue }
                    let client = self.client
                    tasks.addTask {
                        do { return (pr.key, .success(try await client.snapshot(for: link))) }
                        catch let e as BitbucketError { return (pr.key, .failure(e)) }
                        catch { return (pr.key, .failure(.offline)) }
                    }
                    return
                }
            }
            for _ in 0..<4 { startNext() }
            for await (key, result) in tasks {
                results[key] = result
                if case .failure(.rateLimited(let wait)) = result {
                    outcome.waitBeforeNext = max(outcome.waitBeforeNext ?? 0, wait)
                }
                if outcome.waitBeforeNext == nil { startNext() }
            }
        }

        try store.edit { state in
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
                    state.prs[i].error = error.message
                }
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
    /// same newest commit, same target branch, and ready. Checks Bitbucket right before merging.
    func merge(key: String, head: String?, target: String) async throws -> MergeOutcome {
        guard let pr = try store.read().prs.first(where: { $0.key == key }), let link = PRLink.find(in: pr.url).first else {
            return .stopped("It is no longer in the list")
        }
        do {
            let now = try await client.snapshot(for: link)
            try record(now, key: key)
            if now.status == .merged { return .stopped("It was already merged") }
            guard now.status == .ready else { return .stopped("Not merged, it changed: \(now.summary)") }
            guard now.head == head, now.targetBranch == target else {
                return .stopped("Not merged, it was updated since you last looked. Review it, then merge again")
            }
            let answer = try await client.merge(link)
            if let after = try? await client.snapshot(for: link) {
                try record(after, key: key)
                if after.status == .merged { return .merged }
            }
            return answer == .merged ? .merged : .accepted
        } catch BitbucketError.mergeNeedsScope {
            return .needsScope(BitbucketError.mergeNeedsScope.message)
        } catch let error as BitbucketError {
            if let after = try? await client.snapshot(for: link) {
                try record(after, key: key)
                if after.status == .merged { return .merged }
            }
            return .stopped(error.message)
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
