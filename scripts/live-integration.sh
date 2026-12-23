#!/usr/bin/env bash
# LmDesk 真服务集成测试统一入口（矩阵见仓库根目录《真服务集成测试矩阵.md》）。
#
# 原则：能跑真服务就跑真服务；环境不可用如实标 SKIP 并写明原因，
# 绝不用 mock 冒充真联调。已尝试但失败的套件记 FAIL，脚本以非零码退出；
# SKIP 不算失败。
#
# 用法：
#   bash scripts/live-integration.sh              # 默认：嵌入式 + 本机二进制 + 已设 env 的门控套件
#   bash scripts/live-integration.sh --probe      # 只探测环境可用性，不跑 cargo
#   bash scripts/live-integration.sh --list       # 列出全部套件
#   bash scripts/live-integration.sh --only embedded,redis-local,ssh
#   bash scripts/live-integration.sh --report /tmp/live-report.md
#
# 套件与门控（详见矩阵文档）：
#   embedded       SQLite + DuckDB 嵌入式真文件库，恒可跑
#   redis-local    本机 redis-server 二进制起临时实例（随机端口、测后销毁）
#   mysql-local    本机 mysqld 二进制初始化临时数据目录（测后销毁）
#   db-env         已设 LM_<KIND>_HOST 的数据源 live_smoke（MySQL/Postgres/
#                  Mongo/Redis/ClickHouse/Elasticsearch/Cassandra/Doris/
#                  StarRocks/TDengine/SQLServer）
#   redis-topology LM_SENTINEL_PORT / LM_CLUSTER_PORT 已设时跑哨兵/集群真测
#   ssh            LM_SSH_TEST=1（默认连测试机）或 LM_SSH_HOST 已设时跑真 SSH 全路径
#   docker         LM_DOCKER_LIVE_SOCKET / LM_DOCKER_LIVE_TCP 已设，
#                  或存在 /var/run/docker.sock 时跑真 daemon 容器生命周期
#   ftp            LM_FTP_LIVE_HOST 已设时跑真 FTP/FTPS（ignored 测试）
#   compose-db     需本机 Docker；仅 --only compose-db 或 LM_LIVE_COMPOSE=1 时
#                  委托 crates/lm-db/tests/integration/run.sh 起全矩阵容器
set -u
cd "$(dirname "$0")/.." || exit 2
ROOT="$PWD"
export PATH="$HOME/.cargo/bin:$PATH"

ONLY=""
PROBE=0
REPORT=""
while [ $# -gt 0 ]; do
  case "$1" in
    --probe) PROBE=1 ;;
    --list)
      echo "embedded redis-local mysql-local db-env redis-topology ssh docker ftp compose-db"
      exit 0 ;;
    --only) ONLY="${2:-}"; shift ;;
    --only=*) ONLY="${1#--only=}" ;;
    --report) REPORT="${2:-}"; shift ;;
    --report=*) REPORT="${1#--report=}" ;;
    -h|--help) sed -n '2,30p' "$0"; exit 0 ;;
    *) echo "未知参数：$1（--help 看用法）" >&2; exit 2 ;;
  esac
  shift
done

want() { # want <suite>
  [ -z "$ONLY" ] && return 0
  case ",$ONLY," in *",$1,"*) return 0 ;; *) return 1 ;; esac
}

RESULTS=()
FAILURES=0
record() { # record <suite> <PASS|FAIL|SKIP> <说明>
  RESULTS+=("$1|$2|$3")
  [ "$2" = "FAIL" ] && FAILURES=$((FAILURES + 1))
  printf '[%s] %-15s %s\n' "$2" "$1" "$3"
}

