//! Small, local syntax checks shared by assignment and wallet-field rules.
//! Only reject the candidate at hand. The next field can still hold a secret.

mod metadata;
pub(super) use metadata::{field_name, metadata};

/// Limit a lookaround to adjacent context even inside multi-MB tool output.
pub(super) fn window<'a>(before: &'a str, after: &'a str) -> (&'a str, &'a str) {
    bounded(before, after, 128)
}

pub(super) fn bounded<'a>(before: &'a str, after: &'a str, size: usize) -> (&'a str, &'a str) {
    let mut start = before.len().saturating_sub(size);
    let mut end = after.len().min(size);
    while !before.is_char_boundary(start) {
        start += 1;
    }
    while !after.is_char_boundary(end) {
        end -= 1;
    }
    (&before[start..], &after[..end])
}

/// The last token may immediately follow a JSON-escaped newline or tab.
pub(super) fn last_word(head: &str) -> &str {
    let word = head
        .rsplit(|c: char| !c.is_ascii_alphanumeric() && c != '_')
        .next()
        .unwrap_or("");
    if head[..head.len() - word.len()].ends_with('\\') {
        return word.strip_prefix(['n', 't', 'r']).unwrap_or(word);
    }
    word
}

/// In a ternary, the colon follows an expression rather than a property name.
/// Also cover a quoted operand at the end of a Python condition. The assignment
/// scanner works on the wire text, so a quote may have several escape layers.
pub(super) fn condition(before: &str) -> bool {
    let before = before
        .trim_end_matches(['"', '\'', '\x60', '\\'])
        .trim_end();
    before.ends_with('?') || before.ends_with("==") || before.ends_with("!=")
}

/// A declaration such as "let pk: Key32 = ..." can otherwise look like a
/// credential with a short alphanumeric value. Require the declaration keyword
/// and a type separator. An actual assignment still goes through the scanner.
pub(super) fn declaration(before: &str) -> bool {
    matches!(
        last_word(before.trim_end()),
        "let" | "const" | "var" | "pub" | "mut"
    )
}

