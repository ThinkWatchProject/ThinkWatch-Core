//! Wallet encodings, opaque trading credentials, and blockchain identifiers.
//!
//! Format candidates are validated before use. UUIDs, raw hex and public addresses
//! deliberately cover identifiers as well as keys; they are not evidence of theft.
//! Context rules replace literal values, including recovery material without a
//! recognisable encoding. All spans stay inside JSON strings.

use std::ops::Range;
use std::sync::OnceLock;

use bech32::FromBase32;
use regex::Regex;
use sha2::{Digest, Sha256, Sha512};

use super::super::rules::{Hit, RuleSet, builtin_hit, json_string_spans};
use super::crypto::{base58, base58_alphabet, base58check};

mod identifiers;
mod records;

pub(in crate::redact) const IDS: &[&str] = &[
    "uuid",
    "crypto-hex-key",
    "crypto-solana-key",
    "crypto-sui-key",
    "crypto-stellar-key",
    "crypto-xrp-seed",
    "crypto-address",
    "crypto-secret-field",
    "exchange-credential",
    "crypto-keystore",
    "crypto-rpc-key",
];

pub(in crate::redact) fn on(set: &RuleSet) -> bool {
    IDS.iter().any(|id| set.is_on(id)) || extra_fields(set)
}

fn extra_fields(set: &RuleSet) -> bool {
    set.is_on("config-assignment") || set.is_on("auth-header-credential")
}

fn shapes() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(concat!(
        r"(?i:[0-9a-f]{8}(?:-[0-9a-f]{4}){3}-[0-9a-f]{12}|(?:0x)?[0-9a-f]{64}|0x[0-9a-f]{40}|[0-9a-f]{32})",
        r"|(?i:suiprivkey1[023456789acdefghjklmnpqrstuvwxyz]{59}|(?:bc1|tb1)[023456789acdefghjklmnpqrstuvwxyz]{11,87})",
        r"|[SG][A-Z2-7]{55}|[123456789ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz]{25,112}"
    )).expect("wallet candidate regex"))
}

fn names() -> &'static Regex {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(&format!("(?P<name>{})(?:$|[^a-zA-Z0-9_])", concat!(
        r"(?i:[a-z0-9_.-]*(?:private[_-]?key(?:[_-]?(?:bytes|hex))?|secret[_-]?key(?:[_-]?(?:bytes|hex))?|secret[_-]?uri|keypair|api[_-]?key|api[_-]?secret|access[_-]?key(?:[_-]?id)?|wallet[_-]?secret|key[_-]?secret|passphrase|mnemonic|seed(?:[_-]?(?:phrase|hex|bytes))?|recovery[_-]?(?:phrase|seed|codes?|shares?)|backup[_-]?(?:codes?|shares?)|mpc[_-]?share|totp[_-]?secret|signature|ciphertext|keystore|api[_-]?memo|api[_-]?sign|password|secret|otp|key|sign|memo|pk))",
        r"|(?i:x-mbx-apikey|ok-access-(?:key|passphrase|sign)|x-bapi-(?:api-key|sign)|cb-access-(?:key|passphrase|sign)|kc-api-(?:key|passphrase|sign)|access-(?:key|passphrase|sign)|x-mexc-apikey|x-gemini-(?:apikey|payload|signature)|x-bm-(?:key|sign)|x-phemex-access-token|x-auth(?:-signature)?|x-wallet-auth|poly_(?:api_key|passphrase|signature|builder_api_key|builder_passphrase|builder_signature)|relayer_api_key|api-sign)",
        r"|(?i:[a-z0-9_.-]*(?:passwd|pwd|token)|[nrt]?(?:proxy-)?authorization)",
        r"|助记词密码|私钥|助记词|种子短语|恢复短语|恢复码|备份份额"
    ))).expect("credential field regex"))
}

/// Context parsing is also run on decoded JSON strings. This recognises escaped
/// labels and nested JSON without ever replacing a JSON number or delimiter.
/// Raw JSON field assignments are scanned separately and limited to string values.
pub(in crate::redact) fn scan(
    text: &str,
    set: &RuleSet,
    json: bool,
    spans: Option<&[Range<usize>]>,
    out: &mut Vec<Hit>,
) {
    if !on(set) {
        return;
    }
    let mut context_hits = Vec::new();
    if json {
        let owned;
        let ss = if let Some(spans) = spans {
            spans
        } else {
            owned = json_string_spans(text);
            &owned
        };
        scan_json(text, set, ss, false, out, &mut context_hits);
    } else {
        scan_shapes(text, None, set, out);
        if set.is_on("crypto-solana-key") {
            arrays(text, None, out);
        }
        context(text, set, None, &mut context_hits);
    }
    // Prefer a complete, replacing format/saved-secret hit over its field hit.
    // Partial matches and record-only rules must never expose the rest of a value.
    if context_hits.is_empty() {
        return;
    }
    let mut cover: Vec<Range<usize>> = out
        .iter()
        .filter(|h| !set.records(&h.rule))
        .map(|h| h.bytes.clone())
        .collect();
    cover.sort_by_key(|r| r.start);
    let mut merged: Vec<Range<usize>> = Vec::new();
    for r in cover {
        if let Some(last) = merged.last_mut()
            && r.start <= last.end
        {
            last.end = last.end.max(r.end);
        } else {
            merged.push(r);
        }
    }
    for h in context_hits {
        let k = merged.partition_point(|r| r.start <= h.bytes.start);
        if k == 0 || merged[k - 1].end < h.bytes.end {
            out.push(h);
        }
    }
}

