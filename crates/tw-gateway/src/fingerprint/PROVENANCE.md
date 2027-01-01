# Numeric reference data

Thanks to [Ikaleio and the Dubias contributors](https://github.com/Ikaleio/dubias) for the public number challenge, methodology and reference data (MIT, see LICENSE). ThinkWatch uses its own classifier. It does not import the SDK or execute upstream code.

The offline snapshot contains only model IDs, number sequences and revision metadata. To regenerate, download unified_reference.jsonl and unified_bank.json from the [2026-12-30 data revision](https://github.com/Ikaleio/dubias/tree/7e6a518b8ef95dff2d58f3967196028d0667e605/data), then run `python3 generate.py unified_reference.jsonl unified_bank.json` with zstd installed.

Frequency, positional bins, ending digits and transitions are standardized and weighted before a regularized within-class covariance solve. The top three scores measure standard deviations above the mean similarity among enrolled models. They are neither calibrated Dubias probabilities nor proof of model identity. Routing, context and sampling all affect the result.
