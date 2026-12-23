#if canImport(AppKit)
import AppKit
import ServiceManagement
import WebKit

@MainActor
enum MenuBarApp {
    private static var delegate: AppDelegate?

    /// What the app was called before version 1.3.
    nonisolated static let oldIdentifiers = ["io.github.idanso.prtracker", "local.prtracker.menubar"]

    /// Quits a copy of the old app, so its list can be taken over.
    static func retireOldApp() {
        let old = oldIdentifiers.flatMap { NSRunningApplication.runningApplications(withBundleIdentifier: $0) }
        old.forEach { _ = $0.terminate() }
        let end = Date().addingTimeInterval(5)
        while Date() < end, old.contains(where: { kill($0.processIdentifier, 0) == 0 }) { usleep(100_000) }
    }

    static func start(store: Store) {
        let app = NSApplication.shared
        // From a disk image, or the temporary place macOS runs unmoved downloads from, the path changes
        // every time, which would break Open at login and the MCP connection.
        let path = Bundle.main.bundlePath
        if path.hasPrefix("/Volumes/") || path.contains("/AppTranslocation/") {
            app.setActivationPolicy(.accessory)
            app.activate(ignoringOtherApps: true)
            let alert = NSAlert()
            alert.messageText = "Move pr2bar to Applications first"
            alert.informativeText = "In Finder, drag pr2bar into the Applications folder, then open it from there."
            alert.runModal()
            return
        }
        guard store.claimRunning() else { return }   // another copy is already in the menu bar
        let delegate = AppDelegate(store: store)
        Self.delegate = delegate
        app.delegate = delegate
        app.setActivationPolicy(.accessory)
        app.run()
    }
}

/// What the popover page needs to draw itself.
private struct PageModel: Encodable {
    struct Connection: Encodable { var host: String; var service: String; var cloud: Bool; var connected: Bool; var needed: Bool; var email: String? }
    var groups: [Group]
    var prs: [TrackedPR]
    var settings: Settings
    var lastRefresh: Date?
    var refreshing: Bool
    var connections: [Connection]
    var launchAtLogin: Bool
    var notificationsBlocked: Bool
    var version: String
    var guide: Bool
    var agents: [AgentSetup.Status]?
    var busyAgents: [String]
    var restartAgents: [String]
    var update: Update?
    var checkForUpdates: Bool

    struct Update: Encodable { var version: String; var installable: Bool; var installing: Bool; var problem: String? }
}

@MainActor
final class AppDelegate: NSObject, NSApplicationDelegate, NSPopoverDelegate, WKScriptMessageHandler, WKNavigationDelegate {
    private let store: Store
    private let credentials = Credentials()
    private let client: PRClient
    private let refresher: Refresher
    private let notifier = Notifier()

    private var statusItem: NSStatusItem!
    private let popover = NSPopover()
    private var webView: WKWebView!
    private var pageReady = false
    private var popoverClosedAt = Date.distantPast

    private var refreshing = false
    private var refreshAgain = false
    private var nextRefresh = Date.distantPast
    private var handledRequest: Date?
    private var undo = Removed()
    private var notificationsBlocked = false
    private var watcher: DispatchSourceFileSystemObject?

    private var agents: [AgentSetup.Status]?
    private var busyAgents: Set<String> = []
    private var restartAgents: Set<String> = []     // set up since the app started, so not loaded there yet

    private let version = Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0"
    /// Set by install.sh. Only then can the app rebuild itself; a downloaded copy can't replace itself safely.
    private let builtHere = Bundle.main.object(forInfoDictionaryKey: "BuiltOnThisMac") as? Bool ?? false
    private var release: Release?
    private var nextUpdateCheck = Date.distantPast
    private var updater: Process?
    private var updateProblem: String?
    private var changePending = false
    private var timer: Timer?

    init(store: Store) {
        self.store = store
        let credentials = self.credentials
        client = PRClient { credentials.credential(for: $0) }
        refresher = Refresher(store: store, client: client)
        super.init()
    }

    // MARK: Start