// A tool call can contain a second JSON document in its arguments string.
// Parse just this extra level, so its quotes, numbers and structural delimiters
// are never treated as part of a command. Keep offsets in the original body.
fn scan_json(
    text: &str,
    set: &RuleSet,
    ss: &[Range<usize>],
    nested: bool,
    out: &mut Vec<Hit>,
    context_hits: &mut Vec<Hit>,
) {
    // Real JSON fields. Their values can be strings; the textual scan below
    // also covers JSON/config documents pasted inside a chat string.
    context(text, set, Some(ss), context_hits);
    for s in ss {
        let raw = &text[s.clone()];
        let outer = Some((&text[..s.start], &text[s.end..]));
        let mut hits = Vec::new();
        if !raw.contains('\\') {
            scan_shapes(raw, outer, set, &mut hits);
            if set.is_on("crypto-solana-key") {
                arrays(raw, None, &mut hits);
            }
            for mut h in hits.drain(..) {
                h.bytes = s.start + h.bytes.start..s.start + h.bytes.end;
                out.push(h);
            }
            context(raw, set, None, &mut hits);
            for mut h in hits {
                h.bytes = s.start + h.bytes.start..s.start + h.bytes.end;
                context_hits.push(h);
            }
        } else {
            let literal = crate::locate::Literal::new(text, s.clone());
            let decoded = crate::locate::unescape(raw);
            if !nested
                && decoded.trim_start().starts_with(['{', '['])
                && text[..s.start - 1]
                    .trim_end()
                    .strip_suffix(':')
                    .is_some_and(|prefix| prefix.trim_end().ends_with("\"arguments\""))
                && serde_json::from_str::<serde::de::IgnoredAny>(&decoded).is_ok()
            {
                let mut fields = Vec::new();
                scan_json(
                    &decoded,
                    set,
                    &json_string_spans(&decoded),
                    true,
                    &mut hits,
                    &mut fields,
                );
                for (source, destination) in [(hits, &mut *out), (fields, &mut *context_hits)] {
                    for mut hit in source {
                        hit.bytes = literal.raw_at(hit.bytes.start)..literal.raw_at(hit.bytes.end);
                        destination.push(hit);
                    }
                }
                continue;
            }
            // A JSON key may itself use Unicode escapes. Match its decoded
            // spelling while keeping the value span in the original JSON.
            if text
                .get(s.end + 1..)
                .is_some_and(|tail| tail.trim_start().starts_with(':'))
                && names()
                    .captures(&decoded)
                    .and_then(|c| c.name("name"))
                    .is_some_and(|m| m.start() == 0 && m.end() == decoded.len())
                && let Some(id) = field_rule(&decoded).filter(|id| set.is_on(id))
                && let Some((r, _, true)) = value(text, s.clone(), true)
                && inside(ss, r.clone())
                && acceptable(id, &decoded, &crate::locate::unescape(&text[r.clone()]))
            {
                context_hits.push(builtin_hit(id, r));
            }
            scan_shapes(&decoded, outer, set, &mut hits);
            if set.is_on("crypto-solana-key") {
                arrays(&decoded, None, &mut hits);
            }
            for mut h in hits.drain(..) {
                h.bytes = literal.raw_at(h.bytes.start)..literal.raw_at(h.bytes.end);
                out.push(h);
            }
            context(&decoded, set, None, &mut hits);
            embedded_commands(&decoded, set, &mut hits);
            for mut h in hits {
                h.bytes = literal.raw_at(h.bytes.start)..literal.raw_at(h.bytes.end);
                context_hits.push(h);
            }
        }
    }
}

/// JSON pasted as text (including tool output) may itself contain commands.
fn embedded_commands(text: &str, set: &RuleSet, out: &mut Vec<Hit>) {
    if !text.trim_start().starts_with(['{', '['])
        || !text.contains('\\')
        || serde_json::from_str::<serde::de::IgnoredAny>(text).is_err()
    {
        return;
    }
    for span in json_string_spans(text) {
        let raw = &text[span.clone()];
        if !raw.contains('\\') {
            continue;
        }
        let decoded = crate::locate::unescape(raw);
        let mut inner = Vec::new();
        context(&decoded, set, None, &mut inner);
        if !inner.is_empty() {
            let literal = crate::locate::Literal::new(text, span);
            for mut h in inner {
                h.bytes = literal.raw_at(h.bytes.start)..literal.raw_at(h.bytes.end);
                out.push(h);
            }
        }
    }
}

