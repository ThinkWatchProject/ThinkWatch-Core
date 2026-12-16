//! Local exceptions to the two ambiguous shape rules. These never suppress
//! a saved-secret match, a header, or a credential assignment.

use super::normalized;

/// Accept only an adjacent label, not a mention elsewhere in a tool result.
/// The extra slashes are from JSON serialized inside a tool's argument.
fn label(before: &str) -> Option<&str> {
    let left = before
        .trim_end_matches(['"', '\'', '\x60', '\\'])
        .trim_end();
    let left = left
        .strip_suffix([':', '='])?
        .trim_end()
        .trim_end_matches(['"', '\'', '\x60', '\\']);
    let name = left
        .rsplit(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.')))
        .next()?;
    if left[..left.len() - name.len()].ends_with(['?', '&', '/']) {
        return None;
    }
    Some(name)
}

/// Only exempt the generic labels "id" and "run" in a recognizable tool
/// record. An order, transaction, user ID or opaque API identifier stays private.
fn tool_record(field: &str, after: &str) -> bool {
    let Some(rest) = after
        .trim_start_matches(['"', '\'', '\\', ' ', '\t'])
        .strip_prefix(',')
    else {
        return false;
    };
    let mut fields = rest.split(['}', '{', ']']).next().unwrap_or("").split(',');
    fn key(item: &str) -> Option<&str> {
        let (name, _) = item.split_once(':')?;
        let mut name = name.trim();
        while let Some(s) = name
            .strip_prefix("\\n")
            .or_else(|| name.strip_prefix("\\t"))
            .or_else(|| name.strip_prefix("\\r"))
        {
            name = s.trim_start();
        }
        Some(name.trim_matches(['"', '\'', '\\']))
    }
    match field {
        "run" => fields
            .take(2)
            .any(|item| matches!(key(item), Some("status" | "state"))),
        "id" => {
            fields.next().and_then(key) == Some("kind")
                && fields.next().and_then(key) == Some("model")
        }
        _ => false,
    }
}

fn generated_path(before: &str, after: &str) -> bool {
    if before.ends_with("codex-clipboard-") && after.starts_with(".png") {
        return true;
    }
    if before.ends_with(['/', '\\']) && file_extension(after) {
        let path = before
            .rsplit(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '<' | '>'))
            .next()
            .unwrap_or("");
        if !path.contains("://") && !path.contains(['?', '#', '=']) && !path.starts_with("//") {
            return true;
        }
    }
    let Some((_, path)) = before.rsplit_once(".codex/") else {
        return false;
    };
    if path.contains(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '?' | '=' | '#')) {
        return false;
    }
    (path.starts_with("visualizations/") && path.ends_with('/'))
        || (path.starts_with("sessions/")
            && path.contains("/rollout-")
            && path.ends_with('-')
            && after.starts_with(".jsonl"))
}

fn file_extension(after: &str) -> bool {
    let Some(suffix) = after.strip_prefix('.') else {
        return false;
    };
    let ext = suffix
        .split(|c: char| !c.is_ascii_alphanumeric())
        .next()
        .unwrap_or("");
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "png" | "jpg" | "jpeg" | "webp" | "json" | "jsonl" | "txt" | "log"
    )
}

/// Recognize sha256sum output and entries in a flat SHA-256 manifest.
/// Do not suppress a digest merely because the tool also mentions SHA-256.
fn checksum(before: &str, after: &str) -> bool {
    if let Some(file) = after
        .strip_prefix("  ")
        .or_else(|| after.strip_prefix(" *"))
    {
        let line = before.rsplit_once("\\n").map_or(before, |(_, s)| s);
        let line = line.rsplit('\n').next().unwrap_or("");
        let file = file
            .split(['\n', '\r', '\\', '"', '\''])
            .next()
            .unwrap_or("");
        if line.trim().is_empty()
            && file.rsplit_once('.').is_some_and(|(base, ext)| {
                !base.is_empty()
                    && !base.contains("://")
                    && !ext.is_empty()
                    && ext.len() <= 12
                    && ext.bytes().all(|c| c.is_ascii_alphanumeric())
            })
        {
            return true;
        }
    }
    // A platform-to-digest map is common in download manifests. Require an
    // enclosing sha256 key and no intervening object or array boundary.
    let Some((parent, entries)) = before.rsplit_once('{') else {
        return false;
    };
    if entries.contains(['}', '[', ']']) || label(parent) != Some("sha256") {
        return false;
    }
    label(before).is_some_and(|name| {
        let name = name.to_ascii_lowercase();
        name == "platform"
            || name.split(['-', '_']).any(|s| {
                matches!(
                    s,
                    "linux" | "apple" | "windows" | "darwin" | "macos" | "win32"
                )
            })
    })
}

pub(super) fn engineering_value(value: &str, before: &str, after: &str) -> bool {
    // Manifests can contain several platform entries before this one.
    if value.len() == 64 {
        let (left, right) = super::super::syntax::bounded(before, after, 1024);
        if checksum(left, right) {
            return true;
        }
        // Only exempt the public empty-file digest as a documented constant.
        // A bare digest or a credential assignment still receives protection.
        if value.eq_ignore_ascii_case(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855",
        ) && left
            .lines()
            .next_back()
            .is_some_and(|line| line.trim_start().starts_with("const "))
            && left
                .lines()
                .rev()
                .take(4)
                .any(|line| line.contains("SHA-256"))
        {
            return true;
        }
    }
    let (before, after) = super::super::syntax::window(before, after);
    if value.len() == 36
        && (generated_path(before, after)
            || (value.bytes().all(|b| b == b'0' || b == b'-') && after.starts_with("'::uuid")))
    {
        return true;
    }
    let Some(name) = label(before) else {
        return false;
    };
    if name.is_empty() || name.contains('.') {
        return false;
    }
    let field = normalized(name);
    if value.starts_with("0x") || value.starts_with("0X") {
        return false;
    }
    if value.len() == 64 {
        // Never infer a checksum from a bare hash, "0x" key or a transaction.
        return matches!(
            field.as_str(),
            "sha256"
                | "sha256sum"
                | "checksum"
                | "filechecksum"
                | "sourcehash"
                | "confighash"
                | "artifacthash"
                | "contenthash"
                | "filehash"
                | "computedhash"
                | "bundlehash"
                | "currenthash"
                | "imagehash"
                | "snapshothash"
                | "layouthash"
        ) || matches!(
            field.strip_suffix("sha256"),
            Some(
                "source"
                    | "artifact"
                    | "binary"
                    | "file"
                    | "layout"
                    | "image"
                    | "content"
                    | "input"
                    | "output"
                    | "config"
                    | "bundle"
                    | "archive"
                    | "manifest"
                    | "package"
                    | "snapshot"
                    | "build"
            )
        );
    }
    if value.len() == 32 && matches!(field.as_str(), "md5" | "filemd5" | "md5sum") {
        return true;
    }
    matches!(
        field.as_str(),
        "projectid"
            | "threadid"
            | "runid"
            | "taskid"
            | "jobid"
            | "snapshotid"
            | "actionid"
            | "observationid"
            | "captureid"
            | "commandid"
            | "callid"
            | "toolcallid"
    ) || tool_record(&field, after)
}
