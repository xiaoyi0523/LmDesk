#!/usr/bin/env bash
# AI 工具真联调记录脚本（审计三·12）：对真实环境逐项探测并输出
# Markdown 记录；无环境如实标「未验证」，不用 mock 冒充。
# 用法：bash scripts/ai-tools-live-check.sh [输出文件]
set -u
OUT="${1:-/dev/stdout}"
{
echo "# AI 工具真联调记录"
echo
echo "- 日期：$(date '+%Y-%m-%d %H:%M %Z')"
echo "- 主机：$(uname -srm)"
echo
check() { # 名称 命令...
  local name="$1"; shift
  if "$@" >/dev/null 2>&1; then echo "- [x] $name：可用"
  else echo "- [ ] $name：未验证（环境不可用或命令失败）"; fi
}
check "Docker daemon" docker info
check "Redis 本机" redis-cli ping
check "MongoDB 本机" mongosh --quiet --eval 'db.runCommand({ping:1})'
check "MySQL 本机" mysqladmin ping
check "PostgreSQL 本机" pg_isready
check "SSH 本机" bash -c 'exec 3<>/dev/tcp/127.0.0.1/22'
echo
echo "真模型联调：在应用内配置模型后跑一轮 Agent 工具调用，"
echo "把模型名、工具、审批/脱敏/撤销结果追加到本记录。"
} > "$OUT"