fn scan_shapes(text: &str, outer: Option<(&str, &str)>, set: &RuleSet, out: &mut Vec<Hit>) {
    if !IDS[..7].iter().any(|id| set.is_on(id)) {
        return;
    }
    for m in shapes().find_iter(text) {
        if !boundary(text.as_bytes(), m.start(), m.end()) {
            continue;
        }
        let t = m.as_str();
        let id = if uuid(t) {
            "uuid"
        } else if hex_key(t) {
            "crypto-hex-key"
        } else if set.is_on("crypto-solana-key") && solana(t) {
            "crypto-solana-key"
        } else if set.is_on("crypto-sui-key")
            && t.get(..11)
                .is_some_and(|p| p.eq_ignore_ascii_case("suiprivkey1"))
            && sui(t)
        {
            "crypto-sui-key"
        } else if set.is_on("crypto-stellar-key") && stellar(t, 18 << 3) {
            "crypto-stellar-key"
        } else if set.is_on("crypto-xrp-seed") && xrp_seed(t) {
            "crypto-xrp-seed"
        } else if set.is_on("crypto-address") && address(t, &text[..m.start()], &text[m.end()..]) {
            "crypto-address"
        } else {
            continue;
        };
        if !set.is_on(id) {
            continue;
        }
        if matches!(id, "uuid" | "crypto-hex-key") {
            // Only an entire scalar can inherit its enclosing JSON key. Inner
            // documents, log lines and source code supply their own context.
            let (before, after) = outer
                .filter(|_| t.len() == text.len())
                .unwrap_or((&text[..m.start()], &text[m.end()..]));
            if identifiers::engineering_value(t, before, after) {
                continue;
            }
        }
        out.push(builtin_hit(id, m.range()));
    }
}

fn inside(ss: &[Range<usize>], r: Range<usize>) -> bool {
    let k = ss.partition_point(|s| s.start <= r.start);
    k > 0 && r.end <= ss[k - 1].end
}

fn word(c: u8) -> bool {
    c.is_ascii_alphanumeric() || c == b'_'
}
fn boundary(b: &[u8], s: usize, e: usize) -> bool {
    (s == 0 || !word(b[s - 1])) && (e == b.len() || !word(b[e]))
}

fn uuid(t: &str) -> bool {
    let b = t.as_bytes();
    (b.len() == 32 && b.iter().all(u8::is_ascii_hexdigit))
        || (b.len() == 36
            && b.iter().enumerate().all(|(i, c)| {
                if matches!(i, 8 | 13 | 18 | 23) {
                    *c == b'-'
                } else {
                    c.is_ascii_hexdigit()
                }
            }))
}
fn hex_key(t: &str) -> bool {
    let t = t
        .strip_prefix("0x")
        .or_else(|| t.strip_prefix("0X"))
        .unwrap_or(t);
    t.len() == 64 && t.bytes().all(|c| c.is_ascii_hexdigit())
}

/// A Solana keypair is seed || public key. Signatures have the same length and
/// alphabet, so derive the Ed25519 public half instead of trusting length.
fn solana(t: &str) -> bool {
    if !(86..=88).contains(&t.len()) {
        return false;
    }
    let Some(v) = base58(t.as_bytes()).filter(|v| v.len() == 64) else {
        return false;
    };
    solana_bytes(&v)
}

fn solana_bytes(v: &[u8]) -> bool {
    if v.len() != 64 {
        return false;
    }
    let h = Sha512::digest(&v[..32]);
    let mut scalar = [0u8; 32];
    scalar.copy_from_slice(&h[..32]);
    let public = curve25519_dalek::edwards::EdwardsPoint::mul_base_clamped(scalar).compress();
    public.as_bytes()[..] == v[32..]
}
fn arrays(text: &str, strings: Option<&[Range<usize>]>, out: &mut Vec<Hit>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"\[\s*[0-9]{1,3}(?:\s*,\s*[0-9]{1,3}){63}\s*\]").expect("Solana array regex")
    });
    for m in re.find_iter(text) {
        if strings.is_some_and(|ss| !inside(ss, m.range())) {
            continue;
        }
        if serde_json::from_str::<Vec<u8>>(m.as_str()).is_ok_and(|v| solana_bytes(&v)) {
            out.push(builtin_hit("crypto-solana-key", m.range()));
        }
    }
}

