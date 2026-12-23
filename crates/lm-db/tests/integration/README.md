# 数据源真实例集成矩阵

一条命令：`bash crates/lm-db/tests/integration/run.sh`（需本机 Docker）。
起固定版本实例（SQLServer/ClickHouse/Elasticsearch/Cassandra/Doris FE+BE/
StarRocks FE+BE/TDengine/Redis Stack 含 ReJSON/Mongo/MySQL/Postgres），
等健康后以 `LM_<KIND>_HOST/PORT/USER/PASSWORD/DATABASE` 环境变量跑各驱动
`tests/live_smoke.rs`（未设环境变量时冒烟测试自动跳过，普通 `cargo test` 不受影响）。
跑完不自动销毁容器，便于排查；清理：`docker compose -f crates/lm-db/tests/integration/docker-compose.yml down -v`。
Doris/StarRocks 首次启动需在 FE 里 ADD BACKEND 后 BE 才可用，冒烟失败先查 FE/BE 注册状态。
CI 接入在 `.github` 范围外，需另行把 run.sh 挂到 CI job。

统一入口（数据库 + SSH + Docker + FTP 全矩阵、环境探测、本机二进制临时实例、
SKIP 原因汇总）：`bash scripts/live-integration.sh`，
矩阵与实跑记录见仓库根目录《真服务集成测试矩阵.md》。
本目录的 compose/run.sh 是其中 `compose-db` 套件的内部实现。
