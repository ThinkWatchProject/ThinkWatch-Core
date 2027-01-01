"""Rebuild the offline numeric snapshot from a checked Dubias reference file."""
import collections
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys

raw = Path(sys.argv[1]).read_bytes()
bank = json.loads(Path(sys.argv[2]).read_bytes())
assert hashlib.sha256(raw).hexdigest() == bank["reference_sha256"]
groups = collections.defaultdict(list)
for line in raw.splitlines():
    batch = json.loads(line)
    for item in batch["samples"]:
        runs = re.split(r"[^\W\d_]+", item["text"])
        seq = max(([v for v in map(int, re.findall(r"[0-9]+", part)) if 1 <= v <= 355]
                   for part in runs), key=len)
        n = item["expected_count"]
        assert len(seq) >= max(80, (55*n+99)//100)
        groups[batch["model"]["id"]].append(seq[:n])
assert set(groups) == set(bank["robust"]["model_order"])
assert sum(map(len, groups.values())) == bank["robust"]["training_rows"]
payload = {"built": bank["built_at"], "digest": bank["reference_sha256"], "groups": groups}
Path(__file__).with_name("samples.zst").write_bytes(subprocess.check_output(
    ["zstd", "-q", "-15", "-c"], input=json.dumps(payload, separators=(",", ":")).encode()))
Path(__file__).with_name("revision.json").write_text(json.dumps(
    [len(groups), payload["built"], payload["digest"]]) + "\n")
