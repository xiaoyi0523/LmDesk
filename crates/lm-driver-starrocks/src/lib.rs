//! StarRocks 驱动（sqlx，MySQL 协议，FE 默认端口 9030）。
//!
//! 实现与 StarRocks/Doris 共享，见 `lm-driver-mysql-compat`；
//! 本 crate 只注入展示名、kind、隐藏系统库与独立连接池缓存。

lm_driver_mysql_compat::mysql_compat_driver!(StarrocksDriver, "StarRocks", "starrocks", "('information_schema', '_statistics_')");

#[cfg(test)]
mod tests {
    use super::*;
    use lm_db::DbDriver as _;

    #[test]
    fn kind_and_dsn() {
        assert_eq!(StarrocksDriver.kind(), "starrocks");
        assert_eq!(dsn(&lm_db::ConnectionParams::default()), "mysql://root@127.0.0.1:9030");
        assert!(!evict_cached_connection(&lm_db::ConnectionParams::default()));
        clear_connection_cache();
    }
}
