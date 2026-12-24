use super::*;

// ---------- SFTP（落 root 目录） ----------

use russh_sftp::protocol::{
    Attrs, Data, File, FileAttributes, Handle, Name, OpenFlags, Status, StatusCode,
};

pub(super) enum SftpHandle {
    File(std::fs::File, PathBuf),
    Dir(Vec<File>),
}

pub(super) struct MockSftp {
    pub(super) root: PathBuf,
    pub(super) config: Arc<MockConfig>,
    pub(super) handles: HashMap<String, SftpHandle>,
    pub(super) next: u64,
    /// setstat chmod 记录（Windows 无 mode，attrs 回读靠它；Unix 与真 chmod 一致）
    pub(super) mode_overrides: HashMap<PathBuf, u32>,
}

impl MockSftp {
    pub(super) fn resolve(&self, path: &str) -> PathBuf {
        let mut out = self.root.clone();
        for comp in Path::new(path).components() {
            match comp {
                Component::Normal(c) => out.push(c),
                Component::ParentDir => {
                    if out != self.root {
                        out.pop();
                    }
                }
                _ => {}
            }
        }
        out
    }

    pub(super) fn attrs(&self, path: &Path, follow: bool) -> Result<FileAttributes, StatusCode> {
        let meta = if follow {
            std::fs::metadata(path)
        } else {
            std::fs::symlink_metadata(path)
        }
        .map_err(|e| io_status(&e))?;
        Ok(self.attrs_of(&meta, Some(path)))
    }

    pub(super) fn attrs_of(&self, meta: &std::fs::Metadata, path: Option<&Path>) -> FileAttributes {
        let mut attrs = FileAttributes::default();
        if !self.config.sftp_omit_size {
            attrs.size = Some(self.config.sftp_size_override.unwrap_or(meta.len()));
        }
        attrs.user = Some("mockuser".into());
        attrs.group = Some("mockgroup".into());
        let mode_override = path.and_then(|p| self.mode_overrides.get(p)).copied();
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            attrs.uid = Some(meta.uid());
            attrs.gid = Some(meta.gid());
            attrs.permissions = Some(match mode_override {
                Some(m) => (meta.mode() & 0o170000) | (m & 0o7777),
                None => meta.mode(),
            });
            attrs.mtime = Some(meta.mtime() as u32);
            attrs.atime = Some(meta.atime() as u32);
        }
        #[cfg(not(unix))]
        {
            // Windows 无 uid/gid/mode：合成 SFTP 权限位，chmod 回读走 override
            attrs.uid = Some(0);
            attrs.gid = Some(0);
            let (type_bits, default_mode) = if meta.file_type().is_symlink() {
                (0o120000, 0o777)
            } else if meta.is_dir() {
                (0o040000, 0o755)
            } else if meta.permissions().readonly() {
                (0o100000, 0o444)
            } else {
                (0o100000, 0o644)
            };
            attrs.permissions = Some(type_bits | mode_override.map(|m| m & 0o7777).unwrap_or(default_mode));
            let secs = |t: std::io::Result<std::time::SystemTime>| {
                t.ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_secs() as u32)
            };
            attrs.mtime = secs(meta.modified());
            attrs.atime = secs(meta.accessed());
        }
        attrs
    }

    pub(super) fn ok(&self, id: u32) -> Status {
        Status {
            id,
            status_code: StatusCode::Ok,
            error_message: "Ok".into(),
            language_tag: "en".into(),
        }
    }
}

pub(super) fn io_status(e: &std::io::Error) -> StatusCode {
    match e.kind() {
        std::io::ErrorKind::NotFound => StatusCode::NoSuchFile,
        std::io::ErrorKind::PermissionDenied => StatusCode::PermissionDenied,
        _ => StatusCode::Failure,
    }
}

impl russh_sftp::server::Handler for MockSftp {
    type Error = StatusCode;

    fn unimplemented(&self) -> StatusCode {
        StatusCode::OpUnsupported
    }

