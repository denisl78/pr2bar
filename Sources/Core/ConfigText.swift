import Foundation

struct ConfigError: Error { var message = "isn't in a form pr2bar can edit" }

/// Edits JSON as text, so comments, order and spacing in other tools' settings stay as they are.
/// Also reads JSON with comments and trailing commas, which VS Code and others allow.
struct JSONText {
    private(set) var bytes: [UInt8]
    var text: String { String(decoding: bytes, as: UTF8.self) }

    init(_ text: String) throws {
        bytes = Array((text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "{}\n" : text).utf8)
        if bytes.starts(with: [0xEF, 0xBB, 0xBF]) { bytes.removeFirst(3) }
        let root = skip(0)
        guard root < bytes.count, bytes[root] == UInt8(ascii: "{") else { throw ConfigError() }
        guard skip(try end(ofValueAt: root)) == bytes.count else { throw ConfigError() }
    }

    static func quote(_ s: String) -> String {
        let data = try? JSONSerialization.data(withJSONObject: [s], options: [.withoutEscapingSlashes])
        return String(decoding: (data ?? Data("[\"\"]".utf8)).dropFirst().dropLast(), as: UTF8.self)
    }

    // MARK: Reading

    /// The value at a path of keys, as text.
    func raw(_ path: [String]) throws -> String? {
        try locate(path).map { String(decoding: bytes[$0], as: UTF8.self) }
    }
    func string(_ path: [String]) throws -> String? {
        try raw(path).flatMap { JSONValue(data: Data($0.utf8)).string }
    }
    func strings(_ path: [String]) throws -> [String] {
        guard let range = try locate(path) else { return [] }
        return try items(at: range.lowerBound).compactMap(\.key)
    }

    // MARK: Changing

    mutating func set(_ path: [String], to value: String) throws {
        var object = skip(0)
        for (depth, key) in path.enumerated() {
            guard bytes[object] == UInt8(ascii: "{") else { throw ConfigError() }
            if let member = try items(at: object).last(where: { $0.key == key }) {
                if depth == path.count - 1 { bytes.replaceSubrange(member.value, with: Array(value.utf8)) }
                object = member.value.lowerBound
            } else {
                let nested = path[(depth + 1)...].reversed().reduce(value) { "{\(Self.quote($1)): \($0)}" }
                try insert("\(Self.quote(key)): \(nested)", into: object)
                return
            }
        }
    }

    mutating func remove(_ path: [String]) throws {
        guard let key = path.last, let parent = try locate(Array(path.dropLast())) else { return }
        try removeItems(at: parent.lowerBound) { $0.key == key }
    }

    /// Adds the strings that a list doesn't have yet.
    mutating func add(_ strings: [String], to path: [String]) throws {
        guard try locate(path) != nil else {
            return try set(path, to: "[" + strings.map(Self.quote).joined(separator: ", ") + "]")
        }
        for s in strings where try !self.strings(path).contains(s) {
            guard let list = try locate(path), bytes[list.lowerBound] == UInt8(ascii: "[") else { throw ConfigError() }
            try insert(Self.quote(s), into: list.lowerBound)
        }
    }

    mutating func remove(_ strings: [String], from path: [String]) throws {
        guard let list = try locate(path), bytes[list.lowerBound] == UInt8(ascii: "[") else { return }
        try removeItems(at: list.lowerBound) { $0.key.map(strings.contains) ?? false }
    }

    // MARK: Finding things

    private struct Item { var key: String?; var start: Int; var value: Range<Int> }

    private func locate(_ path: [String]) throws -> Range<Int>? {
        let root = skip(0)
        var range = root..<(try end(ofValueAt: root))
        for key in path {
            guard bytes[range.lowerBound] == UInt8(ascii: "{") else { throw ConfigError() }
            guard let member = try items(at: range.lowerBound).last(where: { $0.key == key }) else { return nil }
            range = member.value
        }
        return range
    }

    private func decode(_ range: Range<Int>) -> String? { JSONValue(data: Data(bytes[range])).string }

    /// Past spaces and comments.
    private func skip(_ from: Int) -> Int {
        var i = from
        while i < bytes.count {
            if [32, 9, 10, 13].contains(bytes[i]) { i += 1; continue }
            guard bytes[i] == UInt8(ascii: "/"), i + 1 < bytes.count else { return i }
            if bytes[i + 1] == UInt8(ascii: "/") {
                while i < bytes.count, bytes[i] != 10 { i += 1 }
            } else if bytes[i + 1] == UInt8(ascii: "*") {
                i += 2
                while i + 1 < bytes.count, !(bytes[i] == UInt8(ascii: "*") && bytes[i + 1] == UInt8(ascii: "/")) { i += 1 }
                i = min(i + 2, bytes.count)
            } else { return i }
        }
        return i
    }

