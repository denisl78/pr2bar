import Foundation

/// Turns a service's answers into one status, one short sentence and a list of checks.
enum StatusMapper {

    // MARK: Bitbucket Cloud

    /// `mergeability` is nil when Bitbucket did not answer the merge check request.
    static func cloud(pr: JSONValue, mergeability: JSONValue?, builds: Builds) -> Snapshot {
        let target = pr["destination"]["branch"]["name"].string ?? "?"
        var approved: [String] = [], changes: [String] = []
        for p in pr["participants"].array {
            let name = p["user"]["display_name"].string ?? "Someone"
            if p["state"].string == "changes_requested" { changes.append(name) }
            else if p["approved"].bool == true { approved.append(name) }
        }
        let tasks = pr["task_count"].int ?? 0
        let context = Context(target: target, builds: builds, tasks: tasks, approved: approved, changes: changes)

        var checks: [Check] = []
        var conflict = false, gitUnknown = false, queued = false, noPermission = false
        for c in mergeability?["values"].array ?? [] {
            let state = checkState(c["status"].string)
            let blocking = c["blocking"].bool ?? (state == .fail)
            switch c["type"].string ?? "" {
            case "pullrequest_state_check":
                queued = queued || (c["state"].string ?? "").uppercased().contains("QUEUE")
            case "current_user_permission_check":
                if state == .fail {
                    noPermission = true
                    checks.append(Check(label: "Your merge permission", state: .fail,
                                        detail: "Someone with merge access has to merge it", blocking: blocking))
                }
            case "git_mergeability_check":
                let reason = c["reason"].string
                conflict = state == .fail
                gitUnknown = state == .unknown
                let detail = conflict
                    ? (reason == "merge_impossible" ? "Git can't merge this into \(target)" : "Conflicts with \(target)")
                    : (gitUnknown ? "Bitbucket couldn't check for conflicts" : nil)
                checks.append(Check(label: "Conflicts", state: state, detail: detail, blocking: blocking))
            case "standard_merge_check":
                checks.append(standard(c, state: state, blocking: blocking, context: context))
            case "custom_pre_merge_check", "custom_on_merge_check", "custom_merge_check":
                checks.append(Check(label: c["check"]["name"].string ?? c["name"].string ?? "Custom check", state: state,
                                    detail: c["message"].string ?? c["check"]["message"].string, blocking: blocking))
            case "merge_queue_check":
                queued = queued || c["queued"].bool == true
                checks.append(Check(label: "Merge queue", state: queued ? .pending : state,
                                    detail: queued ? "Waiting in the merge queue" : nil, blocking: blocking))
            default:
                break
            }
        }
        checks += context.extraChecks(existing: checks)

        let status: Status, summary: String
        switch (pr["state"].string ?? "").uppercased() {
        case "MERGED": (status, summary) = (.merged, "Merged into \(target)")
        case "DECLINED": (status, summary) = (.declined, "Declined")
        case "SUPERSEDED": (status, summary) = (.declined, "Superseded by another pull request")
        default:
            (status, summary) = open(checks: checks, draft: pr["draft"].bool ?? false, conflict: conflict, queued: queued,
                                     known: mergeability != nil && !gitUnknown, noPermission: noPermission,
                                     context: context)
        }
        return Snapshot(title: pr["title"].string ?? "Untitled",
                        author: pr["author"]["display_name"].string ?? "",
                        sourceBranch: pr["source"]["branch"]["name"].string ?? "?", targetBranch: target,
                        status: status, summary: summary, checks: status.isFinal ? [] : checks, builds: builds,
                        approvedBy: approved, changesRequestedBy: changes, fetchedAt: Date(),
                        head: pr["source"]["commit"]["hash"].string)
    }