fn sui(t: &str) -> bool {
    let Ok((hrp, data, variant)) = bech32::decode(t) else {
        return false;
    };
    if hrp != "suiprivkey" || variant != bech32::Variant::Bech32 {
        return false;
    }
    Vec::<u8>::from_base32(&data).is_ok_and(|v| v.len() == 33 && matches!(v[0], 0..=2))
}
fn stellar(t: &str, version: u8) -> bool {
    if t.len() != 56 {
        return false;
    }
    let mut v = Vec::new();
    let (mut acc, mut bits) = (0u32, 0u32);
    for c in t.bytes() {
        let n = match c {
            b'A'..=b'Z' => c - b'A',
            b'2'..=b'7' => c - b'2' + 26,
            _ => return false,
        };
        acc = (acc << 5) | u32::from(n);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            v.push((acc >> bits) as u8);
        }
    }
    if v.len() != 35 || v[0] != version {
        return false;
    }
    let mut crc = 0u16;
    for &b in &v[..33] {
        crc ^= u16::from(b) << 8;
        for _ in 0..8 {
            crc = if crc & 0x8000 != 0 {
                (crc << 1) ^ 0x1021
            } else {
                crc << 1
            };
        }
    }
    v[33..] == crc.to_le_bytes()
}
const XRP: &[u8] = b"rpshnaf39wBUDNEGHJKLM4PQRST7VWXYZ2bcdeCg65jkm8oFqi1tuvAxyz";
fn xrp(t: &str) -> Option<Vec<u8>> {
    let mut v = base58_alphabet(t.as_bytes(), XRP)?;
    if v.len() < 5 {
        return None;
    }
    let sum = v.split_off(v.len() - 4);
    (Sha256::digest(Sha256::digest(&v))[..4] == sum).then_some(v)
}
fn xrp_seed(t: &str) -> bool {
    (t.starts_with('s') && (29..=31).contains(&t.len()))
        && xrp(t).is_some_and(|v| {
            (v.len() == 17 && v[0] == 0x21) || (v.len() == 19 && v[..3] == [0x01, 0xe1, 0x4b])
        })
}
fn address(t: &str, before: &str, after: &str) -> bool {
    if t.len() == 42
        && (t.starts_with("0x") || t.starts_with("0X"))
        && t.as_bytes()[2..].iter().all(u8::is_ascii_hexdigit)
    {
        return true;
    }
    if stellar(t, 6 << 3) {
        return true;
    }
    if t.starts_with('r')
        && (25..=35).contains(&t.len())
        && xrp(t).is_some_and(|v| v.len() == 21 && v[0] == 0)
    {
        return true;
    }
    if t.get(..3)
        .is_some_and(|p| p.eq_ignore_ascii_case("bc1") || p.eq_ignore_ascii_case("tb1"))
        && let Ok((hrp, data, variant)) = bech32::decode(t)
        && (hrp == "bc" || hrp == "tb")
        && !data.is_empty()
    {
        let ver = data[0].to_u8();
        if let Ok(p) = Vec::<u8>::from_base32(&data[1..]) {
            return (ver == 0 && variant == bech32::Variant::Bech32 && matches!(p.len(), 20 | 32))
                || ((1..=16).contains(&ver)
                    && variant == bech32::Variant::Bech32m
                    && (2..=40).contains(&p.len()));
        }
    }
    if t.len() == 111
        && let Some(v) = base58check(t.as_bytes())
    {
        const V: [u32; 10] = [
            0x0488b21e, 0x043587cf, 0x049d7cb2, 0x0295b43f, 0x04b24746, 0x02aa7ed3, 0x044a5262,
            0x024289ef, 0x045f1cf6, 0x02575483,
        ];
        if v.len() == 78
            && V.contains(&u32::from_be_bytes(v[..4].try_into().unwrap()))
            && matches!(v[45], 2 | 3)
        {
            return true;
        }
    }
    if (26..=35).contains(&t.len())
        && base58check(t.as_bytes())
            .is_some_and(|v| v.len() == 21 && matches!(v[0], 0 | 5 | 0x6f | 0xc4 | 0x41))
    {
        return true;
    }
    // Solana/Sui legacy 32-byte public keys have no checksum. This is an
    // intentionally broad privacy shape, not a verified account or private key.
    (32..=44).contains(&t.len())
        && base58(t.as_bytes()).is_some_and(|v| v.len() == 32)
        && !function_name(t, before, after)
}

fn function_name(name: &str, before: &str, after: &str) -> bool {
    let (before, after) = super::syntax::window(before, after);
    let head = before.trim_end();
    if name.starts_with("Test")
        && ["=== RUN", "--- PASS:", "--- FAIL:", "--- SKIP:"]
            .iter()
            .any(|marker| head.ends_with(marker))
    {
        return true;
    }
    let Some(args) = after.trim_start().strip_prefix('(') else {
        return false;
    };
    // A call statement, including calls in escaped diffs. Do not exempt a
    // bare address followed by an arbitrary parenthesized note.
    if args.trim_start().starts_with(");")
        && (before.trim().is_empty()
            || before.ends_with(char::is_whitespace)
            || head.ends_with(['.', ';', '{', '}', '"', '\'']))
    {
        return true;
    }
    matches!(
        super::syntax::last_word(head),
        "func" | "fn" | "function" | "def"
    )
}

fn normalized(t: &str) -> String {
    t.chars()
        .filter(|&c| c != '_' && c != '-')
        .flat_map(char::to_lowercase)
        .collect()
}

