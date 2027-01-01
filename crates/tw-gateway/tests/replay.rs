//! 把 `tests/fixtures/` 里的语料全部回放一遍。
//!
//! **这个测试和别的都不一样**：它不验证某段代码的行为，它验证的是
//! 「我们对真实流量的理解没有变」。上游漂移和我们自己的回归，都会在
//! 这里表现为一条说清「录的是什么、现在是什么」的差异。

use std::path::Path;

use tw_gateway::fixture::{Fixture, replay};

fn load_all() -> Vec<(String, Fixture)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir(&dir) else {
        return out;
    };
    let mut paths: Vec<_> = rd
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "yaml"))
        .collect();
    // 顺序固定，否则失败信息每次都在换位置
    paths.sort();
    for p in paths {
        let text =
            std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("读不了 {}：{e}", p.display()));
        let f: Fixture = serde_yaml_ng::from_str(&text)
            .unwrap_or_else(|e| panic!("{} 不是一份合法的用例：{e}", p.display()));
        out.push((p.file_name().unwrap().to_string_lossy().to_string(), f));
    }
    out
}

#[test]
fn recorded_cases_are_safe_and_replay_the_expected_semantics() {
    use tw_guard::redact::rules::{BUILTINS, Kind, RuleSet, scan};

    let fixtures = load_all();
    assert!(!fixtures.is_empty(), "没有可回放的用例");
    let ids: Vec<_> = BUILTINS.iter().map(|b| b.id).collect();
    let rules = RuleSet::only(&ids);
    let mut bad = Vec::new();
    for (name, f) in fixtures {
        assert!(!f.note.trim().is_empty(), "{name} 没写来历");
        assert!(!f.name.trim().is_empty(), "{name} 没写名字");
        // 内网地址是示例。发现凭据只报规则名，避免把值写进 CI 日志。
        let dump = serde_yaml_ng::to_string(&f).unwrap();
        for hit in scan(&dump, &rules) {
            assert!(
                hit.rule.kind() == Kind::Internal,
                "{name} 里有凭据：{}",
                hit.rule.id()
            );
        }
        for d in replay(&f) {
            bad.push(format!("{name}（{}）：{d}", f.name));
        }
    }
    assert!(bad.is_empty(), "回放对不上：\n  {}", bad.join("\n  "));
}
