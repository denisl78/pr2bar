//! Jira keeps descriptions and comments in its own document format, ADF (JSON). This turns it into Markdown to edit
//! and back, and into HTML to show.
//!
//! Only what comes back the same is edited as Markdown: paragraphs, headings, lists, code, quotes, rules, links,
//! emphasis, mentions and link cards. A text with anything else (pictures, panels, tables, …) is shown but not
//! edited here, so nothing in it gets lost.
//!
//! The HTML is made here, with every text and address escaped. Links are only http(s) and mailto; pictures only
//! through `file`, which the app gives.

use serde_json::{Value, json};

/// Why a text can't be edited as Markdown: the first kind of node that wouldn't come back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unsupported(pub String);

/// An empty document.
pub fn empty() -> Value {
    json!({"type": "doc", "version": 1, "content": []})
}

// ADF to Markdown

/// The document as Markdown, or what in it can't be edited that way.
pub fn to_markdown(doc: &Value) -> Result<String, Unsupported> {
    let blocks = content(doc).iter().map(|b| block_md(b, "")).collect::<Result<Vec<_>, _>>()?;
    Ok(blocks.join("\n\n"))
}

fn content(node: &Value) -> &[Value] {
    node["content"].as_array().map(Vec::as_slice).unwrap_or(&[])
}

fn kind(node: &Value) -> &str {
    node["type"].as_str().unwrap_or("")
}

fn block_md(node: &Value, indent: &str) -> Result<String, Unsupported> {
    match kind(node) {
        "paragraph" => inline_md(content(node)),
        "heading" => {
            let level = node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6) as usize;
            Ok(format!("{} {}", "#".repeat(level), inline_md(content(node))?))
        }
        "bulletList" => list_md(node, indent, None),
        "orderedList" => list_md(node, indent, Some(node["attrs"]["order"].as_u64().unwrap_or(1))),
        "codeBlock" => {
            let lang = node["attrs"]["language"].as_str().unwrap_or("");
            let text: String = content(node).iter().filter_map(|t| t["text"].as_str()).collect();
            if text.lines().any(|l| l.trim_start().starts_with("```")) {
                return Err(Unsupported("a code block with ``` in it".into()));
            }
            Ok(if text.is_empty() { format!("```{lang}\n```") } else { format!("```{lang}\n{text}\n```") })
        }
        "blockquote" => {
            let inner = content(node).iter().map(|b| block_md(b, "")).collect::<Result<Vec<_>, _>>()?.join("\n\n");
            Ok(inner.lines().map(|l| if l.is_empty() { ">".to_string() } else { format!("> {l}") }).collect::<Vec<_>>().join("\n"))
        }
        "rule" => Ok("---".into()),
        other => Err(Unsupported(describe(other))),
    }
}

fn list_md(node: &Value, indent: &str, start: Option<u64>) -> Result<String, Unsupported> {
    let mut out = vec![];
    for (i, item) in content(node).iter().enumerate() {
        if kind(item) != "listItem" {
            return Err(Unsupported(describe(kind(item))));
        }
        let marker = start.map_or("-".to_string(), |s| format!("{}.", s + i as u64));
        let parts = content(item);
        // A paragraph, then lists inside it: more than that wouldn't come back the same.
        let (first, rest) = match parts.split_first() {
            Some((p, rest)) if kind(p) == "paragraph" => (inline_md(content(p))?, rest),
            None => (String::new(), &[][..]),
            Some((p, _)) => return Err(Unsupported(format!("a list item starting with {}", describe(kind(p))))),
        };
        if first.contains('\n') {
            return Err(Unsupported("a line break in a list item".into()));
        }
        out.push(format!("{indent}{marker} {first}"));
        let inner = format!("{indent}{}", " ".repeat(marker.len() + 1));
        for sub in rest {
            match kind(sub) {
                "bulletList" | "orderedList" => out.push(block_md(sub, &inner)?),
                other => return Err(Unsupported(format!("{} inside a list item", describe(other)))),
            }
        }
    }
    Ok(out.join("\n"))
}

/// A mark that wraps text in Markdown, in the order they nest: a link outermost.
#[derive(Debug, Clone, PartialEq)]
enum Wrap {
    Link(String),
    Strong,
    Em,
    Strike,
}

