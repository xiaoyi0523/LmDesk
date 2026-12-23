fn main() {
    // CLI 入口：`lmdesk --cli list|open <连接名>|claim <连接名>|status`
    // （设置页安装的 shim 即以此方式调用本程序）。走 lm-cli 本体与运行中
    // 的应用经 ~/.lmdesk/cli/ 请求/响应文件通信，不启动桌面窗口。
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(|s| s.as_str()) == Some("--cli") {
        std::process::exit(lm_cli::run(&args[1..]));
    }
    // 后台 Worker：macOS LaunchAgent / Windows 任务计划 / Linux
    // systemd user service 以 `LmDesk --worker` 拉起，隐藏常驻跑自动化。
    if args.first().map(|s| s.as_str()) == Some("--worker") {
        lmdesk_app_lib::run_worker();
        return;
    }
    lmdesk_app_lib::run()
}
