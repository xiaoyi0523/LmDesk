//! 本机服务扫描真机验证工具：跑一遍 scan_local_services 并打印 JSON。
//! 用法：cargo run -p lmdesk-app --example scan_local
#[tokio::main]
async fn main() {
    let progress: lmdesk_app_lib::scan::ProgressFn =
        Box::new(|stage, pct| eprintln!("[{pct}%] {stage}"));
    let results = lmdesk_app_lib::scan::scan_local_services(Some(&progress)).await;
    println!("{}", serde_json::to_string_pretty(&results).unwrap());
    eprintln!("共发现 {} 个本机服务", results.len());
}
