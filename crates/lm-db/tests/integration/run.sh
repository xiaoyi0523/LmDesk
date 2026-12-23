#!/usr/bin/env bash
# 一条命令跑真实例冒烟：起 compose -> 等健康 -> env 门控冒烟测试 -> 不自动 down（便于排查，手动 docker compose down -v）
set -euo pipefail
cd "$(dirname "$0")/../../.."
export PATH="$HOME/.cargo/bin:$PATH"
docker compose -f crates/lm-db/tests/integration/docker-compose.yml up -d
echo "等待服务就绪（最多 180s）…"
for i in $(seq 1 36); do
  ok=1
  curl -sf http://127.0.0.1:18123/ping >/dev/null || ok=0
  curl -sf http://127.0.0.1:19200 >/dev/null || ok=0
  curl -sf http://127.0.0.1:16041/rest/sql -d 'show databases' >/dev/null || ok=0
  [ "$ok" = 1 ] && break
  sleep 5
done
export LM_SQLSERVER_HOST=127.0.0.1 LM_SQLSERVER_PORT=11433 LM_SQLSERVER_USER=sa LM_SQLSERVER_PASSWORD='LmDesk-Test-2026!'
export LM_CLICKHOUSE_HOST=127.0.0.1 LM_CLICKHOUSE_PORT=18123
export LM_ELASTICSEARCH_HOST=127.0.0.1 LM_ELASTICSEARCH_PORT=19200
export LM_CASSANDRA_HOST=127.0.0.1 LM_CASSANDRA_PORT=19042
export LM_DORIS_HOST=127.0.0.1 LM_DORIS_PORT=19030 LM_DORIS_USER=root
export LM_STARROCKS_HOST=127.0.0.1 LM_STARROCKS_PORT=19033 LM_STARROCKS_USER=root
export LM_TDENGINE_HOST=127.0.0.1 LM_TDENGINE_PORT=16041
export LM_REDIS_HOST=127.0.0.1 LM_REDIS_PORT=16379
export LM_MONGO_HOST=127.0.0.1 LM_MONGO_PORT=17017
export LM_MYSQL_HOST=127.0.0.1 LM_MYSQL_PORT=13306 LM_MYSQL_USER=root LM_MYSQL_PASSWORD=lmdesk-test
export LM_POSTGRES_HOST=127.0.0.1 LM_POSTGRES_PORT=15432 LM_POSTGRES_USER=postgres LM_POSTGRES_PASSWORD=lmdesk-test LM_POSTGRES_DATABASE=postgres
cargo test --offline -p lm-driver-sqlserver -p lm-driver-clickhouse -p lm-driver-elasticsearch \
  -p lm-driver-cassandra -p lm-driver-doris -p lm-driver-starrocks -p lm-driver-tdengine \
  -p lm-driver-redis -p lm-driver-mongo -p lm-driver-mysql -p lm-driver-postgres \
  --test live_smoke -- --nocapture
