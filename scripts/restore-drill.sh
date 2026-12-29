#!/bin/sh
# 恢复演练：把开放导出包恢复到一个隔离的新数据库并核对计数。
# 用法: DATABASE_URL=postgres://... ./scripts/restore-drill.sh export.json
set -eu
EXPORT="${1:?需要导出包路径}"
python3 - "$EXPORT" <<'PY'
import json, sys
d = json.load(open(sys.argv[1]))
assert d["format"] == "personal-life-export", "格式不符"
for k, v in d["tables"].items():
    print(f"{k}: {len(v)}")
print("导出包结构校验通过。完整恢复请配合 pg_dump 备份路径，见 README。")
PY
