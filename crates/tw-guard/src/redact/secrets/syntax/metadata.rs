//! Structural evidence for code, schema labels and settings lookups.
//! Credential-specific names must not inherit exceptions for a generic key.

use super::super::blockchain::next_field;
use super::{bounded, comment, declaration, last_word, window};

/// A short column/property identifier. Do not use this test alone: many opaque
/// credentials are also valid identifiers.
pub(in crate::redact::secrets) fn field_name(v: &str) -> bool {
    !v.is_empty()
        && v.len() <= 40
        && v.bytes()
            .all(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'.' | b'-'))
}

pub(in crate::redact::secrets) fn metadata(
    text: &str,
    name: std::ops::Range<usize>,
    span: std::ops::Range<usize>,
    end: usize,
    quoted: bool,
    labels: bool,
) -> bool {
    let field = &text[name.clone()];
    let v = &text[span.clone()];
    let (before, after) = window(&text[..name.start], &text[end..]);
    let sep = &text[name.end..span.start];
    if !quoted {
        return unquoted(field, v, before, sep, after);
    }
    // Only prose in a translation object's property position. Keep literal
    // secrets in setters, assignments, and token-shaped values in the same file.
    if labels
        && sep.contains(':')
        && !before.ends_with(['"', '\''])
        && before.trim_end().ends_with(['{', ','])
        && v.len() <= 256
        && (v
            .chars()
            .all(|c| c.is_alphabetic() || " ()（）。，,.…¡!¿?、".contains(c))
            || (field == "token"
                && v.split_whitespace().count() >= 3
                && v.split_whitespace().all(|word| {
                    word.chars().all(char::is_alphabetic)
                        || word.bytes().all(|b| b.is_ascii_digit())
                })))
        && (v.contains(' ')
            || !v.is_ascii()
            || v.eq_ignore_ascii_case(field)
            || matches!(
                v,
                "Clave" | "tecla" | "Senha" | "Contraseña" | "Password" | "Passphrase"
            ))
    {
        return true;
    }
    if declaration(before)
        && ((field.ends_with("_PASSPHRASE")
            && v.starts_with("pack.")
            && v.ends_with("_passphrase"))
            || (field.starts_with("HEADER_") && v.starts_with("x-") && field_name(v)))
    {
        return true;
    }
    if field == "signature" && v.contains('/') && before.trim_end_matches('"').ends_with("=> (") {
        return true;
    }
    let head = before.trim_end();
    if !field.eq_ignore_ascii_case("key") {
        return false;
    }
    if field == "Key"
        && v == "key"
        && bounded(&text[..name.start], "", 512).0.contains("enum ")
        && after.starts_with(',')
    {
        return true;
    }
    if declaration(head)
        && v.strip_suffix('=').is_some_and(field_name)
        && after.contains(".find(key)")
    {
        return true;
    }
    if (declaration(head) || head.ends_with('(') && head.contains("function ")) && field_name(v) {
        // An adjacent use as a storage slot or a configuration path gives
        // evidence beyond a generic variable called "key".
        let (_, tail) = bounded("", &text[end..], 1024);
        if tail.contains(&format!("getItem({field})"))
            || tail.contains(&format!("setItem({field},"))
            || (sep.contains("&str") && v.starts_with("gateway.") && head.contains("impl "))
            || (sep.contains("&str") && head.contains("const NAMESPACE: &str") && v.contains('-'))
        {
            return true;
        }
    }
    if field != "key" {
        return false;
    }
    if sep.contains(':') && !sep.contains(']') {
        return property(v, head, after);
    }
    if !sep.contains('=') || !field_name(v) {
        return false;
    }
    if head.to_ascii_lowercase().ends_with("where") && setting_query(&text[..name.start]) {
        return true;
    }
    if head.ends_with('[') && sep.starts_with(']') {
        let receiver = last_word(head.trim_end_matches('[')).to_ascii_lowercase();
        return !receiver.is_empty()
            && ![
                "auth",
                "headers",
                "credentials",
                "secrets",
                "wallet",
                "config",
                "env",
            ]
            .iter()
            .any(|s| receiver.contains(s));
    }
    if declaration(head) && after.contains("[key]") {
        return true;
    }
    if before.contains("///") && after.trim_start().starts_with(", value=") {
        return true;
    }
    // JSX attributes, but not a literal inside a tag's string property.
    head.rsplit_once('<').is_some_and(|(_, tag)| {
        !tag.is_empty()
            && tag.starts_with(|c: char| c.is_ascii_alphabetic())
            && !tag.contains('>')
            && after.contains('>')
    })
}