    private static func standard(_ c: JSONValue, state: CheckState, blocking: Bool, context: Context) -> Check {
        let inner = c["check"]
        let kind = inner["kind"].string ?? c["kind"].string ?? "merge_check"
        let need = (inner["requirement"].exists ? inner["requirement"] : c["requirement"]).count
        let have = (inner["observed"].exists ? inner["observed"] : c["observed"]).count
        let bad = state == .fail
        var label = kind.replacingOccurrences(of: "_", with: " ")
        label = label.prefix(1).uppercased() + label.dropFirst()
        var detail: String?

        if kind.contains("approval") {
            label = kind.contains("default_reviewer") ? "Default reviewer approvals" : "Approvals"
            if kind.contains("reset") || kind.contains("smart") { label = "Approval reset" }
            else if let need, let have {
                detail = bad && need > have ? "Needs \(need - have) more approval\(need - have == 1 ? "" : "s")" : "\(have) of \(need)"
            } else if bad { detail = "Needs more approvals" }
        } else if kind.contains("build") {
            label = "Builds"
            detail = context.buildText ?? (bad ? "Needs a passing build" : nil)
        } else if kind.contains("task") {
            label = "Tasks"
            let open = have ?? context.tasks
            detail = bad ? (open > 0 ? plural(open, "open task") : "Has open tasks") : nil
        } else if kind.contains("change") && kind.contains("request") {
            label = "Change requests"
            detail = bad ? context.changesText ?? "Changes requested" : nil
        } else if kind.contains("behind") {
            label = "Up to date"
            detail = bad ? (have.map { "\(plural($0, "commit")) behind \(context.target)" } ?? "Too far behind \(context.target)") : nil
        }
        return Check(label: label, state: state, detail: detail, blocking: blocking)
    }

    private static func checkState(_ s: String?) -> CheckState {
        switch (s ?? "").uppercased() {
        case "PASSED": return .pass
        case "FAILED": return .fail
        case "PENDING": return .pending
        case "SKIPPED": return .skipped
        default: return .unknown
        }
    }

    // MARK: Bitbucket Data Center

    /// `merge` is the answer of `GET .../merge`; nil when it could not be read.
    static func server(pr: JSONValue, merge: JSONValue?, builds: Builds) -> Snapshot {
        let target = pr["toRef"]["displayId"].string ?? "?"
        var approved: [String] = [], changes: [String] = []
        for r in pr["reviewers"].array {
            let name = r["user"]["displayName"].string ?? "Someone"
            if r["status"].string == "NEEDS_WORK" { changes.append(name) }
            else if r["approved"].bool == true { approved.append(name) }
        }
        let context = Context(target: target, builds: builds, tasks: pr["properties"]["openTaskCount"].int ?? 0,
                              approved: approved, changes: changes)
        var checks: [Check] = []
        var conflict = false, gitUnknown = false
        if let merge {
            conflict = merge["conflicted"].bool ?? false
            gitUnknown = !conflict && merge["outcome"].string == "UNKNOWN"
            checks.append(Check(label: "Conflicts", state: conflict ? .fail : gitUnknown ? .unknown : .pass,
                                detail: conflict ? "Conflicts with \(target)" : nil, blocking: conflict))
            for veto in merge["vetoes"].array {
                let short = veto["summaryMessage"].string ?? "Merge check failed"
                let long = veto["detailedMessage"].string
                checks.append(Check(label: short, state: .fail, detail: long == short ? nil : long, blocking: true))
            }
        }
        checks += context.extraChecks(existing: checks)

        let status: Status, summary: String
        switch (pr["state"].string ?? "").uppercased() {
        case "MERGED": (status, summary) = (.merged, "Merged into \(target)")
        case "DECLINED": (status, summary) = (.declined, "Declined")
        default:
            var known = merge != nil && !gitUnknown
            // Bitbucket says "no" without a listed reason: blocked, but we can't name the cause.
            if let merge, merge["canMerge"].bool == false, !checks.contains(where: \.blocking), known {
                checks.append(Check(label: "Merge blocked by Bitbucket", state: .fail, detail: nil, blocking: true))
                known = true
            }
            (status, summary) = open(checks: checks, draft: pr["draft"].bool ?? false, conflict: conflict, queued: false,
                                     known: known, noPermission: false, context: context)
        }
        return Snapshot(title: pr["title"].string ?? "Untitled",
                        author: pr["author"]["user"]["displayName"].string ?? "",
                        sourceBranch: pr["fromRef"]["displayId"].string ?? "?", targetBranch: target,
                        status: status, summary: summary, checks: status.isFinal ? [] : checks, builds: builds,
                        approvedBy: approved, changesRequestedBy: changes, fetchedAt: Date(),
                        head: pr["fromRef"]["latestCommit"].string)
    }