fn field_id(name: &str) -> Option<&'static str> {
    let n = normalized(name);
    let leaf = n.rsplit('.').next().unwrap_or(&n);
    if [
        "okaccess", "cbaccess", "kcapi", "access", "xbapi", "xgemini", "xbm", "poly",
    ]
    .iter()
    .any(|s| leaf.starts_with(s))
        || matches!(
            leaf,
            "xauth" | "xauthsignature" | "xwalletauth" | "xphemexaccesstoken"
        )
    {
        return Some("exchange-credential");
    }
    if leaf == "keystore" {
        return Some("crypto-keystore");
    }
    if leaf == "ciphertext" {
        return Some("crypto-keystore");
    }
    if [
        "privatekey",
        "privatekeybytes",
        "privatekeyhex",
        "secretkey",
        "secretkeybytes",
        "secretkeyhex",
        "secreturi",
        "keypair",
        "seed",
        "seedhex",
        "seedbytes",
        "walletsecret",
        "keysecret",
        "passphrase",
        "mnemonic",
        "seedphrase",
        "recoveryphrase",
        "recoverycode",
        "recoverycodes",
        "recoveryshare",
        "recoveryshares",
        "backupcode",
        "backupcodes",
        "backupshare",
        "backupshares",
        "mpcshare",
        "totpsecret",
    ]
    .iter()
    .any(|s| leaf.ends_with(s))
        // Preserve even all-lowercase wallet aliases. Only an actual file
        // extension, not the suffix of a variable, identifies an Android APK.
        || (leaf.ends_with("pk") && !n.ends_with(".apk"))
        || matches!(
            leaf,
            "pk" | "seed"
                | "私钥"
                | "助记词"
                | "种子短语"
                | "恢复短语"
                | "助记词密码"
                | "恢复码"
                | "备份份额"
        )
    {
        return Some("crypto-secret-field");
    }
    // Opaque API keys/secrets and signed authentication values have no reliable
    // universal length, prefix or alphabet. Literal assignment is the evidence.
    if [
        "apikey",
        "apisecret",
        "accesskey",
        "accesskeyid",
        "secret",
        "signature",
        "apisign",
        "apimemo",
    ]
    .iter()
    .any(|s| leaf.ends_with(s))
        || matches!(
            leaf,
            "key"
                | "sign"
                | "otp"
                | "memo"
                | "password"
                | "xauth"
                | "xauthsignature"
                | "xwalletauth"
        )
        || [
            "okaccess", "cbaccess", "kcapi", "access", "xbapi", "xgemini", "xbm", "poly",
        ]
        .iter()
        .any(|s| leaf.starts_with(s))
        || leaf == "xphemexaccesstoken"
    {
        return Some("exchange-credential");
    }
    None
}

fn field_rule(name: &str) -> Option<&'static str> {
    let lower = name.to_ascii_lowercase();
    if matches!(lower.as_str(), "authorization" | "proxy-authorization") {
        return Some("auth-header-credential");
    }
    if !matches!(lower.as_str(), "x-phemex-access-token")
        && ["token", "passwd", "pwd"]
            .iter()
            .any(|s| lower.ends_with(s))
    {
        return super::assign::name_ends_right(name).then_some("config-assignment");
    }
    field_id(name).or_else(|| super::assign::name_ends_right(name).then_some("config-assignment"))
}

fn acceptable(id: &str, name: &str, v: &str) -> bool {
    literal_value(v)
        && match id {
            "config-assignment" => !v.contains(['\r', '\n']) && super::assign::credential(name, v),
            "auth-header-credential" => super::credible(v, 12),
            _ => true,
        }
}

