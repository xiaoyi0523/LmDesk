fn main() {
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
