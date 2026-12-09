# 内置价目表快照说明

- **数据来源**：`https://raw.githubusercontent.com/BerriAI/litellm/main/model_prices_and_context_window.json`（MIT License）
- **发版自动刷新**：`.github/workflows/release.yml` 中的 `pricing-snapshot` 任务会在每次发版前运行 `scripts/refresh-pricing.sh`，自动拉取最新 LiteLLM 价目表、校验并通过 `cargo test -p tw-pricing`，再分发给所有平台构建任务，确保所有平台产物内置同一份最新快照。
- **本地手动刷新**：执行 `bash scripts/refresh-pricing.sh` 即可同步更新 `model_prices.json.gz` 与 `crates/tw-pricing/src/table.rs` 中的 `SNAPSHOT_DATE`。
- **运行期自动刷新**：服务运行期间也会定期从 `tw_pricing::UPDATE_URL` 拉取最新价目表并热更新内存中的 `PriceBook`。
