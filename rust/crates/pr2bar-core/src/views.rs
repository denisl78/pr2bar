//! pr2bar-ui's views: a name, simple rules or JQL written by hand, the columns to show, and how to group. Rules turn
//! into JQL here, so a view can start simple and be finished by hand.
//!
//! Two rules as ZenJira has them: "is not" keeps issues where the field is empty ("assignee is not me" shows the
//! unassigned ones too), and done means done: statuses that Jira files as in progress but that mean finished, such as
//! Completed, count as done.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct View {
    pub id: String,
    pub name: String,
    /// Rules, or JQL written by hand when this isn't empty.
    #[serde(default)]
    pub rules: Vec<Rule>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub jql: String,
    #[serde(default = "default_columns")]
    pub columns: Vec<Column>,
    /// "status", "assignee", "priority", "type", "project", or empty for no groups.
    #[serde(default)]
    pub group: String,
    /// Group titles in the order the user dragged them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub group_order: Vec<String>,
    /// Only what is started or due within a week; the rest folded.
    #[serde(default)]
    pub short: bool,
    /// Fields from a newer pr2bar-ui, kept as they are.
    #[serde(flatten)]
    pub extra: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Rule {
    /// One of `RULE_FIELDS`.
    pub field: String,
    /// "is", "isNot", "contains", "withinDays".
    pub op: String,
    /// "me" stands for the person the token belongs to.
    #[serde(default)]
    pub values: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Column {
    /// A Jira field id: "summary", "status", "customfield_10020"…
    pub field: String,
    /// In pixels, 0 for the page to choose.
    #[serde(default)]
    pub width: u32,
}

fn default_columns() -> Vec<Column> {
    ["key", "summary", "status", "assignee", "updated"].iter().map(|f| Column { field: (*f).into(), width: 0 }).collect()
}

/// The fields a rule can be about, and their JQL names.
pub const RULE_FIELDS: [(&str, &str); 10] = [
    ("project", "project"),
    ("status", "status"),
    ("assignee", "assignee"),
    ("reporter", "reporter"),
    ("type", "issuetype"),
    ("priority", "priority"),
    ("labels", "labels"),
    ("sprint", "sprint"),
    ("text", "text"),
    ("updated", "updated"),
];

/// A value in JQL quotes. "me" becomes the person the token belongs to.
fn value(v: &str) -> String {
    if v == "me" {
        return "currentUser()".into();
    }
    if v == "open sprints" {
        return "openSprints()".into();
    }
    format!("\"{}\"", v.replace('\\', "\\\\").replace('"', "\\\""))
}

fn list(values: &[String]) -> String {
    values.iter().map(|v| value(v)).collect::<Vec<_>>().join(", ")
}

/// The JQL for one rule, or None when it has nothing to say (no values, an unknown field or operator).
pub fn rule_jql(rule: &Rule) -> Option<String> {
    let field = RULE_FIELDS.iter().find(|(f, _)| *f == rule.field)?.1;
    let values: Vec<String> = rule.values.iter().map(|v| v.trim().to_string()).filter(|v| !v.is_empty()).collect();
    match (rule.field.as_str(), rule.op.as_str()) {
        // "Done" as a status means every way of being finished.
        ("status", "is") if values == ["done"] => Some("statusCategory = Done".into()),
        ("status", "isNot") if values == ["done"] => Some("statusCategory != Done".into()),
        ("text", "contains") => values.first().map(|t| format!("text ~ {}", value(t))),
        ("updated", "withinDays") => values.first().and_then(|d| d.parse::<u32>().ok()).map(|d| format!("updated >= -{d}d")),
        (_, "is") if !values.is_empty() => Some(format!("{field} in ({})", list(&values))),
        (_, "isNot") if !values.is_empty() => Some(format!("({field} not in ({}) OR {field} is EMPTY)", list(&values))),
        _ => None,
    }
}

/// Whether a view made of rules leaves finished issues out: unless a rule asks about done ones.
pub fn hides_done(view: &View) -> bool {
    view.jql.trim().is_empty() && !view.rules.iter().any(|r| r.field == "status" && r.values.iter().any(|v| v == "done"))
}

/// The view's JQL: written by hand, or made from its rules, with finished issues left out unless a rule asks for
/// them, and the most recently changed first.
///
/// The statuses that mean finished without Jira saying so (Completed, Won't Do…) aren't in it: Jira refuses a whole
/// query that names a status its site doesn't have. `keep` leaves them out of what comes back.
pub fn jql(view: &View) -> String {
    if !view.jql.trim().is_empty() {
        return view.jql.trim().to_string();
    }
    let mut parts: Vec<String> = view.rules.iter().filter_map(rule_jql).collect();
    if hides_done(view) {
        parts.push("statusCategory != Done".into());
    }
    if parts.is_empty() {
        return "ORDER BY updated DESC".into();
    }
    format!("{} ORDER BY updated DESC", parts.join(" AND "))
}

/// Whether an issue from the view's search stays in it: one in a status the user counts as finished doesn't, when
/// the view leaves finished ones out.
pub fn keep(view: &View, issue: &serde_json::Value, hidden_statuses: &[String]) -> bool {
    let status = issue["fields"]["status"]["name"].as_str().unwrap_or("");
    !hides_done(view) || !hidden_statuses.iter().any(|h| h.trim().eq_ignore_ascii_case(status))
}

/// The two views to start with.
pub fn defaults() -> Vec<View> {
    let view = |id: &str, name: &str, rules: Vec<Rule>| View {
        id: id.into(),
        name: name.into(),
        rules,
        jql: String::new(),
        columns: default_columns(),
        group: "status".into(),
        group_order: vec![],
        short: false,
        extra: Default::default(),
    };
    let rule = |field: &str, op: &str, value: &str| Rule { field: field.into(), op: op.into(), values: vec![value.into()] };
    vec![
        view("my-work", "My work", vec![rule("assignee", "is", "me")]),
        view("i-asked-for", "I asked for", vec![rule("reporter", "is", "me"), rule("assignee", "isNot", "me")]),
    ]
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Saved {
    views: Vec<View>,
}

/// Where pr2bar-ui keeps its own files, next to pr2bar's: `<pr2bar's folder>/ui`.
pub fn folder(pr2bar_folder: &Path) -> PathBuf {
    pr2bar_folder.join("ui")
}

/// The saved views, or the two to start with.
pub fn load(folder: &Path) -> Vec<View> {
    std::fs::read(folder.join("views.json")).ok().and_then(|d| serde_json::from_slice::<Saved>(&d).ok()).map(|s| s.views).unwrap_or_else(defaults)
}

/// Saves them, readable only by the user, through a new file so a crash never leaves half of one.
pub fn save(folder: &Path, views: &[View]) -> std::io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let data = serde_json::to_vec_pretty(&Saved { views: views.to_vec() }).map_err(std::io::Error::other)?;
    let new = folder.join("views.json.new");
    std::fs::write(&new, data)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o600))?;
        std::fs::set_permissions(folder, std::fs::Permissions::from_mode(0o700))?;
    }
    std::fs::rename(new, folder.join("views.json"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(field: &str, op: &str, values: &[&str]) -> Rule {
        Rule { field: field.into(), op: op.into(), values: values.iter().map(|v| v.to_string()).collect() }
    }

    #[test]
    fn rules_become_jql() {
        assert_eq!(rule_jql(&rule("assignee", "is", &["me"])).as_deref(), Some("assignee in (currentUser())"));
        assert_eq!(rule_jql(&rule("assignee", "isNot", &["me"])).as_deref(), Some("(assignee not in (currentUser()) OR assignee is EMPTY)"), "keeps the unassigned");
        assert_eq!(rule_jql(&rule("project", "is", &["WEB", "OPS"])).as_deref(), Some("project in (\"WEB\", \"OPS\")"));
        assert_eq!(rule_jql(&rule("type", "is", &["Bug"])).as_deref(), Some("issuetype in (\"Bug\")"));
        assert_eq!(rule_jql(&rule("sprint", "is", &["open sprints"])).as_deref(), Some("sprint in (openSprints())"));
        assert_eq!(rule_jql(&rule("text", "contains", &["log in"])).as_deref(), Some("text ~ \"log in\""));
        assert_eq!(rule_jql(&rule("updated", "withinDays", &["7"])).as_deref(), Some("updated >= -7d"));
        assert_eq!(rule_jql(&rule("status", "is", &["done"])).as_deref(), Some("statusCategory = Done"));
        assert_eq!(rule_jql(&rule("project", "is", &[])), None, "nothing to say");
        assert_eq!(rule_jql(&rule("summary) OR 1=1 --", "is", &["x"])), None, "only known fields");
    }

    #[test]
    fn values_cant_break_out_of_their_quotes() {
        let jql = rule_jql(&rule("labels", "is", &["a\") OR project = \"SECRET", "back\\slash"])).unwrap();
        assert_eq!(jql, r#"labels in ("a\") OR project = \"SECRET", "back\\slash")"#);
        assert_eq!(rule_jql(&rule("updated", "withinDays", &["7d OR x"])), None);
    }

    #[test]
    fn views_leave_done_out_unless_asked() {
        let hidden = vec!["Completed".to_string(), "Won't Do".to_string()];
        let mine = &defaults()[0];
        assert_eq!(jql(mine), "assignee in (currentUser()) AND statusCategory != Done ORDER BY updated DESC", "no status names: a site may not have them");
        let issue = |status: &str| serde_json::json!({"fields": {"status": {"name": status}}});
        assert!(keep(mine, &issue("In Progress"), &hidden));
        assert!(!keep(mine, &issue("completed"), &hidden), "finished without Jira saying so");
        let finished = View { rules: vec![rule("status", "is", &["done"])], ..mine.clone() };
        assert_eq!(jql(&finished), "statusCategory = Done ORDER BY updated DESC");
        assert!(keep(&finished, &issue("Completed"), &hidden), "asked for finished ones");
        let by_hand = View { jql: " project = WEB ORDER BY rank ".into(), ..mine.clone() };
        assert_eq!(jql(&by_hand), "project = WEB ORDER BY rank", "written by hand: as it is");
        assert!(keep(&by_hand, &issue("Completed"), &hidden), "and nothing left out");
        assert_eq!(jql(&View { rules: vec![rule("status", "is", &["done"])], ..mine.clone() }.clone()), "statusCategory = Done ORDER BY updated DESC");
    }

    #[test]
    fn saved_privately_and_kept_whole() {
        let dir = tempfile::tempdir().unwrap();
        let folder = folder(dir.path());
        assert_eq!(load(&folder).len(), 2, "the two to start with");
        let mut views = defaults();
        views[0].name = "Mine".into();
        views[0].extra.insert("fromNewer".into(), serde_json::json!(true));
        save(&folder, &views).unwrap();
        let back = load(&folder);
        assert_eq!((back[0].name.as_str(), back[0].extra.get("fromNewer")), ("Mine", Some(&serde_json::json!(true))));
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(std::fs::metadata(folder.join("views.json")).unwrap().permissions().mode() & 0o777, 0o600);
        assert!(!folder.join("views.json.new").exists());
    }
}
