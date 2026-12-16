#!/usr/bin/env bash
# 拉取最新 LiteLLM 价目表并更新内置快照与 SNAPSHOT_DATE。
# 发版流水线（.github/workflows/release.yml）和本地手动刷新共用此脚本。
set -euo pipefail

ROOT="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")/.." && pwd)"
URL="https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json"
OUT_GZ="$ROOT/crates/tw-pricing/data/model_prices.json.gz"
TABLE_RS="$ROOT/crates/tw-pricing/src/table.rs"
TODAY="$(date -u +%Y-%m-%d)"

TMP_JSON="$(mktemp)"
trap 'rm -f "$TMP_JSON"' EXIT

echo "正在拉取最新 LiteLLM 价目表: $URL"
curl --fail --silent --show-error --location --max-time 60 "$URL" -o "$TMP_JSON"

python3 - "$TMP_JSON" <<'PY'
import json, sys
path = sys.argv[1]
with open(path, "rb") as f:
    data = json.load(f)
if not isinstance(data, dict):
    raise SystemExit("价目表顶层不是 JSON 对象")
priced = sum(
    1 for v in data.values()
    if isinstance(v, dict) and isinstance(v.get("input_cost_per_token"), (int, float))
)
if priced < 1000:
    raise SystemExit(f"带价格的模型数量异常偏少: {priced}")
print(f"校验通过：共 {len(data)} 条记录，其中 {priced} 个模型带价格")
PY

# 同一份价目表应生成相同字节。临时文件名和下载时间不能让 CI 误判数据变更。
gzip -9 -n -c "$TMP_JSON" > "$OUT_GZ"

python3 - "$TABLE_RS" "$TODAY" <<'PY'
import re, sys
path, today = sys.argv[1], sys.argv[2]
with open(path, "r", encoding="utf-8") as f:
    content = f.read()
updated, count = re.subn(
    r'pub const SNAPSHOT_DATE: &str = "\d{4}-\d{2}-\d{2}";',
    f'pub const SNAPSHOT_DATE: &str = "{today}";',
    content,
    count=1,
)
if count != 1:
    raise SystemExit(f"未能在 {path} 中定位 SNAPSHOT_DATE")
with open(path, "w", encoding="utf-8") as f:
    f.write(updated)
print(f"已更新 SNAPSHOT_DATE = {today}")
PY