    private func end(ofStringAt start: Int) throws -> Int {
        guard start < bytes.count, bytes[start] == UInt8(ascii: "\"") else { throw ConfigError() }
        var i = start + 1
        while i < bytes.count {
            if bytes[i] == UInt8(ascii: "\\") { i += 2; continue }
            if bytes[i] == UInt8(ascii: "\"") { return i + 1 }
            if bytes[i] == 10 { break }
            i += 1
        }
        throw ConfigError()
    }

    private func end(ofValueAt start: Int) throws -> Int {
        guard start < bytes.count else { throw ConfigError() }
        switch bytes[start] {
        case UInt8(ascii: "\""): return try end(ofStringAt: start)
        case UInt8(ascii: "{"), UInt8(ascii: "["): return try container(at: start).end
        default:
            var i = start
            while i < bytes.count, (bytes[i] >= 48 && bytes[i] <= 57) || (bytes[i] | 32 >= 97 && bytes[i] | 32 <= 122)
                || [UInt8(ascii: "-"), UInt8(ascii: "+"), UInt8(ascii: ".")].contains(bytes[i]) { i += 1 }
            guard i > start, JSONValue(data: Data(bytes[start..<i])).exists || bytes[start..<i].elementsEqual("null".utf8) else { throw ConfigError() }
            return i
        }
    }

    private func items(at start: Int) throws -> [Item] { try container(at: start).items }

    private func container(at start: Int) throws -> (items: [Item], end: Int) {
        let isObject = bytes[start] == UInt8(ascii: "{")
        guard isObject || bytes[start] == UInt8(ascii: "[") else { throw ConfigError() }
        let close = isObject ? UInt8(ascii: "}") : UInt8(ascii: "]")
        var found: [Item] = [], i = skip(start + 1)
        while i < bytes.count, bytes[i] != close {
            let first = i
            var key: String?
            if isObject {
                let keyEnd = try end(ofStringAt: i)
                key = decode(i..<keyEnd)
                i = skip(keyEnd)
                guard i < bytes.count, bytes[i] == UInt8(ascii: ":") else { throw ConfigError() }
                i = skip(i + 1)
            }
            let valueEnd = try end(ofValueAt: i)
            if !isObject { key = decode(i..<valueEnd) }   // a list's strings can be looked up by their text
            found.append(Item(key: key, start: first, value: i..<valueEnd))
            i = skip(valueEnd)
            guard i < bytes.count else { throw ConfigError() }
            if bytes[i] == UInt8(ascii: ",") { i = skip(i + 1) } else if bytes[i] != close { throw ConfigError() }
        }
        guard i < bytes.count else { throw ConfigError() }
        return (found, i + 1)
    }

    // MARK: Placing things

    /// The spaces before the first text on the line that holds this position.
    private func indent(at position: Int) -> [UInt8] {
        var line = position
        while line > 0, bytes[line - 1] != 10 { line -= 1 }
        return Array(bytes[line...].prefix { $0 == 32 || $0 == 9 })
    }

    private mutating func insert(_ item: String, into start: Int) throws {
        let (items, end) = try container(at: start)
        if let last = items.last, let first = items.first {
            let ownLines = bytes[start..<first.start].contains(10)
            let separator: [UInt8] = ownLines ? [44, 10] + indent(at: first.start) : [44, 32]
            bytes.insert(contentsOf: separator + Array(item.utf8), at: last.value.upperBound)
        } else {
            let outer = indent(at: start), inside = (start + 1)..<(end - 1)
            let blank = bytes[inside].allSatisfy { [32, 9, 10, 13].contains($0) }
            let line = [10] + outer + [32, 32] + Array(item.utf8)
            if blank { bytes.replaceSubrange(inside, with: line + [10] + outer) }
            else { bytes.insert(contentsOf: line, at: start + 1) }   // keeps a comment that is in there
        }
    }

    private mutating func removeItems(at start: Int, where unwanted: (Item) -> Bool) throws {
        while true {
            let (items, end) = try container(at: start)
            guard let i = items.firstIndex(where: unwanted) else { return }
            if i + 1 < items.count {
                bytes.removeSubrange(items[i].start..<items[i + 1].start)
            } else if i > 0 {
                bytes.removeSubrange(items[i - 1].value.upperBound..<items[i].value.upperBound)
            } else {
                var stop = items[i].value.upperBound
                let next = skip(stop)
                if next < end - 1, bytes[next] == 44 { stop = next + 1 }
                bytes.removeSubrange(items[i].start..<stop)
                let inside = (start + 1)..<(try container(at: start).end - 1)
                if bytes[inside].allSatisfy({ [32, 9, 10, 13].contains($0) }) { bytes.removeSubrange(inside) }
            }
        }
    }
}