impl Wrap {
    fn open(&self) -> &'static str {
        match self {
            Wrap::Link(_) => "[",
            Wrap::Strong => "**",
            Wrap::Em => "*",
            Wrap::Strike => "~~",
        }
    }
    fn close(&self) -> String {
        match self {
            Wrap::Link(href) => format!("]({href})"),
            Wrap::Strong => "**".into(),
            Wrap::Em => "*".into(),
            Wrap::Strike => "~~".into(),
        }
    }
}

/// Inline nodes as Markdown. Marks run across the pieces of text that share them, so "**bold *and em* inside**"
/// comes back as written: only what changes between two pieces is closed and opened.
fn inline_md(nodes: &[Value]) -> Result<String, Unsupported> {
    let mut out = String::new();
    let mut open: Vec<Wrap> = vec![];
    let set_to = |out: &mut String, open: &mut Vec<Wrap>, wanted: &[Wrap]| {
        let same = open.iter().zip(wanted).take_while(|(a, b)| a == b).count();
        while open.len() > same {
            out.push_str(&open.pop().map(|w| w.close()).unwrap_or_default());
        }
        for w in &wanted[same..] {
            out.push_str(w.open());
            open.push(w.clone());
        }
    };
    for n in nodes {
        match kind(n) {
            "text" => {
                let (wanted, text) = text_md(n)?;
                set_to(&mut out, &mut open, &wanted);
                out.push_str(&text);
            }
            // Marks close before a line break and open again after it, as Markdown editors write them.
            "hardBreak" => {
                set_to(&mut out, &mut open, &[]);
                out.push('\n');
            }
            "mention" => {
                let id = n["attrs"]["id"].as_str().unwrap_or("");
                let name = n["attrs"]["text"].as_str().unwrap_or("").trim_start_matches('@');
                set_to(&mut out, &mut open, &[]);
                out.push_str(&format!("[@{}](mention:{})", escape_md(name), id));
            }
            "inlineCard" => match n["attrs"]["url"].as_str() {
                Some(url) if !url.contains(['<', '>', ' ']) => {
                    set_to(&mut out, &mut open, &[]);
                    out.push_str(&format!("<{url}>"));
                }
                _ => return Err(Unsupported("a link card".into())),
            },
            "emoji" => {
                set_to(&mut out, &mut open, &[]);
                out.push_str(&escape_md(n["attrs"]["text"].as_str().or(n["attrs"]["shortName"].as_str()).unwrap_or("")));
            }
            other => return Err(Unsupported(describe(other))),
        }
    }
    set_to(&mut out, &mut open, &[]);
    Ok(out)
}

