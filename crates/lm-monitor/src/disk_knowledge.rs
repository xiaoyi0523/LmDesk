//! 磁盘文件识别知识库：这是什么 / 谁产生的 / 能不能清 / 清了影响 / 建议方式。
//! 设计借鉴（只学思路与分类知识，未抄代码）：ncdu/gdu/dua/dust（MIT/Apache，
//! 大小排序、只读优先、删除确认）、QDirStat/WinDirStat（GPL，treemap+类型统计、
//! 清理动作）、Pearcleaner（Apache+Commons Clause，应用残留/孤儿文件、进回收站）、
//! Mole（GPL，Safe/Check 分级标签）。规则为本项目自写。
//! level: safe=可放心清 / caution=谨慎（用户数据或需走官方方式）/
//!        forbidden=禁删 / unknown=未识别不乱判。

#[derive(Debug, Clone, Copy)]
pub struct Knowledge {
    pub category: &'static str,
    pub title: &'static str,
    pub source: &'static str,
    pub level: &'static str,
    pub what: &'static str,
    pub impact: &'static str,
    pub advice: &'static str,
}

const fn k(category: &'static str, title: &'static str, source: &'static str, level: &'static str,
           what: &'static str, impact: &'static str, advice: &'static str) -> Knowledge {
    Knowledge { category, title, source, level, what, impact, advice }
}