/// Edits one `[mcp_servers.<name>]` table in Codex's TOML settings and leaves the rest alone.
struct CodexText {
    private(set) var lines: [String]
    private let name: String
    var text: String { lines.joined(separator: "\n") }

    init(_ text: String, server name: String) throws {
        self.name = name
        lines = text.components(separatedBy: "\n")
        // An inline list of servers can't be combined with a table.
        if lines.contains(where: { $0.range(of: #"^\s*mcp_servers\s*="#, options: .regularExpression) != nil }) { throw ConfigError() }
    }

    private func isHeader(_ line: String) -> Bool { line.range(of: #"^\s*\["#, options: .regularExpression) != nil }
    private func belongs(_ line: String) -> Bool {
        line.range(of: #"^\s*\[\s*mcp_servers\s*\.\s*["']?"# + NSRegularExpression.escapedPattern(for: name) + #"["']?\s*[.\]]"#,
                   options: .regularExpression) != nil
    }
    private var table: Range<Int>? {
        guard let start = lines.firstIndex(where: belongs) else { return nil }
        let end = lines[(start + 1)...].firstIndex { isHeader($0) && !belongs($0) } ?? lines.count
        return start..<end
    }
    private func commandLine(in table: Range<Int>) -> Int? {
        lines[table].firstIndex { $0.range(of: #"^\s*command\s*="#, options: .regularExpression) != nil }
    }

    static func quote(_ s: String) -> String {
        "\"" + s.replacingOccurrences(of: "\\", with: "\\\\").replacingOccurrences(of: "\"", with: "\\\"") + "\""
    }

    func hasServer(command: String) -> Bool {
        guard let table, let line = commandLine(in: table) else { return false }
        return lines[line].contains(Self.quote(command)) || lines[line].contains("'\(command)'")
    }

    mutating func setServer(command: String, extra: [String]) {
        if let table {
            let line = "command = " + Self.quote(command)
            if let i = commandLine(in: table) { lines[i] = line } else { lines.insert(line, at: table.lowerBound + 1) }
            return
        }
        while lines.last?.trimmingCharacters(in: .whitespaces).isEmpty == true { lines.removeLast() }
        if !lines.isEmpty { lines.append("") }
        lines += ["[mcp_servers.\(name)]", "command = " + Self.quote(command)] + extra + [""]
    }

    mutating func removeServer() {
        while let table {
            lines.removeSubrange(table)
            // Take the blank line that came before it too, when it was the last thing in the file.
            while table.lowerBound >= lines.count, lines.count > 1, lines.last == "", lines[lines.count - 2] == "" { lines.removeLast() }
            if table.lowerBound >= lines.count, lines.last != "", !lines.isEmpty { lines.append("") }
        }
    }
}

/// A marked block of text in a Markdown file that belongs to pr2bar.
struct MarkedBlock {
    static let start = "<!-- pr2bar:start -->", end = "<!-- pr2bar:end -->"
    enum State { case missing, current, outdated, ownWords }

    static func range(in text: String) -> Range<String.Index>? {
        guard let a = text.range(of: start), let b = text.range(of: end, range: a.upperBound..<text.endIndex) else { return nil }
        return a.lowerBound..<b.upperBound
    }
    private static func block(_ body: String) -> String {
        "\(start)\n\(body.trimmingCharacters(in: .whitespacesAndNewlines))\n\(end)"
    }

    /// `ownWords`: the person wrote about pr2bar themselves, so theirs is left alone.
    static func state(in text: String, body: String) -> State {
        if let range = range(in: text) { return text[range] == block(body) ? .current : .outdated }
        return text.contains("pr2bar") ? .ownWords : .missing
    }
    static func adding(_ body: String, to text: String) -> String {
        if let range = range(in: text) { return text.replacingCharacters(in: range, with: block(body)) }
        let before = text.trimmingCharacters(in: .newlines)
        return (before.isEmpty ? "" : before + "\n\n") + block(body) + "\n"
    }
    static func removing(from text: String) -> String {
        guard let range = range(in: text) else { return text }
        let before = text[..<range.lowerBound].trimmingCharacters(in: .newlines)
        let after = text[range.upperBound...].trimmingCharacters(in: .newlines)
        return [before, after].filter { !$0.isEmpty }.joined(separator: "\n\n") + (before.isEmpty && after.isEmpty ? "" : "\n")
    }
}
