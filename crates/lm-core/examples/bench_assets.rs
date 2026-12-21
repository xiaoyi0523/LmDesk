//! 本地性能基准：连接库 1000 条的创建 / 列表 / 搜索 / 单条读取耗时。
//!
//! 运行：`cargo run --release -p lm-core --example bench_assets`
//! （debug 构建数字仅供相对对比；正式数字请用 --release。）
//! 每项跑多轮取中位数，打印毫秒。临时库文件用完即删。

use std::time::{Duration, Instant};

use lm_core::{Asset, AssetKind, AssetStore};

fn median(mut ds: Vec<Duration>) -> Duration {
    ds.sort();
    ds[ds.len() / 2]
}

fn bench<T>(label: &str, rounds: usize, mut f: impl FnMut() -> T) -> T {
    // 预热一轮（页缓存 / 语句缓存）
    let mut last = f();
    let mut times = Vec::with_capacity(rounds);
    for _ in 0..rounds {
        let t = Instant::now();
        last = f();
        times.push(t.elapsed());
    }
    println!(
        "{label:<28} 中位数 {:>9.3} ms  最小 {:>9.3} ms  ({} 轮)",
        median(times.clone()).as_secs_f64() * 1000.0,
        times.iter().min().unwrap().as_secs_f64() * 1000.0,
        rounds
    );
    last
}

fn main() {
    let path = std::env::temp_dir().join(format!("lm-bench-assets-{}.db", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let store = AssetStore::open(&path, "bench-master-pw").unwrap();

    const N: usize = 1000;
    let kinds = AssetKind::ALL;
    let t = Instant::now();
    let mut ids = Vec::with_capacity(N);
    for i in 0..N {
        let mut asset = Asset::new(format!("连接-{i:04}"), kinds[i % kinds.len()]);
        asset.group = Some(format!("分组-{}", i % 20));
        asset.host = Some(format!("host-{i}.example.com"));
        asset.username = Some(format!("user{i}"));
        asset.password = Some(format!("password-{i}-secret"));
        asset.database = Some(format!("db{}", i % 50));
        asset.extra = serde_json::json!({"ssl": true, "idx": i, "note": "基准数据"});
        ids.push(store.create(asset).unwrap().id);
    }
    println!(
        "{:<28} 总计 {:>9.3} ms  ({} 条, {:.3} ms/条)",
        "create x1000",
        t.elapsed().as_secs_f64() * 1000.0,
        N,
        t.elapsed().as_secs_f64() * 1000.0 / N as f64
    );

    let listed = bench("list(None) 1000条", 20, || store.list(None).unwrap());
    assert_eq!(listed.len(), N);
    let searched = bench("list(search=连接-099)", 20, || {
        store.list(Some("连接-099")).unwrap()
    });
    assert!(!searched.is_empty());
    let _ = bench("list(search=不存在)", 20, || {
        store.list(Some("不存在的关键词xyz")).unwrap()
    });
    let one = bench("get(单条)", 50, || store.get(&ids[500]).unwrap());
    assert!(one.is_some());
    let _ = bench("count", 50, || store.count().unwrap());
    let exported = bench("export_json 1000条", 5, || store.export_json().unwrap());
    println!("export_json 大小: {} 字节", exported.len());

    drop(store);
    for suffix in ["", "-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{}{suffix}", path.display()));
    }
}
