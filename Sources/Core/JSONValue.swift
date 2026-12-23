import Foundation

/// Forgiving access to JSON whose exact shape may vary between services and versions.
struct JSONValue {
    let raw: Any?
    init(_ raw: Any?) { self.raw = raw is NSNull ? nil : raw }
    init(data: Data) { self.init(try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])) }

    subscript(_ key: String) -> JSONValue { JSONValue((raw as? [String: Any])?[key]) }
    var exists: Bool { raw != nil }
    var string: String? { raw as? String }
    var int: Int? { (raw as? NSNumber)?.intValue ?? (raw as? Int) }
    var bool: Bool? { (raw as? NSNumber)?.boolValue ?? (raw as? Bool) }
    var array: [JSONValue] { (raw as? [Any])?.map { JSONValue($0) } ?? [] }

    /// The count inside a value that may be 2, "2", [..] or {"count": 2}.
    var count: Int? {
        if raw is Bool, !(raw is NSNumber) { return nil }
        if let n = int { return n }
        if let s = string { return Int(s) }
        if raw is [Any] { return array.count }
        if let d = raw as? [String: Any] {
            for key in ["count", "value", "minimum", "maximum", "number"] {
                if let n = JSONValue(d[key]).count { return n }
            }
            let numbers = d.values.compactMap { JSONValue($0).count }
            return numbers.count == 1 ? numbers[0] : nil
        }
        return nil
    }
}

func plural(_ n: Int, _ one: String, _ many: String? = nil) -> String {
    "\(n) \(n == 1 ? one : (many ?? one + "s"))"
}

func names(_ list: [String]) -> String {
    list.count <= 2 ? list.joined(separator: " and ") : "\(list[0]) and \(list.count - 1) others"
}
