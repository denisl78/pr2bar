import Foundation
#if canImport(Glibc)
import Glibc
#elseif canImport(Darwin)
import Darwin
#endif

/// The list on disk, shared by the menu bar app and the MCP server.
/// Every edit happens under a file lock, so the two never overwrite each other.
/// It never contains tokens: those stay in the macOS Keychain.
final class Store {
    let directory: URL
    private var file: URL { directory.appendingPathComponent("prs.json") }
    private var lockPath: String { directory.appendingPathComponent(".lock").path }
    private var runningPath: String { directory.appendingPathComponent(".running").path }
    private var runningFD: Int32 = -1

    init(directory: URL? = nil) throws {
        if let directory { self.directory = directory }
        else if let path = ProcessInfo.processInfo.environment["PR2BAR_HOME"] { self.directory = URL(fileURLWithPath: path) }
        else {
            self.directory = Self.locate(in: FileManager.default.urls(for: .applicationSupportDirectory, in: .userDomainMask)[0])
        }
        try FileManager.default.createDirectory(at: self.directory, withIntermediateDirectories: true)
    }

    /// Before version 1.3 the app was called PR Tracker. Its folder is taken over the first time,
    /// unless the old app is still running: then both use the old folder until it quits.
    static func locate(in base: URL) -> URL {
        let new = base.appendingPathComponent("pr2bar"), old = base.appendingPathComponent("PR Tracker")
        let files = FileManager.default
        guard !files.fileExists(atPath: new.path), files.fileExists(atPath: old.path) else { return new }
        if isHeld(old.appendingPathComponent(".running").path) { return old }
        do { try files.moveItem(at: old, to: new) } catch { return files.fileExists(atPath: new.path) ? new : old }
        return new
    }

    private func load() throws -> AppState {
        guard FileManager.default.fileExists(atPath: file.path) else { return AppState() }
        let decoder = JSONDecoder()
        decoder.dateDecodingStrategy = .secondsSince1970
        return try decoder.decode(AppState.self, from: Data(contentsOf: file))
    }

    private func locked<T>(_ body: () throws -> T) throws -> T {
        let fd = open(lockPath, O_CREAT | O_RDWR, 0o600)
        guard fd >= 0 else { throw CocoaError(.fileWriteUnknown) }
        defer { close(fd) }
        while flock(fd, LOCK_EX) != 0 { if errno != EINTR { throw CocoaError(.fileWriteUnknown) } }
        defer { flock(fd, LOCK_UN) }
        return try body()
    }

    func read() throws -> AppState { try locked { try load() } }

    /// Read, change and save as one step.
    @discardableResult
    func edit<T>(_ change: (inout AppState) throws -> T) throws -> T {
        try locked {
            var state = try load()
            let result = try change(&state)
            let encoder = JSONEncoder()
            encoder.dateEncodingStrategy = .secondsSince1970
            encoder.outputFormatting = [.prettyPrinted, .sortedKeys]
            try encoder.encode(state).write(to: file, options: .atomic)
            return result
        }
    }

    /// Held for as long as the app runs. Returns false if another copy already holds it.
    func claimRunning() -> Bool {
        let fd = open(runningPath, O_CREAT | O_RDWR | O_CLOEXEC, 0o600)
        guard fd >= 0 else { return true }
        if flock(fd, LOCK_EX | LOCK_NB) != 0 { close(fd); return false }
        runningFD = fd
        return true
    }

    var appIsRunning: Bool { Self.isHeld(runningPath) }

    private static func isHeld(_ path: String) -> Bool {
        let fd = open(path, O_RDWR)
        guard fd >= 0 else { return false }
        defer { close(fd) }
        if flock(fd, LOCK_EX | LOCK_NB) == 0 { flock(fd, LOCK_UN); return false }
        return true
    }
}
