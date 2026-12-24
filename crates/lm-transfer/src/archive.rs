//! 归档格式：本地与远程 shell 压缩/解压。

use super::*;

// ---------- 归档格式（压缩/解压，本地与远程 shell 共用） ----------

/// 支持的归档格式。`gz`/`bz2`/`xz` 为单文件压缩（目录报错），
/// 其余可打包文件或目录。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ArchiveFormat {
    TarGz,
    Tar,
    Zip,
    TarBz2,
    TarXz,
    Gz,
    Bz2,
    Xz,
}

impl ArchiveFormat {
    /// 解析前端传的格式串：`tar.gz`/`tgz`/`tar`/`zip`/`tar.bz2`/`tbz2`/
    /// `tar.xz`/`txz`/`gz`/`gzip`/`bz2`/`bzip2`/`xz`（不区分大小写，
    /// 可带前导点）。未知格式报错并列出支持项，不静默降级。
    pub fn parse(s: &str) -> Result<Self> {
        match s.trim().trim_start_matches('.').to_ascii_lowercase().as_str() {
            "tar.gz" | "tgz" => Ok(Self::TarGz),
            "tar" => Ok(Self::Tar),
            "zip" => Ok(Self::Zip),
            "tar.bz2" | "tbz2" | "tbz" => Ok(Self::TarBz2),
            "tar.xz" | "txz" => Ok(Self::TarXz),
            "gz" | "gzip" => Ok(Self::Gz),
            "bz2" | "bzip2" => Ok(Self::Bz2),
            "xz" => Ok(Self::Xz),
            other => Err(TransferError::InvalidParams(format!(
                "不支持的压缩格式 {other}（支持 tar.gz/tgz/tar/zip/tar.bz2/tar.xz/gz/bz2/xz）"
            ))),
        }
    }

    /// 规范扩展名（不含点）。
    pub fn extension(&self) -> &'static str {
        match self {
            Self::TarGz => "tar.gz",
            Self::Tar => "tar",
            Self::Zip => "zip",
            Self::TarBz2 => "tar.bz2",
            Self::TarXz => "tar.xz",
            Self::Gz => "gz",
            Self::Bz2 => "bz2",
            Self::Xz => "xz",
        }
    }

    pub fn is_single_file(&self) -> bool {
        matches!(self, Self::Gz | Self::Bz2 | Self::Xz)
    }

    /// 校验压缩级别：gz/bz2/xz/zip 及 tar 的压缩变体为 1..=9
    /// （zip 另允许 0=仅存储）；纯 tar 无级别，传了也接受但忽略。
    pub fn validate_level(&self, level: Option<u32>) -> Result<()> {
        let Some(level) = level else { return Ok(()) };
        let ok = match self {
            Self::Tar => true,
            Self::Zip => level <= 9,
            _ => (1..=9).contains(&level),
        };
        if ok {
            Ok(())
        } else {
            Err(TransferError::InvalidParams(format!(
                "压缩级别 {level} 无效（{} 需 1-9{}）",
                self.extension(),
                if matches!(self, Self::Zip) { "，zip 可 0" } else { "" }
            )))
        }
    }
}

/// 按文件名扩展名识别归档格式（解压用，长扩展名优先）。
pub fn archive_format_from_path(path: &str) -> Option<ArchiveFormat> {
    let lower = path.trim_end_matches('/').to_ascii_lowercase();
    for (suffix, fmt) in [
        (".tar.gz", ArchiveFormat::TarGz),
        (".tgz", ArchiveFormat::TarGz),
        (".tar.bz2", ArchiveFormat::TarBz2),
        (".tbz2", ArchiveFormat::TarBz2),
        (".tbz", ArchiveFormat::TarBz2),
        (".tar.xz", ArchiveFormat::TarXz),
        (".txz", ArchiveFormat::TarXz),
        (".tar", ArchiveFormat::Tar),
        (".zip", ArchiveFormat::Zip),
        (".gz", ArchiveFormat::Gz),
        (".bz2", ArchiveFormat::Bz2),
        (".xz", ArchiveFormat::Xz),
    ] {
        if lower.ends_with(suffix) {
            return Some(fmt);
        }
    }
    None
}

