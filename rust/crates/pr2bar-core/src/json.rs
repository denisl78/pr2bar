//! Forgiving reads of JSON whose exact shape varies between services and versions.
//! Indexing a `serde_json::Value` already gives `Null` for anything missing.

use serde_json::Value;

/// The items of a list, or none.
pub fn arr(v: &Value) -> &[Value] {
    v.as_array().map(Vec::as_slice).unwrap_or(&[])
}

pub fn int(v: &Value) -> Option<i64> {
    v.as_i64().or_else(|| v.as_f64().map(|f| f as i64))
}

pub fn exists(v: &Value) -> bool {
    !v.is_null()
}

/// The count inside a value that may be 2, "2", [..] or {"count": 2}.
pub fn count(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(_) | Value::Null => None,
        Value::Number(_) => int(v),
        Value::String(s) => s.trim().parse().ok(),
        Value::Array(a) => Some(a.len() as i64),
        Value::Object(o) => {
            for key in ["count", "value", "minimum", "maximum", "number"] {
                if let Some(n) = o.get(key).and_then(count) {
                    return Some(n);
                }
            }
            let numbers: Vec<i64> = o.values().filter_map(count).collect();
            (numbers.len() == 1).then(|| numbers[0])
        }
    }
}

pub fn plural(n: impl Into<i64>, one: &str) -> String {
    let n = n.into();
    format!("{n} {one}{}", if n == 1 { "" } else { "s" })
}

pub fn names(list: &[String]) -> String {
    if list.len() <= 2 { list.join(" and ") } else { format!("{} and {} others", list[0], list.len() - 1) }
}