fn context(text: &str, set: &RuleSet, strings: Option<&[Range<usize>]>, out: &mut Vec<Hit>) {
    if !IDS[7..10].iter().any(|id| set.is_on(id)) && !extra_fields(set) {
        if set.is_on("crypto-rpc-key") {
            rpc(text, strings, out);
        }
        return;
    }
    let b = text.as_bytes();
    let record_labels = records::scan(text, set, strings, out);
    let mut labels = super::syntax::translation_tables(text).peekable();
    let mut seen = 0;
    for cap in names().captures_iter(text) {
        let m = cap.name("name").expect("field capture");
        if m.start() < seen || !boundary(b, m.start(), m.end()) {
            continue;
        }
        // A literal JSON escape can be joined to the field name in a
        // command fragment, even after decoding its enclosing document.
        let escaped = text[..m.start()].ends_with('\\') && m.as_str().starts_with(['n', 'r', 't']);
        let name = m.start() + usize::from(escaped)..m.end();
        let field = &text[name.clone()];
        let Some(id) = field_rule(field).filter(|id| set.is_on(id)) else {
            continue;
        };
        if name.start > 0 && b[name.start - 1] == b'$' {
            continue;
        }
        // Direct Authorization headers are handled by place::header, which
        // also preserves the scheme and validates the token alphabet.
        if id == "auth-header-credential" {
            if escaped && strings.is_none() {
                super::place::header(text, name.start, name.end, out);
            }
            continue;
        }
        if let Some(ss) = strings {
            let k = ss.partition_point(|s| s.start <= name.start);
            if k == 0
                || ss[k - 1].start != name.start
                || ss[k - 1].end != name.end
                || b.get(name.end) != Some(&b'"')
                || !text
                    .get(name.end + 1..)
                    .is_some_and(|tail| tail.trim_start().starts_with([':', ',']))
            {
                continue;
            }
        } else if super::syntax::declaration(super::syntax::window(&text[..name.start], "").0)
            && let Some(branches) = conditional(&text[name.end..])
        {
            for span in branches.into_iter().flatten() {
                let r = name.end + span.start..name.end + span.end;
                if acceptable(id, field, &text[r.clone()]) {
                    out.push(builtin_hit(id, r));
                }
            }
            continue;
        }
        let config = id == "config-assignment";
        let Some((mut r, end, quoted)) = value(text, name.clone(), config) else {
            if config && escaped && strings.is_none() {
                seen = super::assign::after_name(text, name, out, &mut 0, false);
            }
            continue;
        };
        if quoted && record_labels.binary_search(&r.start).is_ok() {
            continue;
        }
        if !quoted && super::syntax::expression(field, &text[r.clone()], &text[r.end..]) {
            continue;
        }
        if quoted && method_signature(text, name.clone(), r.clone(), end) {
            continue;
        }
        while labels.peek().is_some_and(|range| range.end <= name.start) {
            labels.next();
        }
        let translation = strings.is_none()
            && labels
                .peek()
                .is_some_and(|range| range.contains(&name.start));
        if super::syntax::metadata(text, name.clone(), r.clone(), end, quoted, translation) {
            continue;
        }
        // Bitstamp's X-Auth value has a scheme followed by the API key.
        let n = normalized(field);
        if n == "xauth" && !quoted && text[r.clone()].eq_ignore_ascii_case("BITSTAMP") {
            let from = b[r.end..]
                .iter()
                .position(|c| !c.is_ascii_whitespace())
                .map(|n| r.end + n);
            if let Some(from) = from {
                let to = b[from..]
                    .iter()
                    .position(|c| c.is_ascii_whitespace() || b"\"'`\\,;".contains(c))
                    .map_or(b.len(), |n| from + n);
                r = from..to;
            }
        }
        // Plain recovery phrases commonly appear without quotes. Stop at code
        // delimiters and escaped newlines too: a type declaration inside a
        // nested tool result must not consume the rest of that result.
        if !quoted
            && !text[r.clone()].starts_with(['[', '{'])
            && (n.ends_with("mnemonic")
                || n.ends_with("phrase")
                || matches!(n.as_str(), "助记词" | "恢复短语" | "种子短语"))
        {
            r.end = text[r.start..]
                .find([
                    '\n', '\r', '\\', ',', ';', '"', '\'', '`', '(', ')', '[', ']', '{', '}', '<',
                    '>',
                ])
                .map_or(text.len(), |e| r.start + e);
            r.end = r.start + text[r.clone()].trim_end().len();
        }
        if strings.is_some_and(|ss| !inside(ss, r.clone())) {
            continue;
        }
        // Short numeric lookup keys in logs commonly identify a pool entry.
        // Quoted values and explicit credential labels still protect short secrets.
        if n == "key"
            && !quoted
            && r.len() < 8
            && text[r.clone()].bytes().all(|c| c.is_ascii_digit())
        {
            continue;
        }
        // A small integer beside the generator's state in a serialized
        // training checkpoint is a random seed. Keep standalone seeds,
        // quoted secrets, byte arrays and explicit wallet fields protected.
        if !quoted
            && matches!(n.as_str(), "seed" | "randomseed" | "rngseed")
            && text[r.clone()].parse::<u32>().is_ok()
            && (n != "seed"
                || super::syntax::numeric_seed_default(&text[..name.start])
                || next_field(&text[end..], "state").is_some_and(|v| v.starts_with('{')))
        {
            continue;
        }
        seen = end.max(r.end);
        let header =
            field.contains('-') || field.starts_with("POLY_") || field.starts_with("RELAYER_");
        if acceptable(id, field, &text[r.clone()])
            && (quoted || header || bare_literal(&text[r.clone()]))
        {
            out.push(builtin_hit(id, r));
        }
    }
    if set.is_on("crypto-rpc-key") {
        rpc(text, strings, out);
    }
}

/// An initializer with a simple conditional can contain two different literal
/// secrets. Leave the condition and any variable references untouched.
fn conditional(rhs: &str) -> Option<[Option<Range<usize>>; 2]> {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(concat!(
            r"^\s*(?::[\w.:<> ]+)?=\s*[\w.!]+\s*",
            r#"(?:\?\s*("(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|[\w.]+)\s*:\s*|(?:\|\||\?\?)\s*)"#,
            r#"("(?:[^"\\\n]|\\.)*"|'(?:[^'\\\n]|\\.)*'|[\w.]+)"#,
        ))
        .expect("conditional initializer")
    });
    let cap = re.captures(rhs)?;
    Some([1, 2].map(|n| {
        let m = cap.get(n)?;
        m.as_str()
            .starts_with(['"', '\''])
            .then(|| m.start() + 1..m.end() - 1)
    }))
}