fn unquoted(field: &str, v: &str, before: &str, sep: &str, after: &str) -> bool {
    if sep.contains(':')
        && v.strip_prefix('!').is_some_and(field_name)
        && after.trim_start().starts_with(',')
        && before.trim_end().ends_with(['{', ','])
        && after.contains(':')
    {
        return true;
    }
    if (field.starts_with("MIN_") || field.starts_with("SHORTEST_"))
        && declaration(before)
        && v.parse::<u32>().is_ok()
    {
        return true;
    }
    if sep.contains(':') && (v == "//" || v == "[]" && after.starts_with('\x60')) {
        return true;
    }
    if field == "-key"
        && v == "value"
        && (comment(before) || before.ends_with('\x60') && after.starts_with('\x60'))
    {
        return true;
    }
    if field == "key"
        && sep.contains(':')
        && after.trim_start().starts_with('}')
        && (before.contains("k:") || before.contains("onClick"))
        && (v.ends_with('!') || v.starts_with('C') && v[1..].parse::<u8>().is_ok())
    {
        return true;
    }
    if v == "string"
        && after.trim_start().strip_prefix('|').is_some_and(|tail| {
            tail.trim_start().starts_with("null") || tail.trim_start().starts_with("undefined")
        })
    {
        return true;
    }
    if v == "{}" && before.contains("format!(") {
        return true;
    }
    if field == "key" && declaration(before) && after.starts_with(';') {
        return v
            .split_once('+')
            .is_some_and(|(lhs, rhs)| field_name(lhs) && field_name(rhs));
    }
    false
}

fn property(v: &str, head: &str, after: &str) -> bool {
    if v == "value"
        && head.contains("arguments")
        && head.contains('{')
        && after.trim_start().starts_with('}')
    {
        return true;
    }
    if head.ends_with('{')
        && v.split(':').all(field_name)
        && next_field(after, "level").is_some()
        && after.contains("title:")
    {
        return true;
    }
    if matches!(v, "none" | "optional" | "required")
        && (next_field(after, "keywords").is_some() || after.trim_start().starts_with('|'))
    {
        return true;
    }
    if (v
        .strip_prefix("last")
        .unwrap_or(v)
        .trim_end_matches(['m', 'h', 'd', 'w'])
        .parse::<u32>()
        .is_ok()
        || matches!(v, "permanent" | "custom"))
        && ["hours", "getRange", "labelKey"]
            .iter()
            .any(|name| next_field(after, name).is_some())
    {
        return true;
    }
    if matches!(v, "name" | "id" | "sha256") && head.contains("path:") && head.contains("what:") {
        return true;
    }
    if after.trim_start().starts_with("as const,") && after.contains("icon:") {
        return true;
    }
    if !field_name(v) {
        return false;
    }
    if next_field(after, "present").is_some_and(|s| s.starts_with("true") || s.starts_with("false"))
        && v.contains('_')
        && v.bytes().all(|c| c.is_ascii_uppercase() || c == b'_')
    {
        return true;
    }
    // A plain JSON credential may itself have a human-readable label.
    // Require a UI object literal or a recognizable schema here.
    if head.ends_with(['{', ','])
        && ["label", "labelKey", "color", "text", "custom", "icon"]
            .iter()
            .any(|name| next_field(after, name).is_some() && after.contains(&format!("{name}:")))
    {
        return true;
    }
    if head.contains("KeyboardEvent(") && next_field(after, "code").is_some() {
        return true;
    }
    // When a setter takes a member expression there is no literal value to
    // inspect in records::scan. The header name itself is still public.
    if v.starts_with("x-")
        && let Some(rhs) = next_field(after, "value")
        && let Some((path, _)) = rhs.split_once([',', '}'])
        && path.contains('.')
        && path.trim().split('.').all(field_name)
    {
        return true;
    }
    if head.ends_with(',')
        && next_field(after, "last_seen_ms").is_some()
        && after.contains(&format!("get(\"{v}\")"))
    {
        return true;
    }
    if comment(head) && head.contains(".open(") && after.trim_start().starts_with("});") {
        return true;
    }
    let kind = next_field(after, "kind").or_else(|| {
        let value = next_field(after, "value")?.strip_prefix('"')?;
        let (_, tail) = value.split_once('"')?;
        next_field(tail, "kind")
    });
    if kind.is_some_and(|s| {
        ["string", "boolean", "number"].iter().any(|ty| {
            s.strip_prefix('"')
                .and_then(|s| s.strip_prefix(ty))
                .is_some_and(|rest| rest.starts_with('"'))
        })
    }) && (after.contains("default") || after.contains("\"value\""))
    {
        return true;
    }
    if head.ends_with("///") && after.contains("value=") {
        return true;
    }
    false
}

fn setting_query(before: &str) -> bool {
    let lower = bounded(before, "", 2048).0.trim_end().to_ascii_lowercase();
    if let Some(sql) = lower.strip_suffix("where") {
        let statement = sql.rsplit(';').next().unwrap_or("");
        let table = statement
            .rsplit_once("update ")
            .and_then(|(_, rest)| {
                let mut words = rest.split_whitespace();
                let table = words.next()?;
                (words.next() == Some("set")).then_some(table)
            })
            .or_else(|| statement.rsplit_once("from ").map(|(_, name)| name.trim()))
            .unwrap_or("");
        if (table.ends_with("settings") || table.ends_with("store") || table.starts_with("store"))
            && field_name(table)
            && !["token", "secret", "password", "auth", "key", "credential"]
                .iter()
                .any(|w| table.contains(w))
        {
            return true;
        }
    }

    false
}