    // MARK: GitHub

    private struct Run { var name: String, state: CheckState, required: Bool }

    /// `checks` are the check runs and commit statuses of the newest commit.
    static func github(repo: JSONValue, checks nodes: [JSONValue], checksHidden: Bool) -> Snapshot {
        let pr = repo["pullRequest"], rule = pr["baseRef"]["refUpdateRule"]
        let target = pr["baseRefName"].string ?? "?"
        func person(_ v: JSONValue) -> String { v["name"].string.flatMap { $0.isEmpty ? nil : $0 } ?? v["login"].string ?? "Someone" }
        let reviews = pr["latestOpinionatedReviews"]["nodes"].array
        let approved = reviews.filter { $0["state"].string == "APPROVED" }.map { person($0["author"]) }
        let changes = reviews.filter { $0["state"].string == "CHANGES_REQUESTED" }.map { person($0["author"]) }
        let context = Context(target: target, builds: Builds(), tasks: 0, approved: approved, changes: changes)

        // GitHub's verdict decides; everything below explains it.
        let verdict = pr["mergeStateStatus"].string ?? "UNKNOWN", draft = pr["isDraft"].bool ?? false
        let blocked = verdict == "BLOCKED" || verdict == "BEHIND" || draft
        let conflict = verdict == "DIRTY" || pr["mergeable"].string == "CONFLICTING"
        let gitUnknown = !conflict && pr["mergeable"].string != "MERGEABLE"
        let queued = pr["isInMergeQueue"].bool ?? false
        let hidden = checksHidden || nodes.contains { !$0.exists }
        var checks = [Check(label: "Conflicts", state: conflict ? .fail : gitUnknown ? .unknown : .pass,
                            detail: conflict ? "Conflicts with \(target)" : gitUnknown ? "GitHub is still checking for conflicts" : nil, blocking: conflict)]

        switch pr["reviewDecision"].string {
        case "APPROVED":
            checks.append(Check(label: "Approvals", state: .pass, detail: approved.isEmpty ? nil : "Approved by \(names(approved))", blocking: false))
        case "REVIEW_REQUIRED":
            let more = (rule["requiredApprovingReviewCount"].int ?? 0) - approved.count
            checks.append(Check(label: "Approvals", state: .fail, detail: more > 0 ? "Needs \(more) more approval\(more == 1 ? "" : "s")"
                : rule["requiresCodeOwnerReviews"].bool == true ? "Needs a code owner's approval" : "Needs an approval", blocking: blocked))
        case "CHANGES_REQUESTED":
            checks.append(Check(label: "Change requests", state: .fail, detail: context.changesText ?? "Changes requested", blocking: blocked))
        default: break
        }

        let runs = latest(nodes), required = runs.filter(\.required), others = runs.filter { !$0.required }
        let missing = blocked && !hidden ? (rule["requiredStatusCheckContexts"].array.compactMap(\.string)).filter { name in !runs.contains { $0.name == name } } : []
        if !required.isEmpty || !missing.isEmpty {
            var check = summary(required, label: "Required checks")
            if check.state != .fail, !missing.isEmpty {
                check.state = .pending
                check.detail = missing.count == 1 ? "Waiting for \(missing[0])" : "Waiting for \(missing.count) checks"
            }
            check.blocking = blocked && check.state != .pass
            checks.append(check)
        }
        if !others.isEmpty { checks.append(summary(others, label: required.isEmpty && missing.isEmpty ? "Checks" : "Other checks")) }
        if hidden {
            checks.append(Check(label: "Checks", state: .unknown, detail: "This token can't read all check results", blocking: false))
        } else if verdict == "UNSTABLE", !runs.contains(where: { $0.state == .fail || $0.state == .pending }) {
            checks.append(Check(label: "Checks", state: .pending, detail: "Some checks haven't passed", blocking: false))
        }
        if verdict == "BEHIND" { checks.append(Check(label: "Up to date", state: .fail, detail: "Behind \(target)", blocking: true)) }
        checks += context.extraChecks(existing: checks)

        let unresolved = pr["reviewThreads"]["nodes"].array.filter { $0["isResolved"].bool == false }.count
        if unresolved > 0 {
            let explains = rule["requiresConversationResolution"].bool == true || (verdict == "BLOCKED" && !checks.contains(where: \.blocking))
            checks.append(Check(label: "Conversations", state: .fail, detail: plural(unresolved, "unresolved conversation"), blocking: blocked && explains))
        }
        if queued { checks.append(Check(label: "Merge queue", state: .pending, detail: "Waiting in the merge queue", blocking: true)) }
        if verdict == "BLOCKED", !draft, !checks.contains(where: \.blocking) {
            checks.append(Check(label: "Repository rules", state: .fail,
                                detail: hidden ? "Blocked by a rule or a check this token can't read" : "Blocked by the repository's rules", blocking: true))
        }
        let noPermission = ["READ", "TRIAGE", "MODERATE"].contains(repo["viewerPermission"].string ?? "")
        if noPermission {
            checks.append(Check(label: "Your merge permission", state: .fail, detail: "Someone with write access has to merge it", blocking: false))
        }

        let status: Status, text: String
        switch pr["state"].string ?? "" {
        case "MERGED": (status, text) = (.merged, "Merged into \(target)")
        case "CLOSED": (status, text) = (.declined, "Closed")
        default:
            (status, text) = open(checks: checks, draft: draft, conflict: conflict, queued: queued, known: !gitUnknown && verdict != "UNKNOWN",
                                  noPermission: noPermission, context: context)
        }
        let builds = Builds(passed: runs.filter { $0.state == .pass }.count, failed: runs.filter { $0.state == .fail }.count,
                            running: runs.filter { $0.state == .pending }.count)
        return Snapshot(title: pr["title"].string ?? "Untitled", author: person(pr["author"]),
                        sourceBranch: pr["headRefName"].string ?? "?", targetBranch: target,
                        status: status, summary: text, checks: status.isFinal ? [] : checks, builds: builds,
                        approvedBy: approved, changesRequestedBy: changes, fetchedAt: Date(),
                        head: pr["headRefOid"].string, mergeMethod: githubMergeMethod(repo))
    }