/// A literal following a field/header name. Quoted values may contain spaces,
/// Unicode and escaped characters. Arrays/objects are allowed only when the
/// caller proves the entire span is inside a JSON string (text pasted into chat).
fn value(text: &str, name: Range<usize>, quoted_only: bool) -> Option<(Range<usize>, usize, bool)> {
    let b = text.as_bytes();
    let mut i = name.end;
    let quoted_name = name.start.checked_sub(1).is_some_and(|before| {
        matches!(b[before], b'"' | b'\'' | b'`') && b.get(i) == Some(&b[before])
    });
    if matches!(b.get(i), Some(b'"' | b'\'' | b'`')) {
        i += 1;
    }
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    let indexed = b.get(i) == Some(&b']');
    if indexed {
        i += 1;
    }
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    let comma = b.get(i) == Some(&b',');
    let (before, _) = super::syntax::window(&text[..name.start], "");
    // The final backtick of an inline example such as <code>key:</code>
    // closes the example. Never read across the next paragraph for a value.
    if b.get(i + 1) == Some(&b'\x60')
        && b.get(name.end) != Some(&b'\x60')
        && before
            .rsplit_once('\x60')
            .is_some_and(|(_, prefix)| prefix.trim_matches(['-', ' ', '?', '\'', '"']).is_empty())
    {
        return None;
    }
    if b.get(name.end) == Some(&b'\x60')
        && super::syntax::documentation(&text[name.clone()], before, &text[i..], indexed)
    {
        return None;
    }
    match b.get(i) {
        _ if text[i..].starts_with('：') => i += "：".len(),
        Some(b':') if b.get(i + 1) == Some(&b':') => return None,
        Some(b':') if b.get(i + 1) == Some(&b'=') => i += 2,
        Some(b':') if before.ends_with("\x24{") && b.get(i + 1) == Some(&b'?') => return None,
        Some(b':') if super::syntax::declaration(before) => {
            // Skip the type, but still inspect an initializer on the same line.
            let (_, after) = super::syntax::bounded("", &text[i + 1..], 512);
            let ty = after.get(..after.find(['=', ';', '\n', '\r'])?)?;
            if !after[ty.len()..].starts_with('=') || ty.contains(['"', '\'', '{', '}']) {
                return None;
            }
            i += ty.len() + 2;
        }
        Some(b':') if indexed || super::syntax::condition(before) => {
            return None;
        }
        Some(b':' | b'=') => i += 1,
        // Header setters and tuples use a quoted name, followed by a comma.
        // A variable in print(key, "label") is not a credential assignment.
        Some(b',') if quoted_name && !indexed => i += 1,
        _ => return None,
    }
    if matches!(b.get(i), Some(b'=' | b'~' | b'>')) {
        return None;
    }
    while b.get(i).is_some_and(u8::is_ascii_whitespace) {
        i += 1;
    }
    // The quote following "Passphrase: " in a prompt closes the prompt.
    // It does not open a password stretching to the next string literal.
    if !quoted_name
        && before.ends_with(['"', '\'', '\x60'])
        && b.get(i) == before.as_bytes().last()
        && text[i + 1..]
            .trim_start()
            .starts_with([')', ',', ';', ']', '}'])
    {
        return None;
    }
    if matches!(b.get(i), Some(b'|' | b'>')) {
        return yaml_block(text, i).map(|r| {
            let end = r.end;
            (r, end, true)
        });
    }
    let start;
    let end;
    let quoted = matches!(b.get(i), Some(b'"' | b'\'' | b'`'));
    // Bare config assignments already use assign::after_name, including its
    // linear-time .env and URL handling. Never rescan a repeated token= chain.
    if quoted_only
        && !quoted
        && !before
            .trim_end_matches(['\'', '"'])
            .split_whitespace()
            .next_back()
            .is_some_and(|s| matches!(s, "-H" | "--header"))
    {
        return None;
    }
    if let Some(&q @ (b'"' | b'\'' | b'`')) = b.get(i) {
        start = i + 1;
        i = start;
        while i < b.len() && b[i] != q {
            if b[i] == b'\\' {
                i += 1;
            }
            i += 1;
        }
        if i >= b.len() {
            return None;
        }
        end = i;
        i += 1;
    } else if matches!(b.get(i), Some(b'[' | b'{')) {
        start = i;
        // serde verifies the structure and a bounded lexical walk finds the end.
        let mut stream =
            serde_json::Deserializer::from_slice(&b[i..]).into_iter::<serde_json::Value>();
        stream.next()?.ok()?;
        end = i + stream.byte_offset();
        i = end;
    } else {
        start = i;
        while b
            .get(i)
            .is_some_and(|c| !c.is_ascii_whitespace() && !b",;\"'`\\]}&#".contains(c))
        {
            i += 1;
        }
        end = i;
        if text[start..end].contains(['(', ')', '[', '{', '<', '>']) {
            return None;
        }
    }
    let mut after = i;
    while b.get(after).is_some_and(|c| matches!(c, b' ' | b'\t')) {
        after += 1;
    }
    if comma && !super::syntax::credential_pair(&text[..name.start], &text[name], &text[i..]) {
        return None;
    }
    if quoted && b.get(after) == Some(&b'+') && super::credible(&text[start..end], 8) {
        return Some((start..end, i, true));
    }
    // Concatenations, calls, templates, property expressions are code.
    if b.get(after).is_some_and(|c| b"+%([.$".contains(c))
        || (text[start..end].starts_with('[') && text[i..].trim_start().starts_with('.'))
    {
        return None;
    }
    Some((start..end, i, quoted))
}

pub(super) fn next_field<'a>(after: &'a str, expected: &str) -> Option<&'a str> {
    Some(
        after
            .trim_start()
            .strip_prefix(',')?
            .trim_start()
            .trim_start_matches(['"', '\'', '\\'])
            .strip_prefix(expected)?
            .trim_start_matches(['"', '\'', '\\'])
            .trim_start()
            .strip_prefix(':')?
            .trim_start(),
    )
}

