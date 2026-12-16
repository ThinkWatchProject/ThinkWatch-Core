//! Flat header and environment records. Both orders of the name and value
//! properties are common. Never pair across an object, array or expression.

use super::{
    Hit, OnceLock, Range, Regex, RuleSet, acceptable, builtin_hit, field_rule, inside, names,
};

fn properties() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(concat!(
            r#"[{,]\s*["']?([a-zA-Z0-9_-]+)["']?\s*:\s*"#,
            r#"(?:"((?:[^"\\]|\\.)*)"|'((?:[^'\\]|\\.)*)'|true|false|null|-?[0-9]+)"#,
        ))
        .expect("credential record properties")
    })
}

/// Return positions of labels so the generic key rule cannot mask a header
/// name in place of its value. The original text is never normalized in place.
pub(super) fn scan(
    text: &str,
    set: &RuleSet,
    strings: Option<&[Range<usize>]>,
    out: &mut Vec<Hit>,
) -> Vec<usize> {
    let mut labels = Vec::new();
    if !text.contains('{') || !text.contains(',') || !text.contains(['v', 'V']) {
        return labels;
    }
    let mut prev = 0;
    let mut label = None;
    let mut value = None;
    let mut string_setting = false;
    let mut display_label = false;
    let mut named = false;
    let mut headers = false;
    for fields in properties().captures_iter(text) {
        let property = fields.get(0).unwrap();
        if property.as_str().starts_with('{') || !text[prev..property.start()].trim().is_empty() {
            label = None;
            value = None;
            string_setting = false;
            display_label = false;
            let (prefix, _) = super::super::syntax::window(&text[..property.start()], "");
            headers = prefix.to_ascii_lowercase().contains("headers");
        }
        prev = property.end();
        let range = fields.get(2).or_else(|| fields.get(3)).map(|m| m.range());
        let field = fields[1].to_ascii_lowercase();
        match field.as_str() {
            "key" | "name" | "header" => {
                named = field == "name";
                label = range;
            }
            "value" => value = range,
            "kind" => {
                string_setting = range.is_some_and(|r| &text[r] == "string");
                continue;
            }
            "label" => {
                display_label = range.is_some_and(|r| !r.is_empty());
                continue;
            }
            _ => continue,
        }
        let (Some(l), Some(v)) = (&label, &value) else {
            continue;
        };
        if strings.is_some_and(|ss| !inside(ss, l.clone()) || !inside(ss, v.clone()))
            || !text[prev..].trim_start().starts_with([',', '}'])
        {
            continue;
        }
        let raw = &text[l.clone()];
        let decoded;
        let name = if raw.contains('\\') {
            decoded = crate::locate::unescape(raw);
            &decoded
        } else {
            raw
        };
        let Some(id) = names()
            .captures(name)
            .and_then(|c| c.name("name"))
            .filter(|m| m.len() == name.len())
            .and_then(|_| field_rule(name))
        else {
            continue;
        };
        labels.push(l.start);
        let mut r = v.clone();
        if id == "auth-header-credential"
            && let Some((scheme, rest)) = text[r.clone()].split_once(char::is_whitespace)
            && super::super::place::SCHEMES
                .iter()
                .any(|s| s.eq_ignore_ascii_case(scheme))
        {
            r.start = r.end - rest.trim_start().len();
        }
        // The generic property "key" can name a UI setting. Require both
        // schema markers in this object and a short column-like identifier.
        let setting = !headers
            && named
            && name == "key"
            && string_setting
            && display_label
            && super::super::syntax::field_name(&text[r.clone()]);
        if !setting && set.is_on(id) && acceptable(id, name, &text[r.clone()]) {
            out.push(builtin_hit(id, r));
        }
        label = None;
        value = None;
    }
    labels
}
