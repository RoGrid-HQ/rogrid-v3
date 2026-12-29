//! Shared projected-value text for literal activity filtering and MCP rendering.
use super::*;
use std::fmt::Write as _;

pub(crate) fn quoted(s: &str) -> String {
    escape(s, true)
}
pub(crate) fn safe(s: &str) -> String {
    escape(s, false)
}
// Path selectors already contain JSON-quoted keys. Keep them copyable.
pub(crate) fn path_text(s: &str) -> String {
    escape(s, false)
}
fn escape(s: &str, quote: bool) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '"' if quote => out.push_str("\\\""),
            '\\' if quote => out.push_str("\\\\"),
            '\u{202a}'..='\u{202e}'
            | '\u{2066}'..='\u{2069}'
            | '\u{2028}'
            | '\u{2029}'
            | '\u{200e}'
            | '\u{200f}' => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c if c.is_control() => write!(out, "\\u{:04x}", c as u32).unwrap(),
            c => out.push(c),
        }
    }
    out
}
pub(crate) fn value(v: &Value, full: bool, depth: usize) -> String {
    render_value(v, full, depth, true)
}
pub(super) fn searchable_value(v: &Value) -> String {
    render_value(v, true, 0, false)
}
fn render_value(v: &Value, full: bool, depth: usize, show_partial: bool) -> String {
    if let Some(s) = v.as_str() {
        return format!("\"{}\"", quoted(s));
    }
    match v["kind"].as_str() {
        Some("nil") => "nil".into(),
        Some("redacted") => "<redacted>".into(),
        Some("cut") if v["reason"] == "depth" => "<max depth>".into(),
        Some("cut") if v["reason"] == "size" => "<value exceeds WebSocket frame size>".into(),
        Some("cut") => format!("<{}>", v["reason"].as_str().unwrap_or("truncated")),
        Some("roblox") => format!(
            "{}({})",
            safe(v["type"].as_str().unwrap_or("")),
            safe(v["text"].as_str().unwrap_or(""))
        ),
        Some("table") => {
            let Some(entries) = v["entries"].as_array() else {
                return "<unknown size>".into();
            };
            if entries.is_empty() && v["partial"] != true {
                return "{}".into();
            }
            if !full && (depth > 0 || entries.len() > MCP_INLINE_ITEMS) {
                return v["count"]
                    .as_u64()
                    .map_or("<unknown size>".into(), |n| format!("<{n} items>"));
            }
            let mut fields = entries
                .iter()
                .map(|e| {
                    format!(
                        "{}: {}",
                        path_text(selector(&e["key"]).trim_start_matches('.')),
                        render_value(&e["value"], full, depth + 1, show_partial)
                    )
                })
                .collect::<Vec<_>>();
            if show_partial && v["partial"] == true {
                fields.push("<partial>".into());
            }
            format!("{{ {} }}", fields.join(", "))
        }
        _ => v.to_string(),
    }
}

pub(crate) fn shortened(v: &Value) -> bool {
    v["kind"] == "cut"
        || v["partial"] == true
        || v["entries"]
            .as_array()
            .is_some_and(|entries| entries.iter().any(|e| shortened(&e["value"])))
}
