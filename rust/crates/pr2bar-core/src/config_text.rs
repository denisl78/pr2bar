//! Edits other tools' settings as text, so that everything pr2bar didn't add stays exactly as it was:
//! comments, order and spacing.

use regex::Regex;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub message: String,
}

impl Default for ConfigError {
    fn default() -> Self {
        ConfigError { message: "isn't in a form pr2bar can edit".into() }
    }
}

type Result<T> = std::result::Result<T, ConfigError>;

fn bad<T>() -> Result<T> {
    Err(ConfigError::default())
}

const SPACE: [u8; 4] = [b' ', b'\t', b'\n', b'\r'];

/// Edits JSON as text. Also reads JSON with comments and trailing commas, which VS Code and others allow.
#[derive(Debug, Clone)]
pub struct JsonText {
    bytes: Vec<u8>,
}

struct Item {
    key: Option<String>,
    start: usize,
    value: std::ops::Range<usize>,
}

impl JsonText {
    pub fn new(text: &str) -> Result<JsonText> {
        let text = if text.trim().is_empty() { "{}\n" } else { text };
        let mut bytes = text.as_bytes().to_vec();
        if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            bytes.drain(..3);
        }
        let json = JsonText { bytes };
        let root = json.skip(0);
        if root >= json.bytes.len() || json.bytes[root] != b'{' {
            return bad();
        }
        if json.skip(json.end_of_value(root)?) != json.bytes.len() {
            return bad();
        }
        Ok(json)
    }

    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.bytes).into_owned()
    }

    pub fn quote(s: &str) -> String {
        serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
    }

    // Reading

    /// The value at a path of keys, as text.
    pub fn raw(&self, path: &[&str]) -> Result<Option<String>> {
        Ok(self.locate(path)?.map(|r| String::from_utf8_lossy(&self.bytes[r]).into_owned()))
    }

    pub fn string(&self, path: &[&str]) -> Result<Option<String>> {
        Ok(self.raw(path)?.and_then(|raw| serde_json::from_str::<String>(&raw).ok()))
    }

    /// An object's keys, or a list's strings.
    pub fn strings(&self, path: &[&str]) -> Result<Vec<String>> {
        let Some(range) = self.locate(path)? else { return Ok(vec![]) };
        Ok(self.items(range.start)?.into_iter().filter_map(|i| i.key).collect())
    }

    // Changing

    pub fn set(&mut self, path: &[&str], value: &str) -> Result<()> {
        let mut object = self.skip(0);
        for (depth, key) in path.iter().enumerate() {
            if self.bytes[object] != b'{' {
                return bad();
            }
            if let Some(member) = self.items(object)?.into_iter().rev().find(|i| i.key.as_deref() == Some(key)) {
                if depth == path.len() - 1 {
                    self.bytes.splice(member.value.clone(), value.bytes());
                }
                object = member.value.start;
            } else {
                let nested = path[depth + 1..].iter().rev().fold(value.to_string(), |inner, k| format!("{{{}: {inner}}}", Self::quote(k)));
                return self.insert(&format!("{}: {nested}", Self::quote(key)), object);
            }
        }
        Ok(())
    }

    pub fn remove(&mut self, path: &[&str]) -> Result<()> {
        let Some((key, parent_path)) = path.split_last() else { return Ok(()) };
        let Some(parent) = self.locate(parent_path)? else { return Ok(()) };
        self.remove_items(parent.start, |i| i.key.as_deref() == Some(key))
    }

    /// Adds the strings that a list doesn't have yet.
    pub fn add_strings(&mut self, strings: &[&str], path: &[&str]) -> Result<()> {
        if self.locate(path)?.is_none() {
            let list = strings.iter().map(|s| Self::quote(s)).collect::<Vec<_>>().join(", ");
            return self.set(path, &format!("[{list}]"));
        }
        for s in strings {
            if self.strings(path)?.iter().any(|have| have == s) {
                continue;
            }
            let Some(list) = self.locate(path)? else { return bad() };
            if self.bytes[list.start] != b'[' {
                return bad();
            }
            self.insert(&Self::quote(s), list.start)?;
        }
        Ok(())
    }

    pub fn remove_strings(&mut self, strings: &[&str], path: &[&str]) -> Result<()> {
        let Some(list) = self.locate(path)? else { return Ok(()) };
        if self.bytes[list.start] != b'[' {
            return Ok(());
        }
        self.remove_items(list.start, |i| i.key.as_deref().is_some_and(|k| strings.contains(&k)))
    }

    // Finding things

    fn locate(&self, path: &[&str]) -> Result<Option<std::ops::Range<usize>>> {
        let root = self.skip(0);
        let mut range = root..self.end_of_value(root)?;
        for key in path {
            if self.bytes[range.start] != b'{' {
                return bad();
            }
            let Some(member) = self.items(range.start)?.into_iter().rev().find(|i| i.key.as_deref() == Some(key)) else {
                return Ok(None);
            };
            range = member.value;
        }
        Ok(Some(range))
    }

    fn decode(&self, range: std::ops::Range<usize>) -> Option<String> {
        serde_json::from_slice::<String>(&self.bytes[range]).ok()
    }

    /// Past spaces and comments.
    fn skip(&self, from: usize) -> usize {
        let b = &self.bytes;
        let mut i = from;
        while i < b.len() {
            if SPACE.contains(&b[i]) {
                i += 1;
                continue;
            }
            if b[i] != b'/' || i + 1 >= b.len() {
                return i;
            }
            if b[i + 1] == b'/' {
                while i < b.len() && b[i] != b'\n' {
                    i += 1;
                }
            } else if b[i + 1] == b'*' {
                i += 2;
                while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                    i += 1;
                }
                i = (i + 2).min(b.len());
            } else {
                return i;
            }
        }
        i
    }

    fn end_of_string(&self, start: usize) -> Result<usize> {
        let b = &self.bytes;
        if start >= b.len() || b[start] != b'"' {
            return bad();
        }
        let mut i = start + 1;
        while i < b.len() {
            match b[i] {
                b'\\' => i += 2,
                b'"' => return Ok(i + 1),
                b'\n' => break,
                _ => i += 1,
            }
        }
        bad()
    }

    fn end_of_value(&self, start: usize) -> Result<usize> {
        let b = &self.bytes;
        if start >= b.len() {
            return bad();
        }
        match b[start] {
            b'"' => self.end_of_string(start),
            b'{' | b'[' => Ok(self.container(start)?.1),
            _ => {
                let mut i = start;
                while i < b.len() && (b[i].is_ascii_alphanumeric() || [b'-', b'+', b'.'].contains(&b[i])) {
                    i += 1;
                }
                if i > start && serde_json::from_slice::<serde_json::Value>(&b[start..i]).is_ok() { Ok(i) } else { bad() }
            }
        }
    }

    fn items(&self, start: usize) -> Result<Vec<Item>> {
        Ok(self.container(start)?.0)
    }

    /// The items of the object or list at `start`, and where it ends.
    fn container(&self, start: usize) -> Result<(Vec<Item>, usize)> {
        let b = &self.bytes;
        let is_object = b[start] == b'{';
        if !is_object && b[start] != b'[' {
            return bad();
        }
        let close = if is_object { b'}' } else { b']' };
        let mut found = vec![];
        let mut i = self.skip(start + 1);
        while i < b.len() && b[i] != close {
            let first = i;
            let mut key = None;
            if is_object {
                let key_end = self.end_of_string(i)?;
                key = self.decode(i..key_end);
                i = self.skip(key_end);
                if i >= b.len() || b[i] != b':' {
                    return bad();
                }
                i = self.skip(i + 1);
            }
            let value_end = self.end_of_value(i)?;
            if !is_object {
                key = self.decode(i..value_end); // a list's strings can be looked up by their text
            }
            found.push(Item { key, start: first, value: i..value_end });
            i = self.skip(value_end);
            if i >= b.len() {
                return bad();
            }
            if b[i] == b',' {
                i = self.skip(i + 1);
            } else if b[i] != close {
                return bad();
            }
        }
        if i >= b.len() {
            return bad();
        }
        Ok((found, i + 1))
    }

    // Placing things

    /// The spaces before the first text on the line that holds this position.
    fn indent(&self, position: usize) -> Vec<u8> {
        let mut line = position;
        while line > 0 && self.bytes[line - 1] != b'\n' {
            line -= 1;
        }
        self.bytes[line..].iter().take_while(|c| **c == b' ' || **c == b'\t').copied().collect()
    }

    fn insert(&mut self, item: &str, start: usize) -> Result<()> {
        let (items, end) = self.container(start)?;
        if let (Some(first), Some(last)) = (items.first(), items.last()) {
            let own_lines = self.bytes[start..first.start].contains(&b'\n');
            let mut add: Vec<u8> = if own_lines { [vec![b',', b'\n'], self.indent(first.start)].concat() } else { vec![b',', b' '] };
            add.extend(item.bytes());
            let at = last.value.end;
            self.bytes.splice(at..at, add);
        } else {
            let outer = self.indent(start);
            let inside = start + 1..end - 1;
            let blank = self.bytes[inside.clone()].iter().all(|c| SPACE.contains(c));
            let line: Vec<u8> = [vec![b'\n'], outer.clone(), vec![b' ', b' '], item.bytes().collect()].concat();
            if blank {
                self.bytes.splice(inside, [line, vec![b'\n'], outer].concat());
            } else {
                self.bytes.splice(start + 1..start + 1, line); // keeps a comment that is in there
            }
        }
        Ok(())
    }

    fn remove_items(&mut self, start: usize, unwanted: impl Fn(&Item) -> bool) -> Result<()> {
        loop {
            let (items, end) = self.container(start)?;
            let Some(i) = items.iter().position(&unwanted) else { return Ok(()) };
            if i + 1 < items.len() {
                self.bytes.drain(items[i].start..items[i + 1].start);
            } else if i > 0 {
                self.bytes.drain(items[i - 1].value.end..items[i].value.end);
            } else {
                let mut stop = items[i].value.end;
                let next = self.skip(stop);
                if next < end - 1 && self.bytes[next] == b',' {
                    stop = next + 1;
                }
                self.bytes.drain(items[i].start..stop);
                let inside = start + 1..self.container(start)?.1 - 1;
                if self.bytes[inside.clone()].iter().all(|c| SPACE.contains(c)) {
                    self.bytes.drain(inside);
                }
            }
        }
    }
}

