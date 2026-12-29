#!/usr/bin/env python3
"""把开放导出包导入隔离数据库（恢复演练 / 灾难恢复）。

用法:
  1. 先对隔离库执行全部 migrations（启动一次 app 或手动 psql -f migrations/*.sql）
  2. DATABASE_URL=postgres://... python3 scripts/restore-import.py export.json

原理: 按外键依赖顺序，用 jsonb_populate_recordset 把每张表的 JSON 行灌回。
time_blocks.span 为 tstzrange，导出为字符串形式，导入时单独转换。
"""
import json, os, subprocess, sys

ORDER = [
    "objects", "relation_types", "concepts", "theories", "inbox_items",
    "books", "reading_plans", "products", "projects", "timeline_objects",
    "documents", "outline_entries", "relations", "comments",
    "mastery_changes", "bindings", "reading_plan_entries", "readings",
    "excerpts", "reading_reflections", "tasks", "timeline_entries",
    "focus_sessions", "time_blocks", "saved_views",
    "precise_references", "promotions", "events",
]

def main():
    if len(sys.argv) < 2:
        sys.exit("需要导出包路径")
    data = json.load(open(sys.argv[1]))
    assert data.get("format") == "personal-life-export", "格式不符"
    tables = data["tables"]
    stmts = ["BEGIN;", "SET session_replication_role = replica;"]
    for table in ORDER:
        rows = tables.get(table, [])
        if not rows:
            continue
        payload = json.dumps(rows).replace("'", "''")
        if table == "time_blocks":
            # span 导出为 '["start","end")' 字符串，需转回 tstzrange
            stmts.append(
                "INSERT INTO time_blocks (id, session_id, target_id, span, status, source, created_at) "
                "SELECT id, session_id, target_id, span::tstzrange, status, source, created_at "
                f"FROM jsonb_populate_recordset(NULL::time_blocks, '{payload}'::jsonb) "
                "ON CONFLICT DO NOTHING;")
        else:
            stmts.append(
                f"INSERT INTO {table} SELECT * FROM "
                f"jsonb_populate_recordset(NULL::{table}, '{payload}'::jsonb) "
                "ON CONFLICT DO NOTHING;")
    stmts.append("SET session_replication_role = DEFAULT;")
    stmts.append("COMMIT;")
    sql = "\n".join(stmts)
    url = os.environ.get("DATABASE_URL")
    if not url:
        print(sql)
        print("-- 未设置 DATABASE_URL，仅输出 SQL", file=sys.stderr)
        return
    r = subprocess.run(["psql", url, "-v", "ON_ERROR_STOP=1"],
                       input=sql.encode())
    sys.exit(r.returncode)

if __name__ == "__main__":
    main()
