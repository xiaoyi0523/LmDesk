fn main() {
    // 运行时查找 DuckDB 动态库：开发时 target/debug/../../vendor，bundle 后与可执行文件同目录
    #[cfg(target_os = "linux")]
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../../vendor/duckdb/linux-x64");
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
    }
    tauri_build::build()
}