/// POSIX shell 单引号引用。
pub fn shell_quote_remote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

pub(crate) fn split_remote_parent(path: &str) -> (String, String) {
    let trimmed = path.trim_end_matches('/');
    match trimmed.rsplit_once('/') {
        Some((p, n)) if !p.is_empty() => (p.to_string(), n.to_string()),
        Some((_, n)) => ("/".to_string(), n.to_string()),
        None => (".".to_string(), trimmed.to_string()),
    }
}

/// 远程移动命令（`mv --`，跨目录/覆盖语义与 shell 一致）。
pub fn build_remote_move_command(from: &str, to: &str) -> Result<String> {
    validate_remote(from)?;
    validate_remote(to)?;
    if from.trim_end_matches('/') == to.trim_end_matches('/') {
        return Err(TransferError::InvalidParams("from 与 to 相同".into()));
    }
    Ok(format!(
        "mv -- {} {}",
        shell_quote_remote(from),
        shell_quote_remote(to)
    ))
}

/// 远程压缩命令：返回 (shell 命令, 归档远端路径)。
/// 归档落在源同目录 `<name>.<ext>`；已存在时 tar/zip 会覆盖
/// （与 shell 手工执行一致，不预检）。远程缺 tar/zip/gzip 等工具时
/// 命令非零退出，调用方把 stderr 原样回前端。
pub fn build_remote_compress_command(
    from: &str,
    format: ArchiveFormat,
    level: Option<u32>,
    is_dir: bool,
) -> Result<(String, String)> {
    validate_remote(from)?;
    format.validate_level(level)?;
    if format.is_single_file() && is_dir {
        return Err(TransferError::InvalidParams(format!(
            "{} 只能压缩单个文件，目录请用 tar.gz/zip 等打包格式",
            format.extension()
        )));
    }
    let trimmed = from.trim_end_matches('/');
    let (parent, name) = split_remote_parent(trimmed);
    let dest = format!("{trimmed}.{}", format.extension());
    let lvl = level.map(|l| format!("-{l}")).unwrap_or_default();
    let cmd = match format {
        ArchiveFormat::TarGz => format!(
            "{}tar -czf {} -C {} {}",
            if lvl.is_empty() { String::new() } else { format!("GZIP={lvl} ") },
            shell_quote_remote(&dest),
            shell_quote_remote(&parent),
            shell_quote_remote(&name)
        ),
        ArchiveFormat::TarBz2 => format!(
            "{}tar -cjf {} -C {} {}",
            if lvl.is_empty() { String::new() } else { format!("BZIP2={lvl} ") },
            shell_quote_remote(&dest),
            shell_quote_remote(&parent),
            shell_quote_remote(&name)
        ),
        ArchiveFormat::TarXz => format!(
            "{}tar -cJf {} -C {} {}",
            if lvl.is_empty() { String::new() } else { format!("XZ_OPT={lvl} ") },
            shell_quote_remote(&dest),
            shell_quote_remote(&parent),
            shell_quote_remote(&name)
        ),
        ArchiveFormat::Tar => format!(
            "tar -cf {} -C {} {}",
            shell_quote_remote(&dest),
            shell_quote_remote(&parent),
            shell_quote_remote(&name)
        ),
        // 远程无 zip 时回退 python3 zipfile（级别经 compresslevel 生效）。
        ArchiveFormat::Zip => format!(
            "cd {} && if command -v zip >/dev/null 2>&1; then zip -r -q {} {} {}; else python3 - {} {} '{}' <<'LM_PY'\nimport os,sys,zipfile\ndest,src,lvl=sys.argv[1],sys.argv[2],int(sys.argv[3])\nz=zipfile.ZipFile(dest,'w',zipfile.ZIP_DEFLATED,compresslevel=lvl)\nif os.path.isdir(src):\n    for r,ds,fs in os.walk(src):\n        for f in fs:\n            p=os.path.join(r,f)\n            z.write(p,os.path.relpath(p,'.'))\nelse:\n    z.write(src,os.path.basename(src))\nz.close()\nLM_PY\nfi",
            shell_quote_remote(&parent),
            lvl,
            shell_quote_remote(&format!("{name}.zip")),
            shell_quote_remote(&name),
            shell_quote_remote(&format!("{name}.zip")),
            shell_quote_remote(&name),
            level.unwrap_or(6),
        ),
        ArchiveFormat::Gz => format!(
            "gzip -c {} {} > {}",
            lvl,
            shell_quote_remote(trimmed),
            shell_quote_remote(&dest)
        ),
        ArchiveFormat::Bz2 => format!(
            "bzip2 -c {} {} > {}",
            lvl,
            shell_quote_remote(trimmed),
            shell_quote_remote(&dest)
        ),
        ArchiveFormat::Xz => format!(
            "xz -c {} {} > {}",
            lvl,
            shell_quote_remote(trimmed),
            shell_quote_remote(&dest)
        ),
    };
    Ok((cmd, dest))
}