/// A piece of text: the marks around it, and the text itself (with code marks, which don't run across pieces).
fn text_md(n: &Value) -> Result<(Vec<Wrap>, String), Unsupported> {
    let raw = n["text"].as_str().unwrap_or("");
    let marks = n["marks"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let has = |m: &str| marks.iter().any(|x| kind(x) == m);
    for m in marks {
        if !["strong", "em", "code", "strike", "link"].contains(&kind(m)) {
            return Err(Unsupported(format!("text with {}", describe(kind(m)))));
        }
    }
    let mut wanted = vec![];
    if let Some(link) = marks.iter().find(|m| kind(m) == "link") {
        let href = link["attrs"]["href"].as_str().unwrap_or("");
        if href.is_empty() || href.contains([' ', ')', '(']) {
            return Err(Unsupported("a link with spaces or brackets".into()));
        }
        wanted.push(Wrap::Link(href.into()));
    }
    for (mark, wrap) in [("strong", Wrap::Strong), ("em", Wrap::Em), ("strike", Wrap::Strike)] {
        if has(mark) {
            wanted.push(wrap);
        }
    }
    let text = if has("code") {
        if raw.contains('`') {
            return Err(Unsupported("code with a backtick".into()));
        }
        format!("`{raw}`")
    } else {
        escape_md(raw)
    };
    Ok((wanted, text))
}

/// Characters that would otherwise mean something, and what starts a line as a block.
fn escape_md(text: &str) -> String {
    let mut out = String::new();
    for (i, c) in text.char_indices() {
        let at_line_start = i == 0 || text[..i].ends_with('\n');
        if matches!(c, '\\' | '`' | '*' | '_' | '[' | ']' | '~' | '<' | '>')
            || (at_line_start && matches!(c, '#' | '-' | '+'))
            || (at_line_start && c.is_ascii_digit() && text[i..].trim_start_matches(|d: char| d.is_ascii_digit()).starts_with(". "))
        {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// A node's kind in words, for "can't be edited here: it has a table".
fn describe(kind: &str) -> String {
    match kind {
        "mediaSingle" | "mediaGroup" | "media" | "mediaInline" => "a picture or file",
        "table" | "tableRow" | "tableCell" | "tableHeader" => "a table",
        "panel" => "a panel",
        "expand" | "nestedExpand" => "a section that folds",
        "status" => "a status lozenge",
        "date" => "a date",
        "taskList" | "taskItem" => "a task list",
        "decisionList" | "decisionItem" => "a decision list",
        "textColor" | "backgroundColor" => "coloured text",
        "underline" => "underlined text",
        "subsup" => "raised or lowered text",
        "" => "something unknown",
        other => return format!("“{other}”"),
    }
    .into()
}

// Markdown to ADF

/// Markdown, as it is edited here, as a document.
pub fn from_markdown(md: &str) -> Value {
    let lines: Vec<&str> = md.lines().collect();
    json!({"type": "doc", "version": 1, "content": blocks(&lines)})
}

fn blocks(lines: &[&str]) -> Vec<Value> {
    let mut out = vec![];
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i];
        let trimmed = line.trim_start();
        if trimmed.is_empty() {
            i += 1;
        } else if let Some(lang) = trimmed.strip_prefix("```") {
            let mut code = vec![];
            i += 1;
            while i < lines.len() && !lines[i].trim_start().starts_with("```") {
                code.push(lines[i]);
                i += 1;
            }
            i += 1; // the closing fence
            // Jira refuses an empty piece of text.
            let text = code.join("\n");
            let mut node = json!({"type": "codeBlock", "content": if text.is_empty() { json!([]) } else { json!([{"type": "text", "text": text}]) }});
            if !lang.trim().is_empty() {
                node["attrs"] = json!({"language": lang.trim()});
            }
            out.push(node);
        } else if let Some(level) = heading_level(trimmed) {
            let text = trimmed[level..].trim();
            out.push(json!({"type": "heading", "attrs": {"level": level}, "content": inline(text)}));
            i += 1;
        } else if trimmed == "---" || trimmed == "***" {
            out.push(json!({"type": "rule"}));
            i += 1;
        } else if trimmed.starts_with('>') {
            let mut quoted = vec![];
            while i < lines.len() && lines[i].trim_start().starts_with('>') {
                let l = lines[i].trim_start().trim_start_matches('>');
                quoted.push(l.strip_prefix(' ').unwrap_or(l));
                i += 1;
            }
            let inner = blocks(&quoted);
            if !inner.is_empty() {
                out.push(json!({"type": "blockquote", "content": inner}));
            }
        } else if list_marker(trimmed).is_some() {
            let start = i;
            let indent = indent_of(line);
            while i < lines.len() && !lines[i].trim().is_empty() && (indent_of(lines[i]) > indent || list_marker(lines[i].trim_start()).is_some()) {
                i += 1;
            }
            out.push(list(&lines[start..i]));
        } else {
            let mut para = vec![];
            while i < lines.len() && !lines[i].trim().is_empty() && !starts_block(lines[i].trim_start()) {
                para.push(lines[i]);
                i += 1;
            }
            let content = inline(&para.join("\n"));
            if !content.is_empty() {
                out.push(json!({"type": "paragraph", "content": content}));
            }
        }
    }
    out
}

fn starts_block(line: &str) -> bool {
    line.starts_with("```") || heading_level(line).is_some() || line == "---" || line.starts_with('>') || list_marker(line).is_some()
}

fn heading_level(line: &str) -> Option<usize> {
    let level = line.chars().take_while(|c| *c == '#').count();
    ((1..=6).contains(&level) && line[level..].starts_with(' ')).then_some(level)
}

/// "- " or "* " (None inside), or "12. " (the number).
fn list_marker(line: &str) -> Option<Option<u64>> {
    if line.starts_with("- ") || line.starts_with("* ") {
        return Some(None);
    }
    let digits: String = line.chars().take_while(char::is_ascii_digit).collect();
    (!digits.is_empty() && line[digits.len()..].starts_with(". ")).then(|| digits.parse().ok())
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// A list from its lines: items at the first one's indent, deeper lines are their lists.
fn list(lines: &[&str]) -> Value {
    let indent = indent_of(lines[0]);
    let ordered = list_marker(lines[0].trim_start()).flatten();
    let mut items = vec![];
    let mut i = 0;
    while i < lines.len() {
        let line = lines[i].trim_start();
        let text = match list_marker(line) {
            Some(None) => &line[2..],
            Some(Some(_)) => line.split_once(". ").map_or("", |(_, t)| t),
            None => line,
        };
        i += 1;
        let start = i;
        while i < lines.len() && indent_of(lines[i]) > indent {
            i += 1;
        }
        let mut item = vec![json!({"type": "paragraph", "content": inline(text)})];
        if i > start {
            item.push(list(&lines[start..i]));
        }
        items.push(json!({"type": "listItem", "content": item}));
    }
    match ordered {
        Some(order) => json!({"type": "orderedList", "attrs": {"order": order}, "content": items}),
        None => json!({"type": "bulletList", "content": items}),
    }
}

/// Text with **strong**, *em*, ~~strike~~, `code`, [links](https://…), [@mentions](mention:id), <https://cards>, line
/// breaks, and \escapes.
fn inline(text: &str) -> Vec<Value> {
    let mut out: Vec<Value> = vec![];
    parse_inline(text, &[], &mut out);
    out
}

fn push_text(out: &mut Vec<Value>, text: &str, marks: &[Value]) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = out.last_mut() {
        if kind(last) == "text" && last.get("marks").map_or(marks.is_empty(), |m| m.as_array().map(Vec::as_slice) == Some(marks)) {
            let joined = format!("{}{text}", last["text"].as_str().unwrap_or(""));
            last["text"] = joined.into();
            return;
        }
    }
    let mut node = json!({"type": "text", "text": text});
    if !marks.is_empty() {
        node["marks"] = json!(marks);
    }
    out.push(node);
}

/// The marks with one more. A kind of mark is on a piece of text once: Jira refuses it twice.
fn with(marks: &[Value], mark: Value) -> Vec<Value> {
    let mut m = marks.to_vec();
    if !m.iter().any(|x| kind(x) == kind(&mark)) {
        m.push(mark);
    }
    // In one order, so the same text always gives the same document.
    let rank = |v: &Value| ["link", "strong", "em", "strike", "code"].iter().position(|k| *k == kind(v)).unwrap_or(9);
    m.sort_by_key(rank);
    m
}

fn parse_inline(text: &str, marks: &[Value], out: &mut Vec<Value>) {
    let mut plain = String::new();
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        let flush = |plain: &mut String, out: &mut Vec<Value>| {
            push_text(out, plain, marks);
            plain.clear();
        };
        if c == '\\' {
            if let Some(next) = after.chars().next() {
                plain.push(next);
                rest = &after[next.len_utf8()..];
            } else {
                plain.push(c);
                rest = after;
            }
            continue;
        }
        if c == '\n' {
            flush(&mut plain, out);
            out.push(json!({"type": "hardBreak"}));
            rest = after;
            continue;
        }
        if c == '`' {
            if let Some(end) = after.find('`').filter(|e| *e > 0) {
                flush(&mut plain, out);
                push_text(out, &after[..end], &with(marks, json!({"type": "code"})));
                rest = &after[end + 1..];
                continue;
            }
        }
        if c == '<' {
            if let Some(end) = after.find('>') {
                let url = &after[..end];
                if (url.starts_with("https://") || url.starts_with("http://")) && !url.contains(' ') {
                    flush(&mut plain, out);
                    out.push(json!({"type": "inlineCard", "attrs": {"url": url}}));
                    rest = &after[end + 1..];
                    continue;
                }
            }
        }
        if c == '[' {
            if let Some((label, href, used)) = link_at(after) {
                flush(&mut plain, out);
                if let Some(id) = href.strip_prefix("mention:") {
                    let name = label.trim_start_matches('@').replace('\\', "");
                    out.push(json!({"type": "mention", "attrs": {"id": id, "text": format!("@{name}")}}));
                } else {
                    parse_inline(label, &with(marks, json!({"type": "link", "attrs": {"href": href}})), out);
                }
                rest = &after[used..];
                continue;
            }
        }
        let mut marked = false;
        for (open, mark) in [("**", "strong"), ("__", "strong"), ("~~", "strike"), ("*", "em"), ("_", "em")] {
            if !rest.starts_with(open) {
                continue;
            }
            if let Some(end) = closing(&rest[open.len()..], open) {
                flush(&mut plain, out);
                let inner = &rest[open.len()..open.len() + end];
                parse_inline(inner, &with(marks, json!({"type": mark})), out);
                rest = &rest[open.len() + end + open.len()..];
                marked = true;
                break;
            }
        }
        if !marked {
            plain.push(c);
            rest = after;
        }
    }
    push_text(out, &plain, marks);
}

/// "label](href)" after an opening bracket, with escapes in the label: the label, the address, and how much was read.
fn link_at(after: &str) -> Option<(&str, &str, usize)> {
    let mut depth = 0;
    let mut escaped = false;
    for (i, c) in after.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            ']' => {
                let tail = &after[i + 1..];
                let href_text = tail.strip_prefix('(')?;
                let end = href_text.find(')')?;
                let href = &href_text[..end];
                if href.is_empty() || href.contains(' ') {
                    return None;
                }
                return Some((&after[..i], href, i + 1 + 1 + end + 1));
            }
            _ => {}
        }
    }
    None
}