    func applicationDidFinishLaunching(_ notification: Notification) {
        buildMainMenu()
        buildStatusItem()
        buildPopover()
        handledRequest = state().refreshRequestedAt
        watchFile()
        startGuideIfNew()
        if guideDone { askForNotifications() }
        NSWorkspace.shared.notificationCenter.addObserver(self, selector: #selector(didWake), name: NSWorkspace.didWakeNotification, object: nil)
        timer = Timer.scheduledTimer(timeInterval: 10, target: self, selector: #selector(tick), userInfo: nil, repeats: true)
        timer?.tolerance = 3
        listChanged()
        tick()
        greetAfterUpdate()
        if state().prs.isEmpty {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.8) { [weak self] in self?.showPopover() }
        }
    }

    // MARK: First run

    private var guideDone: Bool {
        get { UserDefaults.standard.bool(forKey: "guideDone") }
        set { UserDefaults.standard.set(newValue, forKey: "guideDone") }
    }
    /// People who already use the app don't need the guide.
    private func startGuideIfNew() {
        if !guideDone, !state().prs.isEmpty || !credentials.hosts.isEmpty { guideDone = true }
    }
    private func askForNotifications() {
        notifier.requestPermission { [weak self] permission in
            self?.notificationsBlocked = permission == .denied
            self?.push()
        }
    }
    private func greetAfterUpdate() {
        let before = UserDefaults.standard.string(forKey: "version")
        UserDefaults.standard.set(version, forKey: "version")
        if let before, before != version, guideDone {
            notifier.show([ChangeEvent(key: "pr2bar", url: "", title: "pr2bar was updated", subtitle: "Version \(version)", body: "Your list and settings are as you left them.")])
        }
    }

    func applicationShouldHandleReopen(_ sender: NSApplication, hasVisibleWindows flag: Bool) -> Bool {
        showPopover()
        return false
    }

    /// Never shown, but it is what makes ⌘V, ⌘C, ⌘A and ⌘Q work inside the popover.
    private func buildMainMenu() {
        let main = NSMenu()
        let appItem = NSMenuItem(), editItem = NSMenuItem()
        let appMenu = NSMenu(), edit = NSMenu(title: "Edit")
        appMenu.addItem(withTitle: "Quit pr2bar", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "q")
        edit.addItem(withTitle: "Undo", action: Selector(("undo:")), keyEquivalent: "z")
        edit.addItem(withTitle: "Cut", action: #selector(NSText.cut(_:)), keyEquivalent: "x")
        edit.addItem(withTitle: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        edit.addItem(withTitle: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        edit.addItem(withTitle: "Select All", action: #selector(NSText.selectAll(_:)), keyEquivalent: "a")
        appItem.submenu = appMenu
        editItem.submenu = edit
        main.addItem(appItem)
        main.addItem(editItem)
        NSApp.mainMenu = main
    }

    private func buildStatusItem() {
        statusItem = NSStatusBar.system.statusItem(withLength: NSStatusItem.variableLength)
        guard let button = statusItem.button else { return }
        let image = NSImage(systemSymbolName: "arrow.triangle.pull", accessibilityDescription: "pr2bar")
        image?.isTemplate = true
        button.image = image
        button.imagePosition = .imageLeading
        button.font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .medium)
        button.target = self
        button.action = #selector(statusItemClicked)
        button.sendAction(on: [.leftMouseUp, .rightMouseUp])
        if image == nil { button.title = "PR" }
    }

    private func buildPopover() {
        let config = WKWebViewConfiguration()
        config.userContentController.add(self, name: "app")
        webView = WKWebView(frame: NSRect(x: 0, y: 0, width: 390, height: 200), configuration: config)
        webView.navigationDelegate = self
        webView.setValue(false, forKey: "drawsBackground")   // lets the popover's own material show through
        let controller = NSViewController()
        controller.view = webView
        popover.contentViewController = controller
        popover.contentSize = NSSize(width: 390, height: 200)
        popover.behavior = .transient
        popover.animates = false
        popover.delegate = self
        loadPage()
    }

    private func loadPage() {
        pageReady = false
        guard let url = Bundle.main.url(forResource: "popover", withExtension: "html"),
              let html = try? String(contentsOf: url, encoding: .utf8) else { return }
        webView.loadHTMLString(html, baseURL: nil)
    }

    // The page is local and never navigates anywhere.
    func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
        navigationAction.request.url?.absoluteString == "about:blank" ? .allow : .cancel
    }

    func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { loadPage() }

    // MARK: Popover

    @objc private func statusItemClicked() {
        if NSApp.currentEvent?.type == .rightMouseUp {
            let menu = NSMenu()
            menu.addItem(withTitle: "Check Now", action: #selector(checkNow), keyEquivalent: "").target = self
            menu.addItem(.separator())
            menu.addItem(withTitle: "Quit pr2bar", action: #selector(NSApplication.terminate(_:)), keyEquivalent: "")
            statusItem.menu = menu
            statusItem.button?.performClick(nil)
            statusItem.menu = nil
        } else if popover.isShown {
            popover.performClose(nil)
        } else if Date().timeIntervalSince(popoverClosedAt) > 0.25 {
            // Otherwise this same click has just closed it.
            showPopover()
        }
    }

    private func showPopover() {
        guard let button = statusItem.button, !popover.isShown else { return }
        notifier.permission { [weak self] in self?.notificationsBlocked = $0 == .denied }
        popover.show(relativeTo: button.bounds, of: button, preferredEdge: .minY)
        NSApp.activate(ignoringOtherApps: true)
        popover.contentViewController?.view.window?.makeKey()
        popover.contentViewController?.view.window?.makeFirstResponder(webView)
        push()
        run("app.opened()")
    }

    func popoverDidClose(_ notification: Notification) { popoverClosedAt = Date() }

    private func run(_ script: String) {
        if pageReady { webView.evaluateJavaScript(script, completionHandler: nil) }
    }
    private func json<T: Encodable>(_ value: T) -> String {
        let encoder = JSONEncoder()
        encoder.dateEncodingStrategy = .secondsSince1970
        return (try? encoder.encode(value)).flatMap { String(data: $0, encoding: .utf8) } ?? "null"
    }
    private func toast(_ text: String, undo: Bool = false) { run("app.toast(\(json(text)), \(undo))") }

    /// Sends the current list to the page.
    private func push() {
        let s = state()
        let used = Set(s.prs.map(\.host))
        let main = ["bitbucket.org", "github.com"]
        let servers = used.union(credentials.hosts).subtracting(main).sorted()
        let connections = (main + servers).map { host -> PageModel.Connection in
            let saved = credentials.credential(for: host)
            return .init(host: host, service: service(of: host, in: s).rawValue, cloud: main.contains(host), connected: saved != nil, needed: used.contains(host), email: saved?.email)
        }
        run("app.update(" + json(PageModel(groups: s.groups, prs: s.prs, settings: s.settings, lastRefresh: s.lastRefresh,
                                           refreshing: refreshing, connections: connections,
                                           launchAtLogin: SMAppService.mainApp.status == .enabled,
                                           notificationsBlocked: notificationsBlocked, version: version, guide: !guideDone,
                                           agents: agents, busyAgents: Array(busyAgents), restartAgents: Array(restartAgents),
                                           update: release.map { .init(version: $0.version, installable: builtHere, installing: updater != nil, problem: updateProblem) },
                                           checkForUpdates: checkForUpdates)) + ")")
    }

    private func service(of host: String, in s: AppState) -> Service {
        if host == "bitbucket.org" { return .bitbucket }
        if host == "github.com" || host.hasSuffix(".ghe.com") { return .github }
        return s.prs.first { $0.host == host }?.service ?? (credentials.githubHosts.contains(host) ? .github : .bitbucket)
    }

    // MARK: List

    private func state() -> AppState { (try? store.read()) ?? AppState() }

    @discardableResult
    private func edit<T>(_ change: (inout AppState) -> T) -> T? {
        do {
            let result = try store.edit(change)
            listChanged()
            return result
        } catch {
            toast("Couldn't save the list: \(error.localizedDescription)")
            return nil
        }
    }

    /// Notices edits made by the MCP server.
    private func watchFile() {
        let fd = open(store.directory.path, O_EVTONLY)
        guard fd >= 0 else { return }
        let source = DispatchSource.makeFileSystemObjectSource(fileDescriptor: fd, eventMask: .write, queue: .main)
        source.setEventHandler { [weak self] in
            Task { @MainActor in self?.fileTouched() }
        }
        source.setCancelHandler { close(fd) }
        source.resume()
        watcher = source
    }
    private func fileTouched() {
        guard !changePending else { return }
        changePending = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.15) { [weak self] in
            self?.changePending = false
            self?.listChanged()
        }
    }

    private func listChanged() {
        let s = state()
        let ready = s.prs.filter { $0.snapshot?.status == .ready }.count
        statusItem.button?.title = ready > 0 ? " \(ready)" : ""
        statusItem.button?.toolTip = ready > 0 ? "\(ready) ready to merge" : "pr2bar"
        push()
        if let asked = s.refreshRequestedAt, asked > (handledRequest ?? .distantPast) {
            handledRequest = asked
            refresh()
        } else if s.prs.contains(where: { $0.snapshot == nil && $0.error == nil }) {
            refresh(onlyNew: true)
        }
    }

    // MARK: Checking

    @objc private func tick() {
        if checkForUpdates, Date() >= nextUpdateCheck { lookForUpdate() }
        if Date() >= nextRefresh { refresh() } else if popover.isShown { push() }
    }
    @objc private func didWake() { nextRefresh = Date().addingTimeInterval(5) }
    @objc private func checkNow() { refresh() }

    private func refresh(onlyNew: Bool = false) {
        if refreshing {
            if !onlyNew { refreshAgain = true }
            return
        }
        refreshing = true
        push()
        Task { @MainActor in
            let outcome = try? await refresher.run(onlyNew: onlyNew)
            refreshing = false
            let s = state()
            if !onlyNew { nextRefresh = Date().addingTimeInterval(Refresher.interval(for: s)) }
            if s.settings.notifications, let events = outcome?.events, !events.isEmpty { notifier.show(events) }
            if refreshAgain { refreshAgain = false; refresh() } else { listChanged() }
        }
    }

    // MARK: Actions from the page

    func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
        guard let body = message.body as? [String: Any], let action = body["action"] as? String else { return }
        let keys = body["keys"] as? [String] ?? []
        let id = body["id"] as? String ?? ""
        let groupID = (body["groupID"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let on = body["on"] as? Bool ?? false

        switch action {
        case "ready":
            pageReady = true
            push()
            if popover.isShown { run("app.opened()") }
        case "resize":
            if let height = body["height"] as? Double { popover.contentSize = NSSize(width: 390, height: height) }
        case "close":
            popover.performClose(nil)
        case "quit":
            NSApp.terminate(nil)

        case "add":
            let links = PRLink.find(in: body["text"] as? String ?? "")
            guard !links.isEmpty else { return toast("No supported pull request links found.") }
            guard let result = edit({ s in
                if let groupID, let i = s.groups.firstIndex(where: { $0.id == groupID }) { s.groups[i].collapsed = false }
                return s.add(links, groupID: groupID)
            }) else { return }
            var parts: [String] = []
            if !result.added.isEmpty { parts.append("Added " + plural(result.added.count, "pull request")) }
            if !result.moved.isEmpty { parts.append("Moved " + plural(result.moved.count, "pull request")) }
            if !result.unchanged.isEmpty { parts.append(plural(result.unchanged.count, "link") + " already tracked") }
            toast(parts.joined(separator: ", "))
        case "open":
            let key = body["key"] as? String ?? ""
            if let pr = state().prs.first(where: { $0.key == key }), let url = URL(string: pr.url) {
                popover.performClose(nil)
                NSWorkspace.shared.open(url)
            }
        case "openSession":
            openSession(key: body["key"] as? String ?? "")
        case "copyResume":
            let key = body["key"] as? String ?? ""
            if let command = state().prs.first(where: { $0.key == key })?.session?.resumeCommand {
                copy(command)
                toast("Copied. Paste it in a terminal.")
            }
        case "copy":
            let all = state().prs
            let urls = keys.compactMap { key in all.first { $0.key == key }?.url }
            copy(urls.joined(separator: "\n"))
            toast("Copied " + plural(urls.count, "link"))
        case "move":
            edit { $0.move(keys, groupID: groupID) }
        case "remove":
            removed(edit { $0.remove(keys) })
        case "clearMerged":
            removed(edit { s in
                s.remove(s.prs.filter { $0.snapshot?.status == .merged && (id.isEmpty || $0.groupID == id) }.map(\.key))
            })
        case "undo":
            let back = undo
            undo = Removed()
            edit { $0.restore(back) }

        case "newGroup":
            if let new = edit({ $0.groupID(named: body["name"] as? String ?? "") }), let new { run("app.target(\(json(new)))") }
        case "renameGroup":
            let name = (body["name"] as? String ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            let taken = edit { s -> Bool in
                if let other = s.group(named: name), other.id != id { return true }
                if !name.isEmpty, let i = s.groups.firstIndex(where: { $0.id == id }) { s.groups[i].name = name }
                return false
            }
            if taken == true { toast("There is already a group called \(name)") }
        case "toggleGroup":
            edit { s in
                if let i = s.groups.firstIndex(where: { $0.id == id }) { s.groups[i].collapsed = body["collapsed"] as? Bool ?? false }
            }
        case "removeGroup":
            let gone = edit { $0.removeGroup(id, keepPRs: body["keep"] as? Bool ?? true) }
            if let gone, !gone.isEmpty { undo = gone; toast("Removed \(gone.groups.first?.name ?? "group")", undo: true) }

        case "checkAgents":
            checkAgents()
        case "setUpAgents":
            changeAgents(body["ids"] as? [String] ?? [], adding: true)
        case "removeAgent":
            changeAgents([id], adding: false)
        case "copyInstructions":
            copy(instructions)
            toast("Copied. Paste it in your agent's rules or instructions.")
        case "guideDone":
            guideDone = true
            askForNotifications()
        case "testNotification":
            testNotification()
        case "setUpdates":
            UserDefaults.standard.set(!on, forKey: "noUpdateCheck")
            if on { nextUpdateCheck = .distantPast; tick() } else { release = nil }
            push()
        case "checkUpdate":
            lookForUpdate(asked: true)
        case "installUpdate":
            installUpdate()
        case "openRelease":
            if let release { openLink(release.page) }
        case "openUpdateLog":
            NSWorkspace.shared.open(updateLog)
        case "merge":
            merge(key: body["key"] as? String ?? "", head: body["head"] as? String, target: body["target"] as? String ?? "")
        case "refresh":
            refresh()
        case "setInterval":
            edit { $0.settings.intervalSeconds = max(60, body["seconds"] as? Int ?? 120) }
            nextRefresh = Date().addingTimeInterval(Refresher.interval(for: state()))
        case "setNotifications":
            edit { $0.settings.notifications = on }
        case "setLogin":
            do { if on { try SMAppService.mainApp.register() } else { try SMAppService.mainApp.unregister() } }
            catch { toast("macOS refused: \(error.localizedDescription)") }
            push()
        case "openNotificationSettings":
            openLink("x-apple.systempreferences:com.apple.Notifications-Settings.extension")
        case "openTokenPage":
            let host = body["host"] as? String ?? ""
            if service(of: host, in: state()) == .github {
                // On ghe.com and Enterprise Server the page has the same address on the company's own host.
                openLink("https://\(host)/settings/tokens/new?scopes=repo&description=pr2bar")
            } else {
                openLink("https://id.atlassian.com/manage-profile/security/api-tokens")
            }
        case "copyMCP":
            copyMCP(asCommand: body["kind"] as? String == "command")

        case "saveCredential":
            saveCredential(host: body["host"] as? String ?? "", email: body["email"] as? String ?? "", token: body["token"] as? String ?? "")
        case "removeCredential":
            credentials.remove(body["host"] as? String ?? "")
            push()
        default:
            break
        }
    }

    // MARK: Coding agents

    private var instructions: String {
        Bundle.main.url(forResource: "agent-instructions", withExtension: "md").flatMap { try? String(contentsOf: $0, encoding: .utf8) } ?? ""
    }
    private var agentSetup: AgentSetup {
        let home = NSHomeDirectory()
        return AgentSetup(home: home, binary: Bundle.main.executablePath ?? "", instructions: instructions, claude: AgentSetup.claudeRunner(home: home))
    }

    private func checkAgents() {
        let setup = agentSetup
        Task { @MainActor in
            let found = await Task.detached { setup.status() }.value
            // Keep what went wrong last time until the next attempt.
            agents = found.map { new in
                var new = new
                if new.problem == nil, !new.todo.isEmpty { new.problem = agents?.first { $0.id == new.id }?.problem }
                return new
            }
            push()
        }
    }

    private func changeAgents(_ ids: [String], adding: Bool) {
        let ids = ids.filter { !busyAgents.contains($0) }
        guard !ids.isEmpty, !instructions.isEmpty else { return }
        busyAgents.formUnion(ids)
        push()
        let setup = agentSetup
        Task { @MainActor in
            let (problems, found) = await Task.detached { () -> ([String: String], [AgentSetup.Status]) in
                var problems: [String: String] = [:]
                for id in ids {
                    do { if adding { try setup.setUp(id) } else { try setup.remove(id) } }
                    catch let error as ConfigError { problems[id] = error.message }
                    catch { problems[id] = "Couldn't save: \(error.localizedDescription)" }
                }
                return (problems, setup.status())
            }.value
            busyAgents.subtract(ids)
            for id in ids where problems[id] == nil { restartAgents.insert(id) }
            agents = found.map { var s = $0; s.problem = problems[s.id] ?? s.problem; return s }
            push()
        }
    }

    private func testNotification() {
        notifier.requestPermission { [weak self] permission in
            guard let self else { return }
            self.notificationsBlocked = permission == .denied
            self.push()
            if permission == .denied { self.toast("macOS is blocking notifications for pr2bar."); return }
            self.notifier.show([ChangeEvent(key: "pr2bar", url: "", title: "Ready to merge", subtitle: "example-repo #1",
                                            body: "This is a test. Notifications work.")])
        }
    }

    // MARK: Updates

    private var checkForUpdates: Bool { !UserDefaults.standard.bool(forKey: "noUpdateCheck") }
    private var updateLog: URL { store.directory.appendingPathComponent("update.log") }

    private func lookForUpdate(asked: Bool = false) {
        nextUpdateCheck = Date().addingTimeInterval(24 * 3600)
        Task { @MainActor in
            let latest = await Release.latest()
            if latest == nil { nextUpdateCheck = Date().addingTimeInterval(3600) }
            release = latest.flatMap { $0.isNewer(than: version) ? $0 : nil }
            push()
            if asked { toast(latest == nil ? "Couldn't reach GitHub." : release == nil ? "pr2bar is up to date." : "Version \(release!.version) is available.") }
        }
    }

    /// Builds the new version from its source, like the first install. install.sh then replaces and reopens the app.
    private func installUpdate() {
        guard let release, updater == nil else { return }
        guard builtHere, let script = Bundle.main.path(forResource: "get", ofType: "sh") else { return openLink(release.page) }
        _ = FileManager.default.createFile(atPath: updateLog.path, contents: nil)
        guard let log = try? FileHandle(forWritingTo: updateLog) else { return }
        let process = Process()
        process.executableURL = URL(fileURLWithPath: "/bin/bash")
        process.arguments = [script, release.tag]
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = log
        process.standardError = log
        process.terminationHandler = { [weak self] _ in
            Task { @MainActor in self?.updateEnded() }
        }
        updateProblem = nil
        do { try process.run(); updater = process } catch { updateProblem = "The update couldn't start." }
        push()
    }
    /// Only reached when it failed: a finished update has already replaced this app.
    private func updateEnded() {
        updater = nil
        let lines = (try? String(contentsOf: updateLog, encoding: .utf8))?.split(separator: "\n").map(String.init) ?? []
        updateProblem = lines.last.map { "The update didn't finish: " + $0.trimmingCharacters(in: .whitespaces) } ?? "The update didn't finish."
        push()
    }

    /// Brings the coding session of a pull request to the front in T3 Code or Orca.
    private func openSession(key: String) {
        guard let session = state().prs.first(where: { $0.key == key })?.session else { return }
        if let link = session.t3Link, let url = URL(string: link), url.scheme == "t3code" {
            if NSWorkspace.shared.urlForApplication(toOpen: url) != nil, NSWorkspace.shared.open(url) {
                popover.performClose(nil)
            } else {
                run("app.sessionProblem(\(json(key)), \(json("T3 Code isn't installed on this Mac.")))")
            }
            return
        }
        let app = NSWorkspace.shared.urlForApplication(withBundleIdentifier: "com.stablyai.orca")
        let bundled = app?.appendingPathComponent("Contents/Resources/bin/orca").path
        guard let app, let command = [bundled, "/usr/local/bin/orca"].compactMap({ $0 }).first(where: FileManager.default.isExecutableFile) else {
            run("app.sessionProblem(\(json(key)), \(json("Orca isn't installed on this Mac.")))")
            return
        }
        let starting = NSRunningApplication.runningApplications(withBundleIdentifier: "com.stablyai.orca").isEmpty
        toast(starting ? "Starting Orca" : "Opening in Orca")
        if starting { NSWorkspace.shared.openApplication(at: app, configuration: NSWorkspace.OpenConfiguration(), completionHandler: nil) }
        Task { @MainActor in
            let outcome = await Task.detached { Orca(run: Orca.command(at: command)).open(session, starting: starting) }.value
            var problem: String?
            switch outcome {
            case .opened: break
            case .workspaceOnly where session.orcaPane == nil: break   // a chat: its workspace is as close as Orca lets us get
            case .workspaceOnly: problem = "The session's terminal is closed. Its workspace is open in Orca."
            case .notFound: problem = "Orca no longer has this session's workspace."
            case .notRunning: problem = "Orca didn't answer. Open it and try again."
            }
            if outcome == .opened || outcome == .workspaceOnly {
                NSWorkspace.shared.openApplication(at: app, configuration: NSWorkspace.OpenConfiguration(), completionHandler: nil)
            }
            if let problem { run("app.sessionProblem(\(json(key)), \(json(problem)))") }
            if outcome == .notFound || outcome == .notRunning { showPopover() } else { popover.performClose(nil) }
        }
    }

    private func merge(key: String, head: String?, target: String) {
        Task { @MainActor in
            let outcome = (try? await refresher.merge(key: key, head: head, target: target)) ?? .stopped("Couldn't save the list")
            var problem: String?
            var needsScope = false
            switch outcome {
            case .merged: toast("Merged into \(target)")
            case .accepted:
                toast("\(state().prs.first { $0.key == key }?.service.name ?? "The server") accepted the merge")
                nextRefresh = Date().addingTimeInterval(10)
            case .stopped(let reason): problem = reason
            case .needsScope(let reason): problem = reason; needsScope = true
            }
            listChanged()
            run("app.mergeResult(\(json(key)), \(json(problem)), \(needsScope))")
        }
    }

    private func removed(_ gone: Removed?) {
        guard let gone, !gone.isEmpty else { return }
        undo = gone
        toast("Removed " + plural(gone.prs.count, "pull request"), undo: true)
    }

    private func openLink(_ string: String) {
        if let url = URL(string: string) { NSWorkspace.shared.open(url) }
    }

    private func copy(_ text: String) {
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(text, forType: .string)
    }

    private func copyMCP(asCommand: Bool) {
        let path = Bundle.main.executablePath ?? ""
        if asCommand {
            copy("claude mcp add --scope user pr2bar -- \"\(path)\" --mcp")
            toast("Copied. Paste it in Terminal.")
        } else {
            let config = ["mcpServers": ["pr2bar": ["command": path, "args": ["--mcp"]] as [String: Any]]]
            let data = try? JSONSerialization.data(withJSONObject: config, options: [.prettyPrinted, .sortedKeys, .withoutEscapingSlashes])
            copy(data.flatMap { String(data: $0, encoding: .utf8) } ?? "")
            toast("Copied. Paste it in your tool's MCP settings.")
        }
    }

    private func saveCredential(host: String, email: String, token: String) {
        guard !host.isEmpty, !token.isEmpty else { return }
        let credential = Credential(email: email, token: token)
        let link = state().prs.first { $0.host == host }.flatMap { PRLink.find(in: $0.url).first }
        let service = self.service(of: host, in: state())
        Task { @MainActor in
            var problem = await client.verify(service, host: host, contextPath: link?.contextPath ?? "", credential: credential)?.message(service)
            if problem == nil, !credentials.save(credential, for: host) { problem = "The Keychain refused to save the token" }
            run("app.credentialResult(\(json(host)), \(json(problem)))")
            if problem == nil {
                if service == .github { credentials.githubHosts.insert(host) }
                edit { s in for i in s.prs.indices where s.prs[i].host == host { s.prs[i].error = nil } }
                refresh()
            }
        }
    }
}
#endif
