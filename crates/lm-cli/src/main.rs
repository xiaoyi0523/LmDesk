//! 独立 CLI 二进制 lmdesk-cli（审计 C09）：不依赖 GUI 进程入口，
//! 直接调 lm-cli 库；argv0 文件名即命令别名，帮助文案据此生成。
use std::path::Path;

fn main() {
    let mut argv = std::env::args();
    let argv0 = argv.next().unwrap_or_else(|| "lmdesk-cli".into());
    let prog = Path::new(&argv0)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or(argv0);
    let prog = prog.strip_suffix(".exe").unwrap_or(&prog).to_string();
    let args: Vec<String> = argv.collect();
    std::process::exit(lm_cli::run_with_prog(&prog, &args));
}