    /// What GitHub's own button would do for this person: their last or the default method, if it's allowed here.
    static func githubMergeMethod(_ repo: JSONValue) -> String? {
        if repo["pullRequest"]["isMergeQueueEnabled"].bool == true { return "queue" }
        let linear = repo["pullRequest"]["baseRef"]["refUpdateRule"]["requiresLinearHistory"].bool == true
        let allowed = ["merge": repo["mergeCommitAllowed"].bool == true && !linear, "squash": repo["squashMergeAllowed"].bool == true,
                       "rebase": repo["rebaseMergeAllowed"].bool == true]
        let usual = repo["viewerDefaultMergeMethod"].string?.lowercased() ?? "merge"
        return [usual, "merge", "squash", "rebase"].first { allowed[$0] == true }
    }

    /// One entry per check. A check that ran again counts only once, with its newest result.
    private static func latest(_ nodes: [JSONValue]) -> [Run] {
        var order: [String] = [], newest: [String: (at: String, run: Run)] = [:]
        for n in nodes where n.exists {
            let isRun = n["__typename"].string == "CheckRun"
            let name = (isRun ? n["name"] : n["context"]).string ?? "Check"
            let flow = n["checkSuite"]["workflowRun"]
            let key = [isRun ? "run" : "status", name, flow["workflow"]["name"].string ?? "", flow["event"].string ?? ""].joined(separator: "\n")
            let state: CheckState
            if isRun, n["status"].string != "COMPLETED" { state = .pending }
            else {
                switch (isRun ? n["conclusion"] : n["contextState"]).string ?? "" {
                case "SUCCESS", "NEUTRAL": state = .pass
                case "SKIPPED": state = .skipped
                case "PENDING", "EXPECTED", "STALE", "": state = .pending
                default: state = .fail   // FAILURE, ERROR, TIMED_OUT, CANCELLED, ACTION_REQUIRED, STARTUP_FAILURE
                }
            }
            let at = (isRun ? n["startedAt"] : n["createdAt"]).string ?? "9999"   // not started yet
            if let known = newest[key], known.at > at { continue }
            if newest[key] == nil { order.append(key) }
            newest[key] = (at, Run(name: name, state: state, required: n["isRequired"].bool ?? false))
        }
        return order.compactMap { newest[$0]?.run }
    }