/// Where the mark that opened with `open` closes: not right after the opening, nor after a space.
fn closing(text: &str, open: &str) -> Option<usize> {
    if text.starts_with(' ') || text.is_empty() {
        return None;
    }
    let mut escaped = false;
    for (i, c) in text.char_indices() {
        if escaped {
            escaped = false;
            continue;
        }
        if c == '\\' {
            escaped = true;
            continue;
        }
        if c == '`' {
            continue;
        }
        if i > 0 && text[i..].starts_with(open) && !text[..i].ends_with(' ') {
            // "**" mustn't close "*", and "*" mustn't stop at the first of "**".
            if open.len() == 1 && text[i + 1..].starts_with(open) {
                continue;
            }
            return Some(i);
        }
    }
    None
}

// ADF to HTML

/// How the page reaches a picture or file of the issue: its address in the app, from the node's attributes.
pub type FileLink<'a> = &'a dyn Fn(&Value) -> Option<String>;

/// The document as HTML to show. All text and addresses are escaped; nothing from Jira is inserted as markup.
pub fn to_html(doc: &Value, file: FileLink) -> String {
    content(doc).iter().map(|b| block_html(b, file)).collect()
}

fn esc(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;").replace('\'', "&#39;")
}

/// Only web and mail links.
fn safe_href(href: &str) -> Option<String> {
    let lower = href.trim().to_lowercase();
    (lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")).then(|| esc(href.trim()))
}

fn children(node: &Value, file: FileLink) -> String {
    content(node).iter().map(|n| block_html(n, file)).collect()
}

fn block_html(node: &Value, file: FileLink) -> String {
    match kind(node) {
        "paragraph" => format!("<p>{}</p>", children(node, file)),
        "heading" => {
            let level = node["attrs"]["level"].as_u64().unwrap_or(1).clamp(1, 6);
            format!("<h{level}>{}</h{level}>", children(node, file))
        }
        "bulletList" => format!("<ul>{}</ul>", children(node, file)),
        "orderedList" => format!("<ol start=\"{}\">{}</ol>", node["attrs"]["order"].as_u64().unwrap_or(1), children(node, file)),
        "listItem" => format!("<li>{}</li>", children(node, file)),
        "codeBlock" => {
            let text: String = content(node).iter().filter_map(|t| t["text"].as_str()).collect();
            format!("<pre><code>{}</code></pre>", esc(&text))
        }
        "blockquote" => format!("<blockquote>{}</blockquote>", children(node, file)),
        "rule" => "<hr>".into(),
        "panel" => format!("<div class=\"panel {}\">{}</div>", panel_kind(node), children(node, file)),
        "expand" | "nestedExpand" => format!("<details><summary>{}</summary>{}</details>", esc(node["attrs"]["title"].as_str().unwrap_or("More")), children(node, file)),
        "table" => format!("<table>{}</table>", children(node, file)),
        "tableRow" => format!("<tr>{}</tr>", children(node, file)),
        "tableHeader" => format!("<th>{}</th>", children(node, file)),
        "tableCell" => format!("<td>{}</td>", children(node, file)),
        "taskList" | "decisionList" => format!("<ul class=\"tasks\">{}</ul>", children(node, file)),
        "taskItem" => {
            let done = node["attrs"]["state"].as_str() == Some("DONE");
            format!("<li><input type=\"checkbox\" disabled{}> {}</li>", if done { " checked" } else { "" }, children(node, file))
        }
        "decisionItem" => format!("<li>{}</li>", children(node, file)),
        "mediaSingle" | "mediaGroup" => format!("<div class=\"media\">{}</div>", children(node, file)),
        "media" | "mediaInline" => match file(&node["attrs"]) {
            Some(src) => {
                let alt = esc(node["attrs"]["alt"].as_str().unwrap_or(""));
                format!("<img src=\"{}\" alt=\"{alt}\" loading=\"lazy\">", esc(&src))
            }
            None => format!("<span class=\"file\">{}</span>", esc(node["attrs"]["alt"].as_str().unwrap_or("A file"))),
        },
        "text" => text_html(node),
        "hardBreak" => "<br>".into(),
        "mention" => format!("<span class=\"mention\">{}</span>", esc(node["attrs"]["text"].as_str().unwrap_or("@someone"))),
        "emoji" => esc(node["attrs"]["text"].as_str().or(node["attrs"]["shortName"].as_str()).unwrap_or("")),
        "inlineCard" | "blockCard" | "embedCard" => {
            let url = node["attrs"]["url"].as_str().unwrap_or("");
            match safe_href(url) {
                Some(href) => format!("<a href=\"{href}\">{}</a>", esc(url)),
                None => esc(url),
            }
        }
        "status" => format!("<span class=\"lozenge\">{}</span>", esc(node["attrs"]["text"].as_str().unwrap_or(""))),
        "date" => {
            let ms = node["attrs"]["timestamp"].as_str().and_then(|t| t.parse::<i64>().ok()).unwrap_or(0);
            format!("<time data-ms=\"{ms}\">{}</time>", esc(&iso_day(ms)))
        }
        // Something newer than this: its text, if it has any.
        _ => children(node, file),
    }
}

fn panel_kind(node: &Value) -> &'static str {
    match node["attrs"]["panelType"].as_str().unwrap_or("info") {
        "note" => "note",
        "warning" => "warning",
        "error" => "error",
        "success" => "success",
        _ => "info",
    }
}

