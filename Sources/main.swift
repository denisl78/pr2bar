import Foundation

// `pr2bar --mcp` is the MCP server; without arguments it is the menu bar app.
do {
    #if canImport(AppKit)
    if !CommandLine.arguments.contains("--mcp") { MainActor.assumeIsolated { MenuBarApp.retireOldApp() } }
    #endif
    let store = try Store()
    if CommandLine.arguments.contains("--mcp") {
        MCPServer(store: store).run()
        exit(0)
    }
    #if canImport(AppKit)
    MainActor.assumeIsolated { MenuBarApp.start(store: store) }
    #endif
} catch {
    FileHandle.standardError.write(Data("pr2bar could not open its data folder: \(error.localizedDescription)\n".utf8))
    exit(1)
}