fn method_signature(text: &str, name: Range<usize>, value: Range<usize>, end: usize) -> bool {
    let field = &text[name.clone()];
    if !field.eq_ignore_ascii_case("signature") && !field.eq_ignore_ascii_case("TypeSignature") {
        return false;
    }
    let v = &text[value];
    let (before, after) = super::syntax::window(&text[..name.start], &text[end..]);
    let record = before.rsplit(['{', '}']).next().unwrap_or("");
    if field.eq_ignore_ascii_case("TypeSignature") {
        return record.contains("Signature") && (record.contains("$$") || record.contains(')'));
    }
    // A signature in an authentication header can contain punctuation too.
    // Require a typed function declaration or accompanying method metadata.
    let has_type = next_field(after, "TypeSignature").is_some();
    v.split_once('(').is_some_and(|(head, args)| {
        args.contains(')') && (head.split_whitespace().count() >= 2 || has_type)
    }) || (record.contains("$$") && has_type)
}

/// Preserve the first content line's indentation so a pasted YAML block remains
/// valid after replacement. Stop at the next field rather than hiding its value.
fn yaml_block(text: &str, marker: usize) -> Option<Range<usize>> {
    let line_start = text[..marker].rfind('\n').map_or(0, |i| i + 1);
    let indent = text[line_start..marker]
        .bytes()
        .take_while(|b| matches!(b, b' ' | b'\t'))
        .count();
    let newline = marker + text[marker..].find('\n')?;
    if !text[marker + 1..newline]
        .trim()
        .bytes()
        .all(|b| b"+-123456789".contains(&b))
    {
        return None;
    }
    let mut at = newline + 1;
    let mut first = None;
    let mut end = at;
    while at < text.len() {
        let next = text[at..].find('\n').map_or(text.len(), |n| at + n);
        let line = &text[at..next];
        let spaces = line
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        if !line.trim().is_empty() {
            if spaces <= indent {
                break;
            }
            first.get_or_insert(at + spaces);
            end = next;
        }
        at = next.saturating_add(1);
    }
    first.map(|start| start..end)
}

fn placeholder(v: &str) -> bool {
    let lower = v.to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "changeme"
            | "change_me"
            | "example"
            | "placeholder"
            | "redacted"
            | "dummy"
            | "sample"
            | "todo"
    ) || lower.starts_with("your_")
        || lower.starts_with("your-")
        || (v.len() >= 3 && v.bytes().all(|c| matches!(c, b'x' | b'X' | b'*')))
}

fn literal_value(v: &str) -> bool {
    let v = v.trim();
    if v.is_empty()
        || placeholder(v)
        || matches!(
            v,
            "…" | "tw-…" | "sk-…" | "tw-your-api-key-here" | "skip_thought_signature_validator"
        )
    {
        return false;
    }
    if v.starts_with('$')
        || (v.starts_with('<') && v.ends_with('>'))
        || v.contains("process.env")
        || v.contains("os.getenv")
        || v.contains("${")
        || v.contains("{{")
    {
        return false;
    }
    if matches!(
        v,
        "null" | "None" | "true" | "false" | "string" | "str" | "undefined"
    ) {
        return false;
    }
    // Numeric arrays/keystores are validated by `value`; literal phrases and
    // all-letter passphrases must be protected as well as random-looking keys.
    !v.is_empty() && !v.contains("env(") && !v.contains("getenv(")
}

fn bare_literal(v: &str) -> bool {
    if matches!(
        v,
        "u8" | "u16"
            | "u32"
            | "u64"
            | "u128"
            | "usize"
            | "i8"
            | "i16"
            | "i32"
            | "i64"
            | "i128"
            | "isize"
            | "f32"
            | "f64"
    ) {
        return false;
    }
    // An unquoted identifier is a variable reference. Actual opaque keys normally
    // mix character classes; quoted passphrases have no alphabet restriction.
    v.starts_with(['[', '{'])
        || v.bytes().all(|c| c.is_ascii_digit())
        || v.contains(' ')
        || !v.is_ascii()
        || (v.bytes().any(|c| c.is_ascii_digit()) && v.bytes().any(|c| c.is_ascii_alphabetic()))
        || v.bytes().any(|c| b"+/=!@#^".contains(&c))
}

fn rpc(text: &str, strings: Option<&[Range<usize>]>, out: &mut Vec<Hit>) {
    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(concat!(
        r"(?i:https?://(?:[a-z0-9-]+\.)?(?:infura\.io/v3/|g\.alchemy\.com/v2/|quiknode\.pro/)[a-z0-9_%+~.-]+",
        r"|https?://(?:[a-z0-9-]+\.)?helius-rpc\.com/\?api-key=[a-z0-9_%+~.-]+)"
    )).expect("RPC key URL regex"));
    for m in re.find_iter(text) {
        let t = m.as_str();
        let at = if let Some(i) = t.find("api-key=") {
            i + 8
        } else {
            t.rfind('/').unwrap() + 1
        };
        let r = m.start() + at..m.end();
        if !r.is_empty()
            && strings.is_none_or(|ss| inside(ss, r.clone()))
            && literal_value(&text[r.clone()])
        {
            out.push(builtin_hit("crypto-rpc-key", r));
        }
    }
}

#[cfg(test)]
pub(in crate::redact) mod tests;