    async fn open(
        &mut self,
        id: u32,
        filename: String,
        pflags: OpenFlags,
        _attrs: FileAttributes,
    ) -> Result<Handle, StatusCode> {
        let path = self.resolve(&filename);
        let mut opts = std::fs::OpenOptions::new();
        opts.read(pflags.contains(OpenFlags::READ));
        opts.write(
            pflags.contains(OpenFlags::WRITE)
                || pflags.contains(OpenFlags::APPEND)
                || pflags.contains(OpenFlags::CREATE),
        );
        opts.append(pflags.contains(OpenFlags::APPEND));
        opts.create(pflags.contains(OpenFlags::CREATE));
        opts.truncate(pflags.contains(OpenFlags::TRUNCATE));
        let file = opts.open(&path).map_err(|e| io_status(&e))?;
        self.next += 1;
        let handle = format!("h{}", self.next);
        self.handles.insert(handle.clone(), SftpHandle::File(file, path));
        Ok(Handle { id, handle })
    }

    async fn close(&mut self, id: u32, handle: String) -> Result<Status, StatusCode> {
        self.handles.remove(&handle);
        Ok(self.ok(id))
    }

    async fn read(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        len: u32,
    ) -> Result<Data, StatusCode> {
        use std::io::{Read, Seek, SeekFrom};
        match self.handles.get_mut(&handle) {
            Some(SftpHandle::File(file, _)) => {
                file.seek(SeekFrom::Start(offset)).map_err(|e| io_status(&e))?;
                let mut buf = vec![0u8; len as usize];
                let n = file.read(&mut buf).map_err(|e| io_status(&e))?;
                if n == 0 {
                    return Err(StatusCode::Eof);
                }
                buf.truncate(n);
                Ok(Data { id, data: buf })
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn write(
        &mut self,
        id: u32,
        handle: String,
        offset: u64,
        data: Vec<u8>,
    ) -> Result<Status, StatusCode> {
        use std::io::{Seek, SeekFrom, Write};
        if self.config.sftp_drop_writes {
            return Ok(self.ok(id));
        }
        match self.handles.get_mut(&handle) {
            Some(SftpHandle::File(file, _)) => {
                file.seek(SeekFrom::Start(offset)).map_err(|e| io_status(&e))?;
                file.write_all(&data).map_err(|e| io_status(&e))?;
                file.flush().map_err(|e| io_status(&e))?;
                Ok(self.ok(id))
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn lstat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: self.attrs(&self.resolve(&path), false)? })
    }

    async fn stat(&mut self, id: u32, path: String) -> Result<Attrs, StatusCode> {
        Ok(Attrs { id, attrs: self.attrs(&self.resolve(&path), true)? })
    }

    async fn fstat(&mut self, id: u32, handle: String) -> Result<Attrs, StatusCode> {
        match self.handles.get(&handle) {
            Some(SftpHandle::File(file, path)) => {
                let meta = file.metadata().map_err(|e| io_status(&e))?;
                let path = path.clone();
                Ok(Attrs { id, attrs: self.attrs_of(&meta, Some(&path)) })
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn setstat(
        &mut self,
        id: u32,
        path: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        let path = self.resolve(&path);
        if !path.exists() {
            return Err(StatusCode::NoSuchFile);
        }
        if let Some(mode) = attrs.permissions {
            self.mode_overrides.insert(path.clone(), mode & 0o7777);
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode & 0o7777))
                    .map_err(|e| io_status(&e))?;
            }
            #[cfg(not(unix))]
            {
                // Windows 只映射只读位，完整 mode 靠 mode_overrides 回读
                if let Ok(meta) = std::fs::metadata(&path) {
                    let mut perms = meta.permissions();
                    perms.set_readonly(mode & 0o200 == 0);
                    let _ = std::fs::set_permissions(&path, perms);
                }
            }
        }
        if attrs.uid.is_some() || attrs.gid.is_some() {
            // mock 不真改属主（无权限），回读仍是原 uid/gid；chmod 路径已真生效。
            let _ = (attrs.uid, attrs.gid);
        }
        if let Some(size) = attrs.size {
            let f = std::fs::OpenOptions::new()
                .write(true)
                .open(&path)
                .map_err(|e| io_status(&e))?;
            f.set_len(size).map_err(|e| io_status(&e))?;
        }
        Ok(self.ok(id))
    }

    async fn fsetstat(
        &mut self,
        id: u32,
        handle: String,
        attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        match self.handles.get(&handle) {
            Some(SftpHandle::File(file, _)) => {
                if let Some(size) = attrs.size {
                    file.set_len(size).map_err(|e| io_status(&e))?;
                }
                Ok(self.ok(id))
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn opendir(&mut self, id: u32, path: String) -> Result<Handle, StatusCode> {
        let dir = self.resolve(&path);
        let mut files = Vec::new();
        for entry in std::fs::read_dir(&dir).map_err(|e| io_status(&e))? {
            let entry = entry.map_err(|e| io_status(&e))?;
            let meta = std::fs::symlink_metadata(entry.path()).map_err(|e| io_status(&e))?;
            files.push(File::new(
                entry.file_name().to_string_lossy().into_owned(),
                self.attrs_of(&meta, Some(&entry.path())),
            ));
        }
        if self.config.sftp_illegal_name {
            let mut attrs = FileAttributes::default();
            attrs.permissions = Some(0o100644);
            attrs.size = Some(1);
            files.push(File::new("bad/name.txt", attrs));
        }
        files.sort_by(|a, b| a.filename.cmp(&b.filename));
        self.next += 1;
        let handle = format!("h{}", self.next);
        self.handles.insert(handle.clone(), SftpHandle::Dir(files));
        Ok(Handle { id, handle })
    }

    async fn readdir(&mut self, id: u32, handle: String) -> Result<Name, StatusCode> {
        match self.handles.get_mut(&handle) {
            Some(SftpHandle::Dir(files)) => {
                if files.is_empty() {
                    Err(StatusCode::Eof)
                } else {
                    Ok(Name { id, files: std::mem::take(files) })
                }
            }
            _ => Err(StatusCode::Failure),
        }
    }

    async fn remove(&mut self, id: u32, filename: String) -> Result<Status, StatusCode> {
        std::fs::remove_file(self.resolve(&filename)).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn mkdir(
        &mut self,
        id: u32,
        path: String,
        _attrs: FileAttributes,
    ) -> Result<Status, StatusCode> {
        std::fs::create_dir(self.resolve(&path)).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn rmdir(&mut self, id: u32, path: String) -> Result<Status, StatusCode> {
        std::fs::remove_dir(self.resolve(&path)).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn realpath(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        let resolved = self.resolve(&path);
        let rel = resolved
            .strip_prefix(&self.root)
            .map(|p| format!("/{}", p.display()))
            .unwrap_or_else(|_| "/".into());
        Ok(Name { id, files: vec![File::dummy(rel)] })
    }

    async fn rename(
        &mut self,
        id: u32,
        oldpath: String,
        newpath: String,
    ) -> Result<Status, StatusCode> {
        let (old, new) = (self.resolve(&oldpath), self.resolve(&newpath));
        if new.exists() {
            // 标准 SFTP rename 拒绝覆盖（OpenSSH 行为），逼客户端走删后改名兜底。
            return Err(StatusCode::Failure);
        }
        std::fs::rename(&old, &new).map_err(|e| io_status(&e))?;
        Ok(self.ok(id))
    }

    async fn readlink(&mut self, id: u32, path: String) -> Result<Name, StatusCode> {
        let target = std::fs::read_link(self.resolve(&path)).map_err(|e| io_status(&e))?;
        Ok(Name {
            id,
            files: vec![File::dummy(target.to_string_lossy().into_owned())],
        })
    }

    async fn symlink(
        &mut self,
        id: u32,
        linkpath: String,
        targetpath: String,
    ) -> Result<Status, StatusCode> {
        let link = self.resolve(&linkpath);
        #[cfg(unix)]
        std::os::unix::fs::symlink(&targetpath, &link).map_err(|e| io_status(&e))?;
        #[cfg(windows)]
        {
            // 目标是目录必须 symlink_dir、否则 symlink_file；相对目标按链接父目录解析
            let target_abs = if targetpath.starts_with('/') {
                self.resolve(&targetpath)
            } else {
                link.parent().map(|p| p.join(&targetpath)).unwrap_or_else(|| PathBuf::from(&targetpath))
            };
            if target_abs.is_dir() {
                std::os::windows::fs::symlink_dir(&targetpath, &link)
            } else {
                std::os::windows::fs::symlink_file(&targetpath, &link)
            }
            .map_err(|e| io_status(&e))?;
        }
        #[cfg(not(any(unix, windows)))]
        return Err(StatusCode::OpUnsupported);
        Ok(self.ok(id))
    }
}
