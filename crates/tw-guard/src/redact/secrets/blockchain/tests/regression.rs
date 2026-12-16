use super::*;

/// A hit in the tool result alone cannot protect JSON-encoded call arguments.
fn assert_wire_value(text: &str, value: &str) {
    let set = RuleSet::defaults();
    let args = serde_json::json!({"command":text}).to_string();
    let input = serde_json::json!({"input":[
        {"type":"function_call_output","call_id":"c1","output":text},
        {"type":"function_call","name":"edit","call_id":"c2","arguments":args}
    ]})
    .to_string();
    let (sent, ledger) = crate::redact::flow::replace(
        crate::policy::Mode::Enforce,
        &set,
        input.clone().into(),
        &Ledger::new(Scheme::SECRET),
        crate::redact::flow::Shape::Generate(tw_dialect::ir::Dialect::Responses),
    );
    let raw = std::str::from_utf8(&sent).unwrap();
    assert!(
        input.contains(value) && !raw.contains(value),
        "{text} => {raw}"
    );
    let parsed: serde_json::Value = serde_json::from_str(raw).unwrap();
    let _: serde_json::Value =
        serde_json::from_str(parsed["input"][1]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(restore(raw, &ledger), input, "{text}");
}

#[test]
fn sdk_pairs_and_typed_literals_are_protected_in_both_layers() {
    for field in [
        "api_key",
        "X-MBX-APIKEY",
        "OK-ACCESS-PASSPHRASE",
        "X-BAPI-SIGN",
        "X-Auth-Signature",
        "POLY_API_KEY",
        "privateKey",
        "X-API-KEY",
    ] {
        for call in [
            "headers.put",
            "req.headers.setValue",
            "client.Headers.TryAddWithoutValidation",
            "setHeader",
            "headers.set",
            "Client",
        ] {
            for v in ["opaqueAlpha37", "short"] {
                assert_wire_value(&format!(r#"{call}("{field}", "{v}")"#), v);
            }
        }
    }
    for name in [
        "walletpk",
        "walletPK",
        "wallet_pk",
        "WALLET_PK",
        "signerPK",
        "signerpk",
    ] {
        assert_wire_value(&format!(r#"{name} = "opaqueAlpha37""#), "opaqueAlpha37");
    }
    for code in [
        r#"let pk: Key32 = "VALUE";"#,
        r#"const privateKey: string = 'VALUE';"#,
        r#"const apiKey = prod ? "VALUE" : "otherAlpha37";"#,
        r#"const apiKey = prod ? "otherAlpha37" : "VALUE";"#,
        r#"const apiKey = prod ? process.env.KEY : "VALUE";"#,
        r#"const t = { key: "VALUE", label: "primary" };"#,
        r#"const t = { key: "VALUE", present: true };"#,
        r#"headers["key"] = "VALUE""#,
        r#"headers.put("key", "VALUE")"#,
        r#"const x = messages({ apiKey: "VALUE" })"#,
        r#"const key = "VALUE"; send(key);"#,
        r#"const secret = "VALUE"; touch(secret);"#,
        r#"fields = ["key", "name"]; headers.put("api_key","VALUE")"#,
    ] {
        assert_wire_value(&code.replace("VALUE", "opaqueAlpha37"), "opaqueAlpha37");
    }
}

#[test]
fn syntax_in_tool_output_is_preserved() {
    for code in [
        r#"let first = ask_hidden("Passphrase: ")?; if confirm { bail!("too short"); }"#,
        "passphrase: string | null, newPassphrase: string | null",
        r#"use aws_sigv4::sign::v4;"#,
        r#"let signature = ["thoughtSignature", "thought_signature"]
              .iter().find_map(read);"#,
        r#"let v = format!("api_key: {}", source);"#,
        r#"const row = <Item key="settings" />;"#,
        "const state = fixture(); state[key] = 'visible';",
        "const key = \"sidebarVisible\"; const current = state[key];",
        "const key=row.label+index;",
        "SELECT value FROM system_settings WHERE key = 'setup.initialized'",
        r#"{"key":"API_BASE_URL","present":true}"#,
        r#"{"auth":["key","account"],"key":"required","keywords":[]}"#,
        "const columns = [{ key: 'model_id', label: T('model') }];",
        "export const labels = messages({apiKey: \"API key\", wrongPassphrase: \"同步口令不正确。\"});",
        r#"const fields = ["api_key", "status"];"#,
        r#"keys = ("key", "status")"#,
        "Review authorization, version2Features and visibility before release.",
        "S3_ACCESS_KEY_ID: ${S3_ACCESS_KEY_ID:?S3_ACCESS_KEY_ID is required}",
    ] {
        assert_code_preserved(code);
    }
}

#[test]
fn test_symbols_are_not_unchecksummed_accounts() {
    let name = format!("Test{}", "A".repeat(39));
    for s in [
        format!(r#"\nfunc {name}(t *testing.T) {{}}"#),
        format!("{name}();"),
        format!("=== RUN   {name}\n--- PASS: {name} (0.01s)"),
    ] {
        assert_code_preserved(&s);
    }
    for s in [
        name.clone(),
        format!("account: {name}"),
        format!("recv({name})"),
    ] {
        assert_eq!(scan_plain(&s, &RuleSet::defaults()).len(), 1, "{s}");
    }
}

#[test]
fn headers_and_environment_records_keep_their_names_in_either_order() {
    let value = "opaqueAlpha37";
    for field in [
        "api_key",
        "X-API-KEY",
        "signature",
        "passphrase",
        "AUTH_TOKEN",
        "DB_PASSWORD",
        "privateKey",
        "KEY",
    ] {
        for template in [
            r#"{"name":"FIELD","value":"DATA"}"#,
            r#"{"key":"FIELD","type":"string","value":"DATA"}"#,
            r#"{"value":"DATA","id":2,"key":"FIELD"}"#,
            r#"{header:'FIELD', value:'DATA'}"#,
            r#"headers = [["First", "one"], ["FIELD", "DATA"]]"#,
            r#"headers = [('First', 'one'), ('Other', 'two'), ('FIELD','DATA')]"#,
        ] {
            let text = template.replace("FIELD", field).replace("DATA", value);
            let hits = scan_plain(&text, &RuleSet::defaults());
            assert_eq!(hits.len(), 1, "{text}");
            assert_eq!(&text[hits[0].bytes.clone()], value, "{text}");
            assert_wire_value(&text, value);
        }
    }
    for (text, rule) in [
        (
            r#"{"value":"Bearer opaqueAlpha37","name":"Authorization"}"#,
            "auth-header-credential",
        ),
        (
            r#"{"key":"X-API-KEY","value":"opaqueAlpha37"}"#,
            "exchange-credential",
        ),
        (
            r#"{"name":"api\u005fkey","value":"opaqueAlpha37"}"#,
            "exchange-credential",
        ),
        (
            r#"{"name":"AUTH_TOKEN","value":"opaqueAlpha37"}"#,
            "config-assignment",
        ),
    ] {
        let hits = scan(text, &RuleSet::only(&[rule]));
        assert_eq!(hits.len(), 1, "{text}");
        assert_eq!(&text[hits[0].bytes.clone()], value);
        assert!(scan(text, &RuleSet::none()).is_empty());
        assert_wire_value(text, value);
    }
    for text in [
        r#"[{"name":"api_key"},{"value":"version2Features"}]"#,
        r#"{"name":"token","body":{"value":"version2Features"}}"#,
        r#"{"name":"region","value":"version2Features"}"#,
        r#"{"name":"AUTH_TOKEN","value":"$TOKEN"}"#,
        r#"{"key":"X-API-KEY","value":"$API_KEY"}"#,
    ] {
        assert_code_preserved(text);
    }
}

#[test]
fn config_initializers_and_escaped_lines_keep_protecting_literal_values() {
    for text in [
        r#"const token: string = "VALUE";"#,
        r#"const AUTH_TOKEN = isProd ? 'VALUE' : fallback;"#,
        r#"const accessToken = isProd ? env.CREDENTIAL : 'VALUE';"#,
        r#"const DB_PASSWORD = process.env.DB_PASSWORD ?? 'VALUE';"#,
        r#"const token = cfg.token || 'VALUE';"#,
        r#"let passphrase = "VALUE" + suffix;"#,
        r#"signature := "VALUE""#,
        r#"const cfg={token: "VALUE", label:"primary"}"#,
        r#"headers.put("token", "VALUE")"#,
        r#"[["signature","VALUE"]]"#,
        r#"curl --header "AUTH_TOKEN: VALUE""#,
        r#"\nAuthorization: Bearer VALUE\n"#,
        r#"\nkey: VALUE\n"#,
        r#"\tpassword: VALUE\n"#,
        r#"\nDB_PASSWORD=VALUE\n"#,
        "// \x60password\x60: \x60VALUE\x60",
        "// \x60password\x60：VALUE",
        "password: //VALUE",
        "if seed == 0 { seed = 'VALUE' }",
        "SELECT * FROM auth_store WHERE key='VALUE'",
    ] {
        assert_wire_value(&text.replace("VALUE", "opaqueAlpha37"), "opaqueAlpha37");
    }
    assert_wire_value(
        r#"export const ui = messages({title:"Form"}); const cfg = { passphrase: "two sensitive words" };"#,
        "two sensitive words",
    );
}

#[test]
fn empty_examples_and_storage_names_are_not_assignments() {
    for text in [
        "// Filters \x60key:value\x60 and \x60-key:value\x60",
        "/** \x60key:\x60、\x60\"key\":\x60、\x60'key':\x60 */\nconst next = \x60keep me\x60;",
        "/// [\x60sign\x60]：SigV4",
        "if seed == 0 {\n\tseed = 1234\n}",
        r#"\n\tif seed == 0 {\n\t\tseed = 1234\n\t}"#,
        "DELETE FROM store_items WHERE key='display_mode'",
        "UPDATE system_settings SET value = $1 WHERE key = 'setup.initialized'",
        "function useRange(key = 'date-range') { return localStorage.getItem(key) }",
        r#"{"key":"language","kind":"string","label":"Language","value":"zh"}"#,
        r#"{"key":"language","value":"default","kind":"string"}"#,
        r#"headers.push(json!({"key":"x-api-key","value": auth.credential}));"#,
        "/// SHA-256 of an empty file\nconst EMPTY: &str = \"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\";",
        "pub enum Scope { Key = \"key\", User = \"user\" }",
        "let key = \"metadata=\"; let pos = header.find(key);",
        "const key = items.name+index;",
    ] {
        assert_code_preserved(text);
    }
}

#[test]
fn only_local_filenames_and_engineering_checksums_are_exempt() {
    let uuid = sample("uuid").unwrap().hits[0].1.clone();
    let hex = rnd(9, 64, HEX);
    for s in [
        format!("capture_id: {uuid}"),
        format!("command_id: {uuid}"),
        format!("/tmp/results/{uuid}.json"),
        format!("/tmp/images/{uuid}.png"),
        format!("bundle_hash={hex}"),
        format!("snapshot_hash: {hex}"),
        format!("computedHash: {hex}"),
        format!("{hex}  package.tar.gz"),
        format!(r#"{{"sha256":{{"linux-x64":"{hex}"}}}}"#),
    ] {
        assert_code_preserved(&s);
    }
    for s in [
        format!("https://example.invalid/path/{uuid}.json"),
        format!("private_key: {uuid}"),
        format!("order_id: {uuid}"),
    ] {
        assert_wire_value(&s, &uuid);
    }
    for s in [
        format!("pin_sha256={hex}"),
        format!("transaction_sha256={hex}"),
        format!("password_sha256={hex}"),
        format!("image_hash=0x{hex}"),
        format!("private_key={hex}  package.tar.gz"),
        format!(r#"{{"sha256":{{"private_key":"{hex}"}}}}"#),
    ] {
        assert_wire_value(&s, &hex);
    }
}

#[test]
fn tools_preserve_numeric_arguments_and_protect_header_values_in_place() {
    let args = serde_json::json!({
        "seed":42, "key": ["ui", "data"],
        "headers": [["Content-Type","text/plain"],["signature","opaqueAlpha37"]],
        "env":[{"value":"opaqueBeta42", "name":"DB_PASSWORD"}],
        "command": "headers.put(\"api_key\", \"opaqueGamma58\")"
    });
    let body = serde_json::json!({"input":[{
        "type":"function_call","call_id":"c1","name":"edit","arguments":args.to_string()
    }]})
    .to_string();
    let (sent, ledger) = crate::redact::flow::replace(
        crate::policy::Mode::Enforce,
        &RuleSet::defaults(),
        body.clone().into(),
        &Ledger::new(Scheme::SECRET),
        crate::redact::flow::Shape::Generate(tw_dialect::ir::Dialect::Responses),
    );
    let raw = std::str::from_utf8(&sent).unwrap();
    let doc: serde_json::Value = serde_json::from_str(raw).unwrap();
    let updated: serde_json::Value =
        serde_json::from_str(doc["input"][0]["arguments"].as_str().unwrap()).unwrap();
    assert_eq!(updated["seed"], args["seed"]);
    assert_eq!(updated["key"], args["key"]);
    assert_eq!(updated["headers"][0], args["headers"][0]);
    assert_eq!(updated["headers"][1][0], "signature");
    assert_eq!(updated["env"][0]["name"], "DB_PASSWORD");
    for v in ["opaqueAlpha37", "opaqueBeta42", "opaqueGamma58"] {
        assert!(!raw.contains(v), "{raw}");
    }
    assert_eq!(restore(raw, &ledger), body);
}

#[test]
fn ambiguous_display_values_require_evidence_from_the_same_object() {
    assert_code_preserved(r#"export const labels = messages({token: "Message 123 please"});"#);
    assert_code_preserved(r#"{"name":"key","kind":"string","label":"Setting","value":"language"}"#);
    for text in [
        r#"{"name":"key","value":"language"}"#,
        r#"{"headers":[{"name":"key","kind":"string","label":"Setting","value":"language"}]}"#,
        r#"{"name":"api_key","kind":"string","label":"Setting","value":"language"}"#,
        r#"[{"kind":"string","label":"Setting"},{"name":"key","value":"language"}]"#,
    ] {
        assert_wire_value(text, "language");
    }
    assert_wire_value(
        r#"const cfg = { token: "Message 123 please" };"#,
        "Message 123 please",
    );
    assert_wire_value(
        r#"export const labels = messages({token: "opaqueAlpha37"});"#,
        "opaqueAlpha37",
    );
}
