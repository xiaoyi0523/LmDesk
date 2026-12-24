fn main() {
    // 发布可靠性（审计五第三节-5）：构建时捕获 git commit 与构建时间，
    // 注入关于页/诊断。CI 可用 LMDESK_GIT_COMMIT 显式覆盖（如 tag 构建）；
    // 拿不到就留空，前端如实显示「未注入」，不编造。
    println!("cargo:rerun-if-env-changed=LMDESK_GIT_COMMIT");
    println!("cargo:rerun-if-changed=../.git/HEAD");
    let commit = std::env::var("LMDESK_GIT_COMMIT").ok()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            std::process::Command::new("git")
                .args(["rev-parse", "HEAD"])
                .output().ok()
                .filter(|o| o.status.success())
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();
    println!("cargo:rustc-env=LMDESK_GIT_COMMIT={commit}");
    let build_time = std::env::var("LMDESK_BUILD_TIME").unwrap_or_default();
    println!("cargo:rerun-if-env-changed=LMDESK_BUILD_TIME");
    println!("cargo:rustc-env=LMDESK_BUILD_TIME={build_time}");
    let target = std::env::var("TARGET").unwrap_or_default();
    println!("cargo:rustc-env=LMDESK_TARGET={target}");
    // 运行时查找 DuckDB 动态库：开发时 target/debug/../../vendor，bundle 后与可执行文件同目录
    #[cfg(target_os = "linux")]
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../../vendor/duckdb/linux-x64");
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN");
        // deb/AppImage 安装后：可执行文件在 usr/bin，资源 libduckdb.so 在 usr/lib/LmDesk；
        // linuxdeploy 也靠这条 RUNPATH 在 AppDir 里找到 libduckdb.so 部署依赖
        println!("cargo:rustc-link-arg=-Wl,-rpath,$ORIGIN/../lib/LmDesk");
    }
    // macOS bundle 后 libduckdb.dylib 作为资源在 Contents/Resources，
    // 可执行文件在 Contents/MacOS；开发时在 target/<profile>，库在 ../../vendor
    #[cfg(target_os = "macos")]
    {
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Resources");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../../vendor/duckdb/macos-arm64");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../../vendor/duckdb/macos-x64");
    }
    // Windows 的 duckdb.dll 作为资源装在可执行文件同目录，系统默认搜索路径可找到
    tauri_build::build()
}
