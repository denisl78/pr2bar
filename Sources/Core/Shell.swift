import Foundation

enum Shell {
    /// Runs a program and returns its exit code and output. Nil if it couldn't start or was stopped for taking too long.
    static func run(_ path: String, _ arguments: [String], environment: [String: String]? = nil,
                    timeout: TimeInterval = 15) -> (status: Int32, output: Data)? {
        let process = Process(), output = Pipe()
        process.executableURL = URL(fileURLWithPath: path)
        process.arguments = arguments
        if let environment { process.environment = environment }
        process.standardInput = FileHandle.nullDevice
        process.standardOutput = output
        process.standardError = FileHandle.nullDevice
        do { try process.run() } catch { return nil }
        let stop = DispatchWorkItem { process.terminate() }
        DispatchQueue.global().asyncAfter(deadline: .now() + timeout, execute: stop)
        let data = output.fileHandleForReading.readDataToEndOfFile()
        process.waitUntilExit()
        stop.cancel()
        return process.terminationReason == .exit ? (process.terminationStatus, data) : nil
    }
}
