#!/bin/sh
# 每日备份：数据库 pg_dump + 文档目录打包，保留最近 7 份。
# 在 VM111 上由 cron 调用，例：0 3 * * * cd ~/personal-life && ./scripts/backup.sh
set -eu
BACKUP_DIR="${BACKUP_DIR:-./backups}"
mkdir -p "$BACKUP_DIR"
STAMP="$(date +%Y%m%d-%H%M%S)"
docker compose -f docker-compose.deploy.yml exec -T db \
  pg_dump -U personal_life personal_life | gzip > "$BACKUP_DIR/db-$STAMP.sql.gz"
docker compose -f docker-compose.deploy.yml exec -T app \
  tar czf - -C /app/data documents > "$BACKUP_DIR/docs-$STAMP.tar.gz" || true
ls -t "$BACKUP_DIR"/db-*.sql.gz | tail -n +8 | xargs -r rm --
ls -t "$BACKUP_DIR"/docs-*.tar.gz | tail -n +8 | xargs -r rm --
echo "backup done: $STAMP"