/// Edits one `[mcp_servers.<name>]` table in Codex's TOML settings and leaves the rest alone.
#[derive(Debug, Clone)]
pub struct CodexText {
    lines: Vec<String>,
    belongs: Regex,
    name: String,
}

impl CodexText {
    pub fn new(text: &str, name: &str) -> Result<CodexText> {
        let lines: Vec<String> = text.split('\n').map(str::to_string).collect();
        // An inline list of servers can't be combined with a table.
        let inline = Regex::new(r"^\s*mcp_servers\s*=").unwrap();
        if lines.iter().any(|l| inline.is_match(l)) {
            return bad();
        }
        let belongs = Regex::new(&format!(r#"^\s*\[\s*mcp_servers\s*\.\s*["']?{}["']?\s*[.\]]"#, regex::escape(name))).unwrap();
        Ok(CodexText { lines, belongs, name: name.into() })
    }

    pub fn text(&self) -> String {
        self.lines.join("\n")
    }

    fn is_header(line: &str) -> bool {
        line.trim_start().starts_with('[')
    }

    fn table(&self) -> Option<std::ops::Range<usize>> {
        let start = self.lines.iter().position(|l| self.belongs.is_match(l))?;
        let end = (start + 1..self.lines.len())
            .find(|&i| Self::is_header(&self.lines[i]) && !self.belongs.is_match(&self.lines[i]))
            .unwrap_or(self.lines.len());
        Some(start..end)
    }

    fn command_line(&self, table: std::ops::Range<usize>) -> Option<usize> {
        let command = Regex::new(r"^\s*command\s*=").unwrap();
        table.into_iter().find(|&i| command.is_match(&self.lines[i]))
    }

    pub fn quote(s: &str) -> String {
        format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
    }

    pub fn has_server(&self, command: &str) -> bool {
        let Some(line) = self.table().and_then(|t| self.command_line(t)) else { return false };
        self.lines[line].contains(&Self::quote(command)) || self.lines[line].contains(&format!("'{command}'"))
    }

    pub fn set_server(&mut self, command: &str, extra: &[&str]) {
        if let Some(table) = self.table() {
            let line = format!("command = {}", Self::quote(command));
            match self.command_line(table.clone()) {
                Some(i) => self.lines[i] = line,
                None => self.lines.insert(table.start + 1, line),
            }
            return;
        }
        while self.lines.last().is_some_and(|l| l.trim().is_empty()) {
            self.lines.pop();
        }
        if !self.lines.is_empty() {
            self.lines.push(String::new());
        }
        self.lines.push(format!("[mcp_servers.{}]", self.name));
        self.lines.push(format!("command = {}", Self::quote(command)));
        self.lines.extend(extra.iter().map(|s| s.to_string()));
        self.lines.push(String::new());
    }

    pub fn remove_server(&mut self) {
        while let Some(table) = self.table() {
            self.lines.drain(table.clone());
            // Take the blank line that came before it too, when it was the last thing in the file.
            while table.start >= self.lines.len()
                && self.lines.len() > 1
                && self.lines.last().is_some_and(|l| l.is_empty())
                && self.lines[self.lines.len() - 2].is_empty()
            {
                self.lines.pop();
            }
            if table.start >= self.lines.len() && !self.lines.is_empty() && self.lines.last().is_some_and(|l| !l.is_empty()) {
                self.lines.push(String::new());
            }
        }
    }
}

/// A marked block of text in a Markdown file that belongs to pr2bar.
pub mod marked_block {
    pub const START: &str = "<!-- pr2bar:start -->";
    pub const END: &str = "<!-- pr2bar:end -->";

    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum State {
        Missing,
        Current,
        Outdated,
        /// The person wrote about pr2bar themselves, so theirs is left alone.
        OwnWords,
    }

    fn range(text: &str) -> Option<std::ops::Range<usize>> {
        let a = text.find(START)?;
        let b = text[a + START.len()..].find(END)? + a + START.len();
        Some(a..b + END.len())
    }

    fn trim_newlines(s: &str) -> &str {
        s.trim_matches(|c| c == '\n' || c == '\r')
    }

    fn block(body: &str) -> String {
        format!("{START}\n{}\n{END}", body.trim())
    }

    pub fn state(text: &str, body: &str) -> State {
        match range(text) {
            Some(r) if text[r.clone()] == block(body) => State::Current,
            Some(_) => State::Outdated,
            None if text.contains("pr2bar") => State::OwnWords,
            None => State::Missing,
        }
    }

    pub fn adding(body: &str, text: &str) -> String {
        if let Some(r) = range(text) {
            let mut out = text.to_string();
            out.replace_range(r, &block(body));
            return out;
        }
        let before = trim_newlines(text);
        format!("{}{}\n", if before.is_empty() { String::new() } else { format!("{before}\n\n") }, block(body))
    }

    pub fn removing(text: &str) -> String {
        let Some(r) = range(text) else { return text.to_string() };
        let before = trim_newlines(&text[..r.start]);
        let after = trim_newlines(&text[r.end..]);
        let parts: Vec<&str> = [before, after].into_iter().filter(|s| !s.is_empty()).collect();
        parts.join("\n\n") + if before.is_empty() && after.is_empty() { "" } else { "\n" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Applies a change, and checks that the result can still be read.
    fn json(text: &str, change: impl FnOnce(&mut JsonText) -> Result<()>) -> String {
        let run = || -> Result<String> {
            let mut j = JsonText::new(text)?;
            change(&mut j)?;
            JsonText::new(&j.text())?;
            Ok(j.text())
        };
        run().unwrap_or_else(|_| "ERROR".into())
    }

    const COMMENTED: &str = "{\n    // my servers\n    \"servers\": {\n        \"a\": { \"command\": \"x\" }, /* old */\n    },\n    \"z\": [1, -2.5e3, true, null],\n}\n";

    #[test]
    fn json_text() {
        assert_eq!(
            json(COMMENTED, |j| j.set(&["servers", "b"], "2")),
            COMMENTED.replace("{ \"command\": \"x\" },", "{ \"command\": \"x\" },\n        \"b\": 2,"),
            "comments and commas survive"
        );
        assert_eq!(json(COMMENTED, |j| { j.set(&["servers", "b"], "2")?; j.remove(&["servers", "b"]) }), COMMENTED, "removing puts it back");
        assert_eq!(json("", |j| j.set(&["m", "p"], "{}")), "{\n  \"m\": {\"p\": {}}\n}\n", "an empty file");
        assert_eq!(json("{\"a\":1}", |j| j.set(&["b"], "2")), "{\"a\":1, \"b\": 2}", "a one-line file stays on one line");
        assert_eq!(json("{\n  \"m\": {}\n}", |j| j.set(&["m", "p"], "1")), "{\n  \"m\": {\n    \"p\": 1\n  }\n}", "an empty object");
        assert_eq!(
            json("{\"m\": {\"p\": {\"command\": \"old\", \"env\": {\"A\": \"}\"}}}}", |j| j.set(&["m", "p", "command"], "\"new\"")),
            "{\"m\": {\"p\": {\"command\": \"new\", \"env\": {\"A\": \"}\"}}}}",
            "other values are kept"
        );
        assert_eq!(json("{\"l\": [\"x\"]}", |j| j.add_strings(&["x", "y"], &["l"])), "{\"l\": [\"x\", \"y\"]}", "only what is missing is added");
        assert_eq!(json("{\"l\": [\"x\", \"y\", \"z\"]}", |j| j.remove_strings(&["x", "z"], &["l"])), "{\"l\": [\"y\"]}", "and only that is removed");
        assert_eq!(json("{\"a\": \"q\\\"}\", \"b\": 1}", |j| j.remove(&["b"])), "{\"a\": \"q\\\"}\"}", "quotes inside text");
        for broken in ["{\"a\": }", "{\"a\": 1", "[1]", "{} x", "{\"a\" 1}", "{\"a\": 1 \"b\": 2}", "{\"a\": \"x\n\"}"] {
            assert_eq!(json(broken, |_| Ok(())), "ERROR", "refuses {broken}");
        }
        assert_eq!(json("{\"m\": []}", |j| j.set(&["m", "p"], "1")), "ERROR", "a list where an object belongs");
    }

    pub const TOML: &str = "model = \"x\"\n\n[mcp_servers.other]\ncommand = \"npx\"\n\n[projects.\"/a\"]\ntrust_level = \"trusted\"\n";

    #[test]
    fn codex_text() {
        let mut codex = CodexText::new(TOML, "pr2bar").unwrap();
        codex.set_server("/A pp/pr2bar", &["args = [\"--mcp\"]"]);
        assert_eq!(codex.text(), format!("{TOML}\n[mcp_servers.pr2bar]\ncommand = \"/A pp/pr2bar\"\nargs = [\"--mcp\"]\n"), "added at the end");
        assert!(codex.has_server("/A pp/pr2bar") && !codex.has_server("/other"), "and found, with its own path");
        codex.remove_server();
        assert_eq!(codex.text(), TOML, "and removed without a trace");
        let mut old = CodexText::new("[mcp_servers.\"pr2bar\"]\nargs = [\"--mcp\"]\ncommand = '/old'\n[mcp_servers.pr2bar.env]\nA = \"b\"\n[x]\ny = 1\n", "pr2bar").unwrap();
        old.set_server("/new", &[]);
        assert_eq!(old.text(), "[mcp_servers.\"pr2bar\"]\nargs = [\"--mcp\"]\ncommand = \"/new\"\n[mcp_servers.pr2bar.env]\nA = \"b\"\n[x]\ny = 1\n", "keeps its extras");
        old.remove_server();
        assert_eq!(old.text(), "[x]\ny = 1\n", "its sub-tables go with it");
        assert!(CodexText::new("mcp_servers = { a = {} }", "pr2bar").is_err(), "inline servers are refused");
    }

    #[test]
    fn marked_blocks() {
        use marked_block::*;
        let body = "## pr2bar\nUse it.\n";
        assert_eq!(state("# Mine\n", body), State::Missing);
        let added = adding(body, "# Mine\n");
        assert_eq!(added, "# Mine\n\n<!-- pr2bar:start -->\n## pr2bar\nUse it.\n<!-- pr2bar:end -->\n");
        assert_eq!(state(&added, body), State::Current);
        assert_eq!(state(&added, "## pr2bar\nBetter.\n"), State::Outdated);
        assert_eq!(removing(&added), "# Mine\n");
        assert_eq!(state("## pr2bar\nMy own words.\n", body), State::OwnWords);
        assert_eq!(removing(&adding(body, "")), "");
    }
}