/// A prefix/postfix increment or a member reference in a JS default parameter
/// is an expression, not a literal. Never infer this inside a quoted value.
pub(super) fn expression(name: &str, value: &str, after: &str) -> bool {
    let identifier = |s: &str| {
        s.as_bytes()
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
            && s.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    let counter = value
        .strip_prefix("++")
        .or_else(|| value.strip_suffix("++"))
        .or_else(|| value.strip_prefix("--"))
        .or_else(|| value.strip_suffix("--"));
    (matches!(name, "token" | "activeToken")
        && counter.is_some_and(|s| s.split('.').all(identifier))
        && (after.trim_start().starts_with([';', ',', ')'])
            || after.is_empty()
            || after.starts_with(['\n', '\r', '"'])
            || after.starts_with("\\n")))
        || (after
            .trim_start()
            .strip_prefix(')')
            .is_some_and(|s| s.trim_start().starts_with("=>"))
            && value.contains('.')
            && value.split('.').all(identifier))
}

/// Look at the container, not just the comma. Header setters vary between
/// SDKs. Preserve unknown two-argument calls for credential-specific names.
pub(super) fn credential_pair(before: &str, field: &str, after: &str) -> bool {
    let (before, after) = window(before, after);
    let head = before
        .trim_end_matches(['"', '\'', '\x60', '\\'])
        .trim_end();
    let Some(call) = head.strip_suffix(['(', '[']) else {
        return false;
    };
    let owner = call.trim_end_matches(['[', '(', ' ', '\t', '\n', '=', ':', '"', '\'', '\\', '&']);
    let method = last_word(owner).to_ascii_lowercase();
    let holder = owner
        .strip_suffix(last_word(owner))
        .unwrap_or("")
        .trim_end_matches('.');
    // A subsequent [name,value] tuple in a header collection does not have
    // the constructor or variable name immediately in front of it.
    if call
        .trim_end()
        .strip_suffix(',')
        .is_some_and(|list| list.trim_end().ends_with([']', ')']))
    {
        return true;
    }
    if method.ends_with("headers")
        || last_word(holder).to_ascii_lowercase().ends_with("headers")
        || matches!(
            method.replace('_', "").as_str(),
            "set"
                | "put"
                | "setvalue"
                | "insert"
                | "append"
                | "add"
                | "setheader"
                | "setrequestheader"
                | "addheader"
                | "withheader"
                | "header"
                | "tryaddwithoutvalidation"
        )
    {
        return true;
    }
    if after
        .trim_start()
        .strip_prefix(']')
        .is_some_and(|s| s.trim_start().starts_with(".iter("))
        || matches!(
            method.as_str(),
            "fields"
                | "names"
                | "columns"
                | "keys"
                | "labels"
                | "print"
                | "in"
                | "includes"
                | "contains"
                | "log"
                | "field_names"
                | "env_vars"
                | "extend"
                | "msg"
        )
    {
        return false;
    }
    let pair_end = after
        .trim_start_matches(['"', '\'', '\\'])
        .trim_start()
        .starts_with([')', ']']);
    if !pair_end {
        return false;
    }
    let specific = !matches!(
        field.to_ascii_lowercase().as_str(),
        "key" | "signature" | "sign" | "memo" | "seed" | "pk" | "device.key" | "node_signature"
    );
    if head.ends_with('[') {
        return specific || call.trim_end().ends_with('[');
    }
    specific || last_word(call.trim_end()).is_empty()
}

pub(super) fn translation_tables(text: &str) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    // Only consider the body of a messages(...) declaration. A separate
    // object literal in the same source file may contain real passwords.
    let mut tail = if text.contains("/i18n") || text.contains("export const") {
        text
    } else {
        ""
    };
    std::iter::from_fn(move || {
        let (_, body) = tail.split_once("messages(")?;
        let start = text.len() - body.len();
        let (labels, rest) = if body.starts_with(['\n', '\r']) {
            body.split_once("\n);")?
        } else {
            body.split_once(");")?
        };
        tail = rest;
        Some(start..start + labels.len())
    })
}

fn comment(before: &str) -> bool {
    let line = before.rsplit('\n').next().unwrap_or("").trim_start();
    line.starts_with("//") || line.starts_with('*') || line.starts_with("/*")
}

/// Distinguish a rustdoc link or a documented format from an assignment.
/// Backticks by themselves are not sufficient evidence to skip a literal.
pub(super) fn documentation(field: &str, before: &str, after: &str, indexed: bool) -> bool {
    let Some(tail) = after.strip_prefix([':', '：']) else {
        return false;
    };
    if !comment(before) {
        return false;
    }
    if indexed && before.ends_with("[\x60") || tail.starts_with(['\n', '\r']) {
        return true;
    }
    if before.contains(" /") && tail.starts_with("\x60{") {
        return true;
    }
    let (_, tail) = window("", tail);
    if let Some((literal, _)) = tail
        .trim_start()
        .strip_prefix('\x60')
        .and_then(|s| s.split_once('\x60'))
    {
        return literal.split_once(":<").is_some_and(|(prefix, fmt)| {
            prefix
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || c == b'-')
                && fmt.ends_with('>')
        });
    }
    tail.starts_with(|c: char| ('\u{4e00}'..='\u{9fff}').contains(&c))
        && (tail.contains(['，', '。', '、'])
            || matches!(field, "key" | "memo") && after.starts_with('：'))
}

pub(super) fn numeric_seed_default(before: &str) -> bool {
    let (before, _) = window(before, "");
    let Some((head, rest)) = before.rsplit_once('{') else {
        return false;
    };
    if !rest.replace("\\n", "").replace("\\t", "").trim().is_empty() {
        return false;
    }
    let mut words = head.split_whitespace().rev();
    words.next() == Some("0")
        && words.next() == Some("==")
        && words.next() == Some("seed")
        && words.next().is_some_and(|s| last_word(s) == "if")
}