fn text_html(node: &Value) -> String {
    let mut html = esc(node["text"].as_str().unwrap_or(""));
    for mark in node["marks"].as_array().map(Vec::as_slice).unwrap_or(&[]) {
        html = match kind(mark) {
            "strong" => format!("<strong>{html}</strong>"),
            "em" => format!("<em>{html}</em>"),
            "code" => format!("<code>{html}</code>"),
            "strike" => format!("<s>{html}</s>"),
            "underline" => format!("<u>{html}</u>"),
            "link" => match mark["attrs"]["href"].as_str().and_then(safe_href) {
                Some(href) => format!("<a href=\"{href}\">{html}</a>"),
                None => html,
            },
            _ => html,
        };
    }
    html
}

/// "2026-01-02" from milliseconds since 1970, without a date library.
fn iso_day(ms: i64) -> String {
    let days = ms.div_euclid(86_400_000);
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(md: &str) {
        let doc = from_markdown(md);
        assert_eq!(to_markdown(&doc).as_deref(), Ok(md), "comes back the same: {doc}");
    }

    #[test]
    fn markdown_comes_back_the_same() {
        round_trip("Plain text.");
        round_trip("**Bold**, *em*, ~~gone~~ and `code`, with [a link](https://acme.example/x?a=1) and <https://acme.example/card>.");
        round_trip("# Title\n\nA paragraph\nwith a line break.\n\n## Smaller");
        round_trip("- one\n- two\n  - two and a half\n- three");
        round_trip("3. third\n4. fourth");
        round_trip("```rust\nfn main() {}\n```");
        round_trip("> Quoted\n> twice\n\nAfter.");
        round_trip("Before\n\n---\n\nAfter");
        round_trip("Ask [@Ana Lee](mention:5b10ac8d82e05b22cc7d4ef5) about it.");
        round_trip("Not \\*em\\*, a \\[bracket\\], a back\\\\slash, and 2 \\< 3.");
        round_trip("\\# not a heading\n\\- not a list\n\\1. not a number");
        round_trip("**bold *with em* inside**");
    }

    #[test]
    fn reads_jira_documents() {
        let doc = json!({"type": "doc", "version": 1, "content": [
            {"type": "paragraph", "content": [
                {"type": "text", "text": "Fix "},
                {"type": "text", "text": "login", "marks": [{"type": "strong"}, {"type": "link", "attrs": {"href": "https://acme.example/l"}}]},
                {"type": "hardBreak"},
                {"type": "emoji", "attrs": {"shortName": ":smile:", "text": "😄"}}]},
            {"type": "orderedList", "attrs": {"order": 1}, "content": [
                {"type": "listItem", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "a"}]}]}]}]});
        assert_eq!(to_markdown(&doc).unwrap(), "Fix [**login**](https://acme.example/l)\n😄\n\n1. a");
    }

    #[test]
    fn what_stays_read_only() {
        let with = |node: Value| json!({"type": "doc", "version": 1, "content": [node]});
        let picture = with(json!({"type": "mediaSingle", "content": [{"type": "media", "attrs": {"id": "u1", "type": "file", "alt": "a.png"}}]}));
        assert_eq!(to_markdown(&picture), Err(Unsupported("a picture or file".into())));
        let table = with(json!({"type": "table", "content": []}));
        assert_eq!(to_markdown(&table), Err(Unsupported("a table".into())));
        let coloured = with(json!({"type": "paragraph", "content": [{"type": "text", "text": "red", "marks": [{"type": "textColor", "attrs": {"color": "#f00"}}]}]}));
        assert_eq!(to_markdown(&coloured), Err(Unsupported("text with coloured text".into())));
        let two = with(json!({"type": "bulletList", "content": [{"type": "listItem", "content": [
            {"type": "paragraph", "content": []}, {"type": "paragraph", "content": []}]}]}));
        assert!(to_markdown(&two).is_err(), "a list item with two paragraphs");
    }

    #[test]
    fn html_is_escaped_and_links_are_safe() {
        let doc = json!({"type": "doc", "version": 1, "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "<script>alert(1)</script>"},
            {"type": "text", "text": "bad", "marks": [{"type": "link", "attrs": {"href": "javascript:alert(1)"}}]},
            {"type": "text", "text": "good", "marks": [{"type": "link", "attrs": {"href": "https://acme.example/\"x"}}]},
            {"type": "mention", "attrs": {"text": "@<b>Ana</b>"}}]},
            {"type": "mediaSingle", "content": [{"type": "media", "attrs": {"alt": "a\".png", "id": "u1"}}]}]});
        let html = to_html(&doc, &|a| (a["id"] == "u1").then(|| "pr2bar-ui://file/1?x=\"".to_string()));
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("javascript:"), "{html}");
        assert!(html.contains("<a href=\"https://acme.example/&quot;x\">good</a>"));
        assert!(html.contains("@&lt;b&gt;Ana&lt;/b&gt;"));
        assert!(html.contains("<img src=\"pr2bar-ui://file/1?x=&quot;\" alt=\"a&quot;.png\""));
        assert!(!html.contains("<script"));
    }

    #[test]
    fn any_text_is_read_and_comes_back_as_the_same_document() {
        for text in [
            "", "\n\n", "**", "*a", "a*", "__x__", "**a*b**c*", "[", "[]()", "[x](y z)", "[x](https://a.example", "`", "``",
            "a `b` c `d", "~~~", "<", "<http://a b>", "\\", "\\\\x", "# ", "#no", "- ", "-x", "1.", "1. ", "10. ten",
            "> ", ">", "```", "```\ncode", "שלום *עולם*", "emoji 😄 **bold 😄**", "a\n\n\n\nb", "  indented\n    more",
            "- a\n  - b\n    - c\n- d", "* star\n* list", "**a\nb**", "[**a**](https://x.example) *[b](https://y.example)*",
        ] {
            let doc = from_markdown(text);
            if let Ok(md) = to_markdown(&doc) {
                assert_eq!(from_markdown(&md), doc, "{text:?} → {md:?}");
            }
        }
    }

    #[test]
    fn days() {
        assert_eq!(iso_day(1_767_312_000_000), "2026-01-02");
    }
}