    private static func summary(_ runs: [Run], label: String) -> Check {
        func pick(_ state: CheckState) -> [Run] { runs.filter { $0.state == state } }
        let failed = pick(.fail), pending = pick(.pending), passed = pick(.pass)
        if !failed.isEmpty { return Check(label: label, state: .fail, detail: failed.count == 1 ? "\(failed[0].name) failed" : "\(failed.count) checks failed", blocking: false) }
        if !pending.isEmpty { return Check(label: label, state: .pending, detail: pending.count == 1 ? "\(pending[0].name) is running" : "\(pending.count) checks running", blocking: false) }
        return Check(label: label, state: passed.isEmpty ? .skipped : .pass, detail: passed.isEmpty ? "Skipped" : "\(passed.count) passed", blocking: false)
    }

    // MARK: Shared

    struct Context {
        var target: String, builds: Builds, tasks: Int, approved: [String], changes: [String]

        var buildText: String? {
            if builds.failed > 0 { return plural(builds.failed, "build") + " failed" }
            if builds.running > 0 { return plural(builds.running, "build") + " running" }
            if builds.passed > 0 { return "\(builds.passed) passed" }
            return nil
        }
        var changesText: String? { changes.isEmpty ? nil : "Changes requested by \(names(changes))" }

        /// Useful facts that no configured merge check covers. They never block.
        func extraChecks(existing: [Check]) -> [Check] {
            func covered(_ word: String) -> Bool { existing.contains { $0.label.lowercased().contains(word) } }
            var out: [Check] = []
            if builds.total > 0, !covered("build") {
                out.append(Check(label: "Builds", state: builds.failed > 0 ? .fail : builds.running > 0 ? .pending : .pass,
                                 detail: buildText, blocking: false))
            }
            if !approved.isEmpty, !covered("approv") {
                out.append(Check(label: "Approvals", state: .pass, detail: "Approved by \(names(approved))", blocking: false))
            }
            if let changesText, !covered("change") {
                out.append(Check(label: "Change requests", state: .fail, detail: changesText, blocking: false))
            }
            if tasks > 0, !covered("task") {
                out.append(Check(label: "Tasks", state: .fail, detail: plural(tasks, "open task"), blocking: false))
            }
            return out
        }
    }

    private static func open(checks: [Check], draft: Bool, conflict: Bool, queued: Bool, known: Bool,
                             noPermission: Bool, context: Context) -> (Status, String) {
        // Lacking merge rights doesn't make the pull request itself unready.
        let blockers = checks.filter { $0.blocking && $0.label != "Your merge permission" }
        func text(_ list: [Check]) -> String { list.map { $0.detail ?? $0.label }.joined(separator: " · ") }

        if draft { return (.draft, "Draft") }
        if conflict { return (.conflict, text(blockers.isEmpty ? checks.filter { $0.label == "Conflicts" } : blockers)) }
        if queued { return (.running, "In the merge queue") }
        let failed = blockers.filter { $0.state == .fail }
        if !failed.isEmpty { return (.blocked, text(failed)) }
        let pending = blockers.filter { $0.state == .pending }
        if !pending.isEmpty { return (.running, text(pending)) }
        if !known || !blockers.isEmpty {
            return (.unknown, blockers.isEmpty ? "Merge checks not available" : text(blockers))
        }
        var summary = "Ready to merge"
        if noPermission { summary += " by someone with access" }
        let open = checks.filter { !$0.blocking && $0.label != "Your merge permission" }
        if let warning = open.first(where: { $0.state == .fail }) ?? open.first(where: { $0.state == .pending }) {
            summary += " · " + (warning.detail ?? warning.label)
        }
        return (.ready, summary)
    }
}