pub fn identify(path: &str) -> Knowledge {
    let p = path.replace('\\', "/").to_lowercase();
    let name = p.rsplit('/').next().unwrap_or("");
    let seg = |s: &str| p.split('/').any(|x| x == s);
    let has = |s: &str| p.contains(s);
    let ext = |es: &[&str]| es.iter().any(|e| name.ends_with(e));

    // ---------- 禁删：系统核心 / 数据库数据 / Docker 内部 ----------
    if name == "pagefile.sys" || name == "hiberfil.sys" || name == "swapfile.sys" {
        return k("系统", "Windows 分页/休眠文件", "Windows 系统", "forbidden",
            "虚拟内存与休眠状态文件", "直接删会失败或导致系统不稳定",
            "在系统设置里关休眠/调虚拟内存，不要手动删");
    }
    if has("system volume information") || has("/.spotlight-v100") || has("/.fseventsd") {
        return k("系统", "系统索引/还原数据", "操作系统", "forbidden",
            "系统还原点与文件索引", "删了还原点丢失、搜索重建索引",
            "用系统设置管理还原点/索引，不要手动删");
    }
    if has("/windows/winsxs") || has("/windows/system32") || has("/windows/syswow64")
        || ["/usr", "/bin", "/sbin", "/etc", "/boot", "/system", "/library/system", "/private/etc"]
            .iter().any(|d| p == *d || p.starts_with(&format!("{d}/")))
    {
        return k("系统", "操作系统核心文件", "操作系统", "forbidden",
            "系统程序与组件库", "删了系统可能无法启动或功能损坏",
            "不要删；空间不够优先清缓存与个人文件");
    }
    if has("/var/lib/docker/overlay") || has("/var/lib/docker/volumes")
        || has("/var/lib/docker/image") || has("/var/lib/containerd") {
        return k("Docker", "Docker 内部存储", "Docker 引擎", "forbidden",
            "镜像层与数据卷的原始文件", "手删会让镜像/容器损坏、数据丢失",
            "用 docker system prune / volume rm 走官方清理");
    }
    if has("/var/lib/mysql") || has("/var/lib/postgresql") || has("/var/lib/mongodb")
        || ext(&[".ibd", ".myd", ".myi"]) || name == "ibdata1" || name == "pg_wal"
        || has("/data/db/") && name.starts_with("collection-") {
        return k("数据库", "数据库数据文件", "MySQL/PostgreSQL/MongoDB 等数据库服务", "forbidden",
            "数据库真实数据与事务日志", "删了数据直接丢失、库损坏",
            "停服务后用数据库自己的备份/清理命令，不要手删");
    }

    // ---------- Docker（非内部目录） ----------
    if name == "docker.raw" || has("/docker desktop/") || has("/.docker/") {
        return k("Docker", "Docker Desktop 虚拟磁盘/配置", "Docker Desktop", "caution",
            "容器与镜像存在这个虚拟磁盘里", "直接删等于删光本地镜像与容器数据",
            "在 Docker 里 prune，或设置里缩小/重置磁盘");
    }
    if seg("docker") {
        return k("Docker", "Docker 相关文件", "Docker", "caution",
            "镜像、容器或构建缓存相关", "可能含容器数据",
            "优先 docker system df 看占用，再 prune");
    }

    // ---------- 虚拟机 / 备份 ----------
    if ext(&[".vmdk", ".vdi", ".qcow2", ".vhdx", ".vhd", ".parallels", ".utm", ".ova", ".ovf"]) {
        return k("虚拟机", "虚拟机磁盘镜像", "VMware/VirtualBox/UTM 等虚拟机软件", "caution",
            "一台虚拟机的整块硬盘", "删了这台虚拟机就没了",
            "确认不用了再删，或在虚拟机软件里压缩/删快照");
    }
    if has(".backupdb") || has("timemachine") || name == "windows.old" {
        return k("备份", "系统备份/旧系统", "Time Machine / Windows 升级", "caution",
            "整机备份或升级前的旧系统", "删了不能回滚/恢复",
            "确认不需要回滚后用系统磁盘清理删除");
    }
    if ext(&[".bak", ".dump", ".sql", ".backup"]) || seg("backup") || seg("backups") {
        return k("备份", "备份文件", "数据库导出/备份工具/手动备份", "caution",
            "数据备份副本", "删了出事时没得恢复",
            "只留最近几份，旧的确认后再删");
    }

    // ---------- 浏览器 ----------
    let browser = if has("google/chrome") || has("google-chrome") { Some("Chrome") }
        else if has("microsoft/edge") || has("microsoft-edge") { Some("Edge") }
        else if has("firefox") || has("mozilla") { Some("Firefox") }
        else if has("safari") { Some("Safari") } else { None };
    if let Some(b) = browser {
        if has("cache") || has("code cache") || has("gpucache") || has("service worker/cachestorage") {
            return k("浏览器缓存", "浏览器缓存", b, "safe",
                "网页图片脚本的本地缓存", "删了网页首次打开稍慢，无数据丢失",
                "可直接清，或在浏览器设置里清缓存");
        }
        return k("应用数据", "浏览器用户数据", b, "caution",
            "书签、历史、登录状态、扩展数据", "删了登录状态与书签可能丢失",
            "不要整目录删，只清里面的缓存子目录");
    }

    // ---------- 开发构建 ----------
    if seg("node_modules") {
        return k("构建产物", "Node 依赖目录", "npm/yarn/pnpm 安装的项目依赖", "safe",
            "前端/Node 项目的第三方依赖包", "删了下次运行需重新 install",
            "可放心清，项目不用时删掉最省空间");
    }
    if seg("deriveddata") {
        return k("构建产物", "Xcode 构建缓存", "Xcode 编译 iOS/macOS 项目产生", "safe",
            "编译中间产物与索引", "删了下次编译变慢一次",
            "可放心清，Xcode 会自动重建");
    }
    if has("/.gradle/caches") || seg(".gradle") {
        return k("构建产物", "Gradle 缓存", "Android/Java 构建工具 Gradle", "safe",
            "依赖包与构建缓存", "删了下次构建重新下载",
            "可清 caches 子目录");
    }
    if seg("target") && (has("/target/debug") || has("/target/release") || name == "target") {
        return k("构建产物", "Rust/Java 构建输出", "cargo / Maven 编译产生", "safe",
            "编译产物与中间文件", "删了下次编译重新全量构建",
            "可放心清，cargo clean 同理");
    }
    if has("/.cargo/registry") || has("/.cargo/git") {
        return k("构建产物", "Cargo 依赖缓存", "Rust 包管理器 Cargo", "safe",
            "下载的 crate 源码与索引", "删了下次构建重新下载",
            "可清 registry/cache 与 src");
    }
    if has("/.npm/_cacache") || seg(".pnpm-store") || has("/.yarn/cache") || has("/.cache/pip")
        || has("/go-build") || has("/.cache/go-build") || seg(".m2") {
        return k("构建产物", "包管理器缓存", "npm/pnpm/yarn/pip/go/maven", "safe",
            "下载过的依赖包缓存", "删了下次安装重新下载",
            "可放心清，或用对应工具的 cache clean");
    }
    if seg("__pycache__") || ext(&[".pyc"]) {
        return k("构建产物", "Python 字节码缓存", "Python 运行自动生成", "safe",
            "编译后的字节码", "无影响，自动重建", "可放心清");
    }
    if seg("coresimulator") || has("ios devicesupport") || has("watchos devicesupport") {
        return k("构建产物", "iOS 模拟器/真机支持文件", "Xcode", "caution",
            "模拟器系统与真机调试符号", "删了模拟器数据丢失、真机调试要重下",
            "不用的模拟器可在 Xcode 里删");
    }
    if seg("pods") || seg(".venv") || seg("venv") || seg("vendor") || seg("dist") || seg("build") || seg(".next") {
        return k("构建产物", "项目依赖/构建目录", "开发项目工具链", "caution",
            "依赖包或构建输出", "删了需重新安装/构建，个别可能含手改内容",
            "确认是自动生成的再清");
    }
    if seg(".git") {
        return k("开发", "Git 仓库历史", "Git 版本控制", "caution",
            "提交历史与对象库", "整删等于删仓库历史",
            "用 git gc 压缩，不要手删 .git");
    }

    // ---------- 系统缓存/日志/更新 ----------
    if has("/windows/softwaredistribution/download") || has("$windows.~bt") || has("$windows.~ws") {
        return k("系统更新", "Windows 更新残留", "Windows Update", "safe",
            "已安装更新的下载包", "删了无影响，更新需重下",
            "可用系统磁盘清理，或停更新服务后清");
    }
    if has("/var/cache/apt") || has("/var/cache/dnf") || has("/var/cache/yum") || has("/var/cache/pacman") {
        return k("系统缓存", "软件包管理器缓存", "apt/dnf/yum/pacman", "safe",
            "下载过的安装包缓存", "删了重装时重新下载",
            "apt clean 等官方命令清理");
    }
    if has("/library/caches") || seg(".cache") || has("/appdata/local/") && seg("cache") {
        return k("缓存", "应用/系统缓存", "各应用运行时生成", "safe",
            "临时缓存数据", "删了应用首次打开稍慢",
            "可放心清，运行中的应用先退出");
    }
    if has("/var/log") || has("/library/logs") || ext(&[".log", ".journal"]) || name.contains(".log.") || seg("logs") {
        return k("日志", "日志文件", "系统/应用运行记录", "safe",
            "运行与错误日志", "删了失去排查记录，不影响运行",
            "可清旧日志；服务器用 logrotate/journalctl --vacuum");
    }
    if has("crashpad") || has("/diagnosticreports") || ext(&[".dmp", ".crash"]) || name == "core" || name.starts_with("core.") {
        return k("临时/转储", "崩溃转储", "应用崩溃时系统生成", "safe",
            "崩溃现场快照", "删了不能再分析那次崩溃",
            "可放心清");
    }
    if seg(".trash") || has("$recycle.bin") || has("/.local/share/trash") || seg("trash") {
        return k("回收站", "回收站", "删除文件时暂存", "safe",
            "已删除但未彻底清除的文件", "清空后不能恢复",
            "确认不要了就清空");
    }
    if p.starts_with("/tmp/") || has("/private/var/folders") || has("/appdata/local/temp")
        || seg("tmp") || seg("temp") || ext(&[".tmp", ".temp", ".part", ".crdownload"]) {
        return k("临时/转储", "临时文件", "系统/应用运行时生成", "safe",
            "运行中产生的临时数据", "正在用的删不掉，其余无影响",
            "可放心清，重启后也会自动清一部分");
    }

    // ---------- 下载/安装包/压缩包/媒体 ----------
    if ext(&[".dmg", ".pkg", ".exe", ".msi", ".deb", ".rpm", ".appimage", ".iso", ".img"]) {
        return k("安装包", "安装包/镜像文件", "下载的软件安装包或系统镜像", "caution",
            "装软件用的安装文件", "删了要重装时需重新下载",
            "装完的一般可删，留着也没用");
    }
    if ext(&[".zip", ".tar", ".gz", ".tgz", ".bz2", ".xz", ".7z", ".rar", ".zst"]) {
        return k("压缩包", "压缩包", "打包/下载的归档文件", "caution",
            "打包压缩的文件集合", "删了里面的内容一并没了",
            "解压确认过内容再删原包");
    }
    if seg("downloads") || seg("download") {
        return k("下载", "下载目录", "浏览器/下载工具保存的文件", "caution",
            "下载来的文件集合", "可能混有重要文件",
            "逐个确认，安装包和旧文件优先清");
    }
    if ext(&[".mp4", ".mov", ".mkv", ".avi", ".webm", ".mp3", ".flac", ".wav", ".m4a"]) {
        return k("媒体", "音视频文件", "录制/下载的媒体", "caution",
            "视频或音频内容", "删了内容就没了",
            "确认有备份或不要了再删");
    }
    if ext(&[".jpg", ".jpeg", ".png", ".heic", ".gif", ".webp", ".raw", ".psd", ".ai", ".sketch", ".fig"]) {
        return k("媒体", "图片/设计文件", "照片或设计工程", "caution",
            "图片与设计源文件", "删了原图/源文件丢失",
            "确认已备份再删");
    }
    if ext(&[".db", ".sqlite", ".sqlite3", ".rdb", ".aof"]) {
        return k("数据库", "本地数据库文件", "应用本地存储/SQLite/Redis 持久化", "caution",
            "应用的本地数据", "删了对应应用数据丢失",
            "确认应用不用了再删");
    }
    if has("/library/application support") || has("/appdata/roaming") || seg(".config") || seg("containers") {
        return k("应用数据", "应用数据目录", "已安装应用的配置与数据", "caution",
            "应用配置、账号与本地数据", "删了应用恢复出厂、数据丢失",
            "卸载应用后残留的可清，在用的不要动");
    }
    if seg("documents") || seg("desktop") || seg("pictures") || seg("movies") || seg("music") {
        return k("个人文件", "个人文件目录", "用户自己的文件", "caution",
            "文档/桌面/照片等个人数据", "删了就是丢文件",
            "逐个确认，不要整目录清");
    }
    if seg("cache") || seg("caches") {
        return k("缓存", "缓存目录", "应用运行时生成", "safe",
            "临时缓存数据", "删了首次打开稍慢", "可放心清");
    }
    k("其他", "未识别文件", "未知", "unknown",
        "没匹配到已知规则，无法判断用途", "影响未知",
        "先打开看看或查来源，确认后再决定，不要乱删")
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn levels() {
        assert_eq!(identify("/home/u/proj/node_modules").level, "safe");
        assert_eq!(identify("/var/lib/mysql/db/t.ibd").level, "forbidden");
        assert_eq!(identify("/var/lib/docker/overlay2/x").level, "forbidden");
        assert_eq!(identify("/Users/u/Library/Developer/Xcode/DerivedData").level, "safe");
        assert_eq!(identify("/home/u/Downloads/setup.dmg").level, "caution");
        assert_eq!(identify("/home/u/vm/win.vmdk").level, "caution");
        assert_eq!(identify("/home/u/whatever.xyz").level, "unknown");
        assert_eq!(identify("C:\\Windows\\WinSxS").level, "forbidden");
        assert_eq!(identify("/home/u/.cache/google-chrome/Default/Cache").source, "Chrome");
        assert_eq!(identify("/var/log/nginx/access.log").level, "safe");
    }
}