/// 远程解压命令：按扩展名识别格式。返回 (shell 命令, 结果路径)。
/// 打包格式（tar*/zip）解到 `to` 目录（缺省为归档所在目录，自动
/// `mkdir -p`），结果路径为该目录；单文件格式（gz/bz2/xz）解出
/// 去扩展名的文件（`to` 给定时落到 `to/<去扩展名文件名>`），
/// 结果路径为解出文件。未知扩展名报错。
pub fn build_remote_decompress_command(
    from: &str,
    to: Option<&str>,
) -> Result<(String, String)> {
    validate_remote(from)?;
    let format = archive_format_from_path(from).ok_or_else(|| {
        TransferError::InvalidParams(format!(
            "无法识别归档格式: {from}（支持 tar.gz/tgz/tar/zip/tar.bz2/tar.xz/gz/bz2/xz）"
        ))
    })?;
    let (parent, name) = split_remote_parent(from.trim_end_matches('/'));
    if format.is_single_file() {
        let tool = match format {
            ArchiveFormat::Gz => "gzip",
            ArchiveFormat::Bz2 => "bzip2",
            _ => "xz",
        };
        let stripped = name
            .rsplit_once('.')
            .map(|(stem, _)| stem.to_string())
            .unwrap_or_else(|| name.clone());
        let dest = match to.filter(|t| !t.trim().is_empty()) {
            Some(dir) => join_remote(dir.trim_end_matches('/'), &stripped),
            None => {
                if parent == "." {
                    stripped.clone()
                } else {
                    join_remote(&parent, &stripped)
                }
            }
        };
        let mkdir = match to.filter(|t| !t.trim().is_empty()) {
            Some(dir) => format!("mkdir -p {} && ", shell_quote_remote(dir)),
            None => String::new(),
        };
        return Ok((
            format!(
                "{mkdir}{tool} -dc {} > {}",
                shell_quote_remote(from),
                shell_quote_remote(&dest)
            ),
            dest,
        ));
    }
    let dest_dir = to
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.trim_end_matches('/').to_string())
        .unwrap_or(parent);
    let extract = match format {
        ArchiveFormat::TarGz => format!(
            "tar --no-same-owner -xzf {} -C {}",
            shell_quote_remote(from),
            shell_quote_remote(&dest_dir)
        ),
        ArchiveFormat::TarBz2 => format!(
            "tar --no-same-owner -xjf {} -C {}",
            shell_quote_remote(from),
            shell_quote_remote(&dest_dir)
        ),
        ArchiveFormat::TarXz => format!(
            "tar --no-same-owner -xJf {} -C {}",
            shell_quote_remote(from),
            shell_quote_remote(&dest_dir)
        ),
        ArchiveFormat::Tar => format!(
            "tar --no-same-owner -xf {} -C {}",
            shell_quote_remote(from),
            shell_quote_remote(&dest_dir)
        ),
        // 远程无 unzip 时回退 python3 -m zipfile。
        ArchiveFormat::Zip => format!(
            "if command -v unzip >/dev/null 2>&1; then unzip -o -q {} -d {}; else python3 -m zipfile -e {} {}; fi",
            shell_quote_remote(from),
            shell_quote_remote(&dest_dir),
            shell_quote_remote(from),
            shell_quote_remote(&dest_dir)
        ),
        _ => unreachable!("单文件格式已在上方返回"),
    };
    Ok((
        format!("mkdir -p {} && {extract}", shell_quote_remote(&dest_dir)),
        dest_dir,
    ))
}