# 跑一条 cargo test 命令，输出尾部留作失败诊断；成功只报用时。
# run_cargo <suite> <说明> <env 赋值...> -- <cargo 参数...>
run_cargo() {
  local suite="$1" desc="$2"; shift 2
  local envs=() cargo_args=() test_args=()
  while [ "$1" != "--" ]; do envs+=("$1"); shift; done
  shift
  while [ $# -gt 0 ] && [ "$1" != "--" ]; do cargo_args+=("$1"); shift; done
  [ $# -gt 0 ] && shift
  test_args=("$@")
  local log start elapsed
  log="$(mktemp)"
  start=$(date +%s)
  if env "${envs[@]}" cargo test --offline "${cargo_args[@]}" -- --nocapture "${test_args[@]}" >"$log" 2>&1; then
    elapsed=$(( $(date +%s) - start ))
    record "$suite" PASS "$desc（${elapsed}s）"
    grep -E '^test result:' "$log" | sed 's/^/    /'
  else
    elapsed=$(( $(date +%s) - start ))
    record "$suite" FAIL "$desc（${elapsed}s，日志尾部如下）"
    tail -n 30 "$log" | sed 's/^/    /'
  fi
  rm -f "$log"
}

free_port() { echo $((20000 + RANDOM % 20000)); }

wait_tcp() { # wait_tcp <port> <秒>
  local port="$1" tries=$(( ${2:-15} * 2 )) i
  for i in $(seq 1 "$tries"); do
    (exec 3<>"/dev/tcp/127.0.0.1/$port") 2>/dev/null && return 0
    sleep 0.5
  done
  return 1
}

# ---------------------------------------------------------------- 探测
probe() {
  echo "== 环境探测（$(date '+%Y-%m-%d %H:%M %Z')，$(uname -srm)）=="
  if command -v docker >/dev/null 2>&1 && docker info >/dev/null 2>&1; then
    echo "  Docker daemon：可用（$(docker info --format '{{.ServerVersion}}' 2>/dev/null)）"
  else
    echo "  Docker daemon：不可用（无 docker CLI 或 daemon 未起）→ docker/compose-db 将 SKIP"
  fi
  command -v redis-server >/dev/null 2>&1 \
    && echo "  redis-server：$(redis-server --version | head -1)" \
    || echo "  redis-server：本机无二进制 → redis-local 将 SKIP"
  command -v mysqld >/dev/null 2>&1 \
    && echo "  mysqld：$(mysqld --version)" \
    || echo "  mysqld：本机无二进制 → mysql-local 将 SKIP"
  local kind var
  for kind in MYSQL POSTGRES MONGO REDIS CLICKHOUSE ELASTICSEARCH CASSANDRA \
              DORIS STARROCKS TDENGINE SQLSERVER; do
    var="LM_${kind}_HOST"
    [ -n "${!var:-}" ] && echo "  $var 已设（db-env 将跑该数据源）"
  done
  [ "${LM_SSH_TEST:-}" = "1" ] && echo "  LM_SSH_TEST=1（ssh 将连默认测试机）"
  [ -n "${LM_SSH_HOST:-}" ] && echo "  LM_SSH_HOST 已设（ssh 将连该主机）"
  [ -n "${LM_FTP_LIVE_HOST:-}" ] && echo "  LM_FTP_LIVE_HOST 已设（ftp 将跑）"
  { [ -n "${LM_DOCKER_LIVE_SOCKET:-}" ] || [ -n "${LM_DOCKER_LIVE_TCP:-}" ]; } \
    && echo "  LM_DOCKER_LIVE_* 已设（docker 将跑）"
  echo
}

# ---------------------------------------------------------------- 套件
suite_embedded() {
  run_cargo embedded "SQLite+DuckDB 嵌入式真文件库全套测试" -- \
    -p lm-driver-sqlite -p lm-driver-duckdb
}

suite_redis_local() {
  if [ -n "${LM_REDIS_HOST:-}" ]; then
    record redis-local SKIP "已设 LM_REDIS_HOST，由 db-env 覆盖，不另起本机实例"
    return
  fi
  command -v redis-server >/dev/null 2>&1 || {
    record redis-local SKIP "本机无 redis-server 二进制（可用 compose-db 或 LM_REDIS_HOST 指向真实例）"
    return
  }
  local dir port
  dir="$(mktemp -d)"; port="$(free_port)"
  redis-server --port "$port" --bind 127.0.0.1 --protected-mode yes \
    --dir "$dir" --save '' --appendonly no --daemonize yes \
    --pidfile "$dir/redis.pid" --logfile "$dir/redis.log" >/dev/null 2>&1
  if ! wait_tcp "$port" 10; then
    record redis-local FAIL "redis-server 起在 $port 后 10s 内未监听（日志：$dir/redis.log）"
    tail -n 10 "$dir/redis.log" 2>/dev/null | sed 's/^/    /'
    rm -rf "$dir"; return
  fi
  run_cargo redis-local "本机 redis-server 临时实例 :$port live_smoke（含大 key 分批）" \
    "LM_REDIS_HOST=127.0.0.1" "LM_REDIS_PORT=$port" -- \
    -p lm-driver-redis --test live_smoke
  redis-cli -p "$port" shutdown nosave >/dev/null 2>&1 \
    || kill "$(cat "$dir/redis.pid" 2>/dev/null)" 2>/dev/null
  rm -rf "$dir"
}

suite_mysql_local() {
  if [ -n "${LM_MYSQL_HOST:-}" ]; then
    record mysql-local SKIP "已设 LM_MYSQL_HOST，由 db-env 覆盖，不另起本机实例"
    return
  fi
  command -v mysqld >/dev/null 2>&1 || {
    record mysql-local SKIP "本机无 mysqld 二进制（可用 compose-db 或 LM_MYSQL_HOST 指向真实例）"
    return
  }
  # 数据目录放 target/ 下：/tmp 常为小 tmpfs，MySQL 初始化易撑爆
  mkdir -p "$ROOT/target"
  local dir port
  dir="$(mktemp -d -p "$ROOT/target" live-mysql.XXXXXX)"; port="$(free_port)"
  if ! mysqld --no-defaults --initialize-insecure --user="$(whoami)" --datadir="$dir/data" \
       >"$dir/init.log" 2>&1; then
    record mysql-local FAIL "mysqld --initialize-insecure 失败（日志尾部如下）"
    tail -n 15 "$dir/init.log" | sed 's/^/    /'
    rm -rf "$dir"; return
  fi
  mysqld --no-defaults --user="$(whoami)" --datadir="$dir/data" --socket="$dir/mysql.sock" \
    --pid-file="$dir/mysql.pid" --port="$port" --bind-address=127.0.0.1 \
    --mysqlx=OFF --performance-schema=OFF --innodb-buffer-pool-size=64M \
    --log-error="$dir/error.log" &
  local pid=$!
  if ! wait_tcp "$port" 60; then
    record mysql-local FAIL "mysqld 起在 $port 后 60s 内未监听（日志尾部如下）"
    tail -n 15 "$dir/error.log" 2>/dev/null | sed 's/^/    /'
    kill "$pid" 2>/dev/null; rm -rf "$dir"; return
  fi
  run_cargo mysql-local "本机 mysqld 临时实例 :$port live_smoke（root 无密码，仅临时目录）" \
    "LM_MYSQL_HOST=127.0.0.1" "LM_MYSQL_PORT=$port" "LM_MYSQL_USER=root" -- \
    -p lm-driver-mysql --test live_smoke
  mysqladmin --socket="$dir/mysql.sock" -u root shutdown >/dev/null 2>&1 \
    || kill "$pid" 2>/dev/null
  wait "$pid" 2>/dev/null
  rm -rf "$dir"
}

suite_db_env() {
  local ran=0 kind crate var
  for pair in "MYSQL lm-driver-mysql" "POSTGRES lm-driver-postgres" \
              "MONGO lm-driver-mongo" "REDIS lm-driver-redis" \
              "CLICKHOUSE lm-driver-clickhouse" \
              "ELASTICSEARCH lm-driver-elasticsearch" \
              "CASSANDRA lm-driver-cassandra" "DORIS lm-driver-doris" \
              "STARROCKS lm-driver-starrocks" "TDENGINE lm-driver-tdengine" \
              "SQLSERVER lm-driver-sqlserver"; do
    kind="${pair%% *}"; crate="${pair##* }"; var="LM_${kind}_HOST"
    if [ -n "${!var:-}" ]; then
      ran=1
      local pvar="LM_${kind}_PORT"
      run_cargo "db-env:$kind" "$crate live_smoke → ${!var}:${!pvar:-默认端口}" -- \
        -p "$crate" --test live_smoke
    fi
  done
  [ "$ran" = 0 ] && record db-env SKIP \
    "未设任何 LM_<KIND>_HOST（compose-db 起容器或手动指向真实例后重跑）"
}

suite_redis_topology() {
  if [ -z "${LM_SENTINEL_PORT:-}" ] && [ -z "${LM_CLUSTER_PORT:-}" ]; then
    record redis-topology SKIP "未设 LM_SENTINEL_PORT / LM_CLUSTER_PORT（需真哨兵/集群种子节点）"
    return
  fi
  run_cargo redis-topology "Redis 哨兵/集群真测（ignored 测试）" -- \
    -p lm-driver-redis --test sentinel_cluster_live -- --ignored
}

suite_ssh() {
  if [ "${LM_SSH_TEST:-}" != "1" ] && [ -z "${LM_SSH_HOST:-}" ]; then
    record ssh SKIP "未设 LM_SSH_TEST=1 或 LM_SSH_HOST（真 SSH 全路径：exec/SFTP/隧道/终端/监控）"
    return
  fi
  # LM_SSH_HOST 模式下测试本身以 LM_SSH_TEST=1 为开关，补上
  run_cargo ssh "真 SSH 全路径 live_ssh_full_path" "LM_SSH_TEST=1" -- \
    -p lm-ssh live_ssh_full_path
}

suite_docker() {
  if [ -z "${LM_DOCKER_LIVE_SOCKET:-}" ] && [ -z "${LM_DOCKER_LIVE_TCP:-}" ] \
     && [ ! -S /var/run/docker.sock ]; then
    record docker SKIP "无 LM_DOCKER_LIVE_SOCKET/TCP 且无 /var/run/docker.sock（真 daemon 不可用）"
    return
  fi
  local envs=()
  [ -z "${LM_DOCKER_LIVE_SOCKET:-}" ] && [ -z "${LM_DOCKER_LIVE_TCP:-}" ] \
    && envs+=("LM_DOCKER_LIVE_SOCKET=/var/run/docker.sock")
  run_cargo docker "真 Docker daemon 容器全生命周期（ignored 测试）" "${envs[@]}" -- \
    -p lm-docker --test live_daemon -- --ignored
}

suite_ftp() {
  if [ -z "${LM_FTP_LIVE_HOST:-}" ]; then
    record ftp SKIP "未设 LM_FTP_LIVE_HOST（真 FTP/FTPS ignored 测试）"
    return
  fi
  run_cargo ftp "真 FTP/FTPS 往返（ignored 测试）" -- \
    -p lm-transfer --test live_ftp_ftps -- --ignored
}

suite_compose_db() {
  if ! command -v docker >/dev/null 2>&1 || ! docker info >/dev/null 2>&1; then
    record compose-db SKIP "本机 Docker 不可用，无法起全矩阵容器（见 crates/lm-db/tests/integration/）"
    return
  fi
  if [ -z "$ONLY" ] && [ "${LM_LIVE_COMPOSE:-}" != "1" ]; then
    record compose-db SKIP "Docker 可用但默认不自动起全矩阵容器；--only compose-db 或 LM_LIVE_COMPOSE=1 显式跑"
    return
  fi
  local start; start=$(date +%s)
  if bash crates/lm-db/tests/integration/run.sh; then
    record compose-db PASS "compose 全矩阵 live_smoke（$(( $(date +%s) - start ))s，容器未自动销毁）"
  else
    record compose-db FAIL "compose 全矩阵 live_smoke 有失败（容器保留便于排查）"
  fi
}

# ---------------------------------------------------------------- 主流程
probe
if [ "$PROBE" = 1 ]; then
  echo "（--probe 只探测，未跑任何测试）"
  exit 0
fi
command -v cargo >/dev/null 2>&1 || { echo "找不到 cargo，先装 Rust 工具链" >&2; exit 2; }

want embedded       && suite_embedded
want db-env         && suite_db_env
want redis-local    && suite_redis_local
want mysql-local    && suite_mysql_local
want redis-topology && suite_redis_topology
want ssh            && suite_ssh
want docker         && suite_docker
want ftp            && suite_ftp
want compose-db     && suite_compose_db

echo
echo "== 汇总（$(date '+%Y-%m-%d %H:%M %Z')）=="
printf '| 套件 | 结果 | 说明 |\n|---|---|---|\n'
for r in "${RESULTS[@]}"; do
  IFS='|' read -r s st d <<<"$r"
  printf '| %s | %s | %s |\n' "$s" "$st" "$d"
done

if [ -n "$REPORT" ]; then
  {
    echo "## 真服务集成测试运行记录（$(date '+%Y-%m-%d %H:%M %Z')）"
    echo
    printf '| 套件 | 结果 | 说明 |\n|---|---|---|\n'
    for r in "${RESULTS[@]}"; do
      IFS='|' read -r s st d <<<"$r"
      printf '| %s | %s | %s |\n' "$s" "$st" "$d"
    done
  } >>"$REPORT"
  echo "记录已追加到 $REPORT"
fi

[ "$FAILURES" = 0 ] || { echo "有 $FAILURES 个套件 FAIL" >&2; exit 1; }
echo "全部已尝试套件通过（SKIP 为环境不可用，非通过）"