/// 本地压缩为同目录 `<name>.<ext>`（系统 tar/zip/gzip/bzip2/xz；
/// 工具不存在/失败真实报错）。目标已存在时报错不覆盖。返回归档路径。
pub fn compress_local_with_format(
    path: &Path,
    format: ArchiveFormat,
    level: Option<u32>,
) -> Result<PathBuf> {
    format.validate_level(level)?;
    let name = path
        .file_name()
        .ok_or_else(|| TransferError::InvalidParams(format!("路径无效: {}", path.display())))?
        .to_string_lossy()
        .into_owned();
    let meta = std::fs::symlink_metadata(path)?;
    if format.is_single_file() && meta.is_dir() {
        return Err(TransferError::InvalidParams(format!(
            "{} 只能压缩单个文件，目录请用 tar.gz/zip 等打包格式",
            format.extension()
        )));
    }
    let parent = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let dest = parent.join(format!("{name}.{}", format.extension()));
    if dest.exists() {
        return Err(TransferError::InvalidParams(format!(
            "压缩包已存在: {}",
            dest.display()
        )));
    }
    let lvl = level.map(|l| format!("-{l}"));
    let run = |cmd: &mut std::process::Command| -> Result<()> {
        let output = cmd.output().map_err(|e| {
            TransferError::InvalidParams(format!("无法执行系统压缩工具: {e}"))
        })?;
        if !output.status.success() {
            let _ = std::fs::remove_file(&dest);
            return Err(TransferError::InvalidParams(format!(
                "压缩失败: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    };
    match format {
        ArchiveFormat::TarGz | ArchiveFormat::TarBz2 | ArchiveFormat::TarXz | ArchiveFormat::Tar => {
            let flag = match format {
                ArchiveFormat::TarGz => "-czf",
                ArchiveFormat::TarBz2 => "-cjf",
                ArchiveFormat::TarXz => "-cJf",
                _ => "-cf",
            };
            let mut cmd = std::process::Command::new("tar");
            if let Some(l) = &lvl {
                match format {
                    ArchiveFormat::TarGz => {
                        cmd.env("GZIP", l);
                    }
                    ArchiveFormat::TarBz2 => {
                        cmd.env("BZIP2", l);
                    }
                    ArchiveFormat::TarXz => {
                        cmd.env("XZ_OPT", l);
                    }
                    _ => {}
                }
            }
            run(cmd.arg(flag).arg(&dest).arg("-C").arg(parent).arg(&name))?;
        }
        ArchiveFormat::Zip => {
            let mut cmd = std::process::Command::new("zip");
            cmd.current_dir(parent).arg("-r").arg("-q");
            if let Some(l) = &lvl {
                cmd.arg(l);
            }
            cmd.arg(format!("{name}.zip")).arg(&name);
            match cmd.output() {
                Ok(output) if output.status.success() => {}
                Ok(output) => {
                    let _ = std::fs::remove_file(&dest);
                    return Err(TransferError::InvalidParams(format!(
                        "zip 压缩失败: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    )));
                }
                // 本机无 zip（如 Windows）：回退 python3 zipfile。
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let script = "import os,sys,zipfile\ndest,src,lvl=sys.argv[1],sys.argv[2],int(sys.argv[3])\nz=zipfile.ZipFile(dest,'w',zipfile.ZIP_DEFLATED,compresslevel=lvl)\nif os.path.isdir(src):\n    for r,ds,fs in os.walk(src):\n        for f in fs:\n            p=os.path.join(r,f)\n            z.write(p,os.path.relpath(p,'.'))\nelse:\n    z.write(src,os.path.basename(src))\nz.close()";
                    run(std::process::Command::new("python3")
                        .current_dir(parent)
                        .arg("-c")
                        .arg(script)
                        .arg(format!("{name}.zip"))
                        .arg(&name)
                        .arg(level.unwrap_or(6).to_string()))?;
                }
                Err(e) => {
                    return Err(TransferError::InvalidParams(format!(
                        "无法执行系统压缩工具: {e}"
                    )))
                }
            }
        }
        ArchiveFormat::Gz | ArchiveFormat::Bz2 | ArchiveFormat::Xz => {
            let tool = match format {
                ArchiveFormat::Gz => "gzip",
                ArchiveFormat::Bz2 => "bzip2",
                _ => "xz",
            };
            let out = std::fs::File::create(&dest)?;
            let mut cmd = std::process::Command::new(tool);
            cmd.arg("-c");
            if let Some(l) = &lvl {
                cmd.arg(l);
            }
            let output = cmd
                .arg(path)
                .stdout(std::process::Stdio::from(out))
                .output()
                .map_err(|e| TransferError::InvalidParams(format!("无法执行 {tool}: {e}")))?;
            if !output.status.success() {
                let _ = std::fs::remove_file(&dest);
                return Err(TransferError::InvalidParams(format!(
                    "{tool} 压缩失败: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
        }
    }
    Ok(dest)
}

/// 本地解压：打包格式解到 `dest_dir`（自动创建），返回 dest_dir；
/// 单文件格式解出 `dest_dir/<去扩展名文件名>` 并返回该文件路径。
pub fn decompress_local(archive: &Path, dest_dir: &Path) -> Result<PathBuf> {
    let format = archive_format_from_path(&archive.to_string_lossy()).ok_or_else(|| {
        TransferError::InvalidParams(format!("无法识别归档格式: {}", archive.display()))
    })?;
    std::fs::create_dir_all(dest_dir)?;
    let run = |cmd: &mut std::process::Command| -> Result<()> {
        let output = cmd
            .output()
            .map_err(|e| TransferError::InvalidParams(format!("无法执行系统解压工具: {e}")))?;
        if !output.status.success() {
            return Err(TransferError::InvalidParams(format!(
                "解压失败: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            )));
        }
        Ok(())
    };
    match format {
        ArchiveFormat::TarGz | ArchiveFormat::TarBz2 | ArchiveFormat::TarXz | ArchiveFormat::Tar => {
            let flag = match format {
                ArchiveFormat::TarGz => "-xzf",
                ArchiveFormat::TarBz2 => "-xjf",
                ArchiveFormat::TarXz => "-xJf",
                _ => "-xf",
            };
            // --no-same-owner：不恢复归档属主（root 下 tar 默认恢复，
            // 属主 uid/gid 本机不存在或未映射时整包解压失败）。
            run(std::process::Command::new("tar")
                .arg("--no-same-owner")
                .arg(flag)
                .arg(archive)
                .arg("-C")
                .arg(dest_dir))?;
            Ok(dest_dir.to_path_buf())
        }
        ArchiveFormat::Zip => {
            let mut cmd = std::process::Command::new("unzip");
            cmd.arg("-o").arg("-q").arg(archive).arg("-d").arg(dest_dir);
            match cmd.output() {
                Ok(output) if output.status.success() => {}
                Ok(output) => {
                    return Err(TransferError::InvalidParams(format!(
                        "unzip 解压失败: {}",
                        String::from_utf8_lossy(&output.stderr).trim()
                    )))
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    run(std::process::Command::new("python3")
                        .arg("-m")
                        .arg("zipfile")
                        .arg("-e")
                        .arg(archive)
                        .arg(dest_dir))?;
                }
                Err(e) => {
                    return Err(TransferError::InvalidParams(format!(
                        "无法执行系统解压工具: {e}"
                    )))
                }
            }
            Ok(dest_dir.to_path_buf())
        }
        ArchiveFormat::Gz | ArchiveFormat::Bz2 | ArchiveFormat::Xz => {
            let tool = match format {
                ArchiveFormat::Gz => "gzip",
                ArchiveFormat::Bz2 => "bzip2",
                _ => "xz",
            };
            let name = archive
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let stripped = name
                .rsplit_once('.')
                .map(|(stem, _)| stem.to_string())
                .unwrap_or(name);
            let dest = dest_dir.join(&stripped);
            let out = std::fs::File::create(&dest)?;
            let output = std::process::Command::new(tool)
                .arg("-dc")
                .arg(archive)
                .stdout(std::process::Stdio::from(out))
                .output()
                .map_err(|e| TransferError::InvalidParams(format!("无法执行 {tool}: {e}")))?;
            if !output.status.success() {
                let _ = std::fs::remove_file(&dest);
                return Err(TransferError::InvalidParams(format!(
                    "{tool} 解压失败: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                )));
            }
            Ok(dest)
        }
    }
}

/// 本地多选压缩：多个文件/目录打成一个归档（zip/tar 系），流式由系统
/// tar/zip 完成，支持取消（杀子进程）与重名处理（同名条目报错不覆盖）。
/// dest 已存在时报错。返回 dest。
pub fn compress_local_multi(
    paths: &[PathBuf],
    dest: &Path,
    format: ArchiveFormat,
    level: Option<u32>,
    cancel: Option<&TransferCancel>,
) -> Result<PathBuf> {
    format.validate_level(level)?;
    if paths.is_empty() {
        return Err(TransferError::InvalidParams("多选压缩至少选择一个文件".into()));
    }
    if format.is_single_file() {
        return Err(TransferError::InvalidParams(format!(
            "{} 只能压缩单个文件，多选请用 zip/tar.gz", format.extension())));
    }
    if dest.exists() {
        return Err(TransferError::InvalidParams(format!("压缩包已存在: {}", dest.display())));
    }
    let mut names = std::collections::HashSet::new();
    for path in paths {
        let name = path.file_name()
            .ok_or_else(|| TransferError::InvalidParams(format!("路径无效: {}", path.display())))?
            .to_string_lossy().into_owned();
        if !names.insert(name.clone()) {
            return Err(TransferError::InvalidParams(format!(
                "多选压缩存在同名条目「{name}」，请分别压缩或改名后重试")));
        }
        if !path.exists() {
            return Err(TransferError::InvalidParams(format!("路径不存在: {}", path.display())));
        }
    }
    if cancel.is_some_and(|c| c.is_cancelled()) {
        return Err(TransferError::Cancelled);
    }
    let mut cmd = match format {
        ArchiveFormat::Zip => {
            // python3 zipfile 跨平台统一（Windows 无 zip 命令也可），条目名=文件名
            // 注意不能用 Rust 字符串行续接写 Python：续接会吃掉行首
            // 缩进，脚本 IndentationError。用显式 \n + 空格拼。
            let script = "import os,sys,zipfile\ndest,lvl=sys.argv[1],int(sys.argv[2])\nz=zipfile.ZipFile(dest,'w',zipfile.ZIP_DEFLATED,compresslevel=lvl)\nfor src in sys.argv[3:]:\n    base=os.path.basename(src.rstrip('/'))\n    if os.path.isdir(src):\n        for r,ds,fs in os.walk(src):\n            for f in fs:\n                p=os.path.join(r,f)\n                z.write(p,os.path.join(base,os.path.relpath(p,src)))\n    else:\n        z.write(src,base)\nz.close()";
            let mut c = std::process::Command::new("python3");
            c.arg("-c").arg(script).arg(dest).arg(level.unwrap_or(6).to_string());
            for p in paths { c.arg(p); }
            c
        }
        _ => {
            let flag = match format {
                ArchiveFormat::TarGz => "-czf",
                ArchiveFormat::TarBz2 => "-cjf",
                ArchiveFormat::TarXz => "-cJf",
                _ => "-cf",
            };
            let mut c = std::process::Command::new("tar");
            c.arg(flag).arg(dest);
            for p in paths {
                let parent = p.parent().filter(|x| !x.as_os_str().is_empty())
                    .unwrap_or(Path::new("."));
                let name = p.file_name().unwrap().to_string_lossy().into_owned();
                c.arg("-C").arg(parent).arg(name);
            }
            c
        }
    };
    let mut child = cmd.spawn().map_err(|e| {
        TransferError::InvalidParams(format!("无法执行压缩工具: {e}"))
    })?;
    loop {
        match child.try_wait()? {
            Some(status) => {
                if status.success() {
                    return Ok(dest.to_path_buf());
                }
                let _ = std::fs::remove_file(dest);
                return Err(TransferError::InvalidParams(format!(
                    "多选压缩失败（退出码 {:?}）", status.code())));
            }
            None => {
                if cancel.is_some_and(|c| c.is_cancelled()) {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = std::fs::remove_file(dest);
                    return Err(TransferError::Cancelled);
                }
                std::thread::sleep(std::time::Duration::from_millis(100));
            }
        }
    }
}
