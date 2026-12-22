//! Windows NTFS MFT 直读（整卷、需管理员）：顺序读主文件表重建整卷树，
//! 秒级扫盘（WizTree 同原理）。任何一步失败返回 None，上层回退并行遍历。
#![cfg(windows)]

use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::os::windows::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::disk::{entry, DiskEntry, DiskScan};

fn u16le(b: &[u8], o: usize) -> u16 { u16::from_le_bytes([b[o], b[o + 1]]) }
fn u32le(b: &[u8], o: usize) -> u32 { u32::from_le_bytes(b[o..o + 4].try_into().unwrap()) }
fn u64le(b: &[u8], o: usize) -> u64 { u64::from_le_bytes(b[o..o + 8].try_into().unwrap()) }

struct Rec { parent: u64, name: String, is_dir: bool, allocated: u64, apparent: u64 }

fn parse_runs(b: &[u8]) -> Vec<(i64, u64)> {
    // (delta LCN, 簇数)
    let (mut out, mut i) = (Vec::new(), 0usize);
    while i < b.len() && b[i] != 0 {
        let (len_sz, off_sz) = ((b[i] & 0xF) as usize, (b[i] >> 4) as usize);
        if len_sz == 0 || i + 1 + len_sz + off_sz > b.len() { break; }
        let mut len = 0u64;
        for k in 0..len_sz { len |= (b[i + 1 + k] as u64) << (8 * k); }
        let mut off = 0i64;
        for k in 0..off_sz { off |= (b[i + 1 + len_sz + k] as i64) << (8 * k); }
        if off_sz > 0 && b[i + len_sz] & 0x80 != 0 { off -= 1i64 << (8 * off_sz); }
        out.push((off, len));
        i += 1 + len_sz + off_sz;
    }
    out
}

fn parse_record(b: &[u8]) -> Option<Rec> {
    if &b[0..4] != b"FILE" { return None; }
    let flags = u16le(b, 22);
    if flags & 1 == 0 { return None; } // 未使用
    let is_dir = flags & 2 != 0;
    let mut off = u16le(b, 20) as usize;
    let (mut parent, mut name, mut allocated, mut apparent, mut best_ns) = (0u64, String::new(), 0u64, 0u64, 99u8);
    while off + 16 <= b.len() {
        let ty = u32le(b, off);
        if ty == 0xFFFF_FFFF { break; }
        let len = u32le(b, off + 4) as usize;
        if len < 16 || off + len > b.len() { break; }
        let non_resident = b[off + 8] != 0;
        if ty == 0x30 && !non_resident {
            let v = off + u16le(b, off + 20) as usize;
            if v + 66 <= b.len() {
                let ns = b[v + 65];
                if ns <= best_ns {
                    best_ns = ns;
                    parent = u64le(b, v) & 0xFFFF_FFFF_FFFF;
                    let nlen = b[v + 64] as usize;
                    let units: Vec<u16> = (0..nlen).map(|i| u16le(b, v + 66 + i * 2)).collect();
                    name = String::from_utf16_lossy(&units);
                }
            }
        } else if ty == 0x80 && non_resident {
            allocated = allocated.max(u64le(b, off + 40));
            apparent = apparent.max(u64le(b, off + 48));
        } else if ty == 0x80 && !non_resident {
            apparent = apparent.max(u32le(b, off + 16) as u64);
            allocated = allocated.max(apparent);
        }
        off += len;
    }
    if name.is_empty() { return None; }
    Some(Rec { parent, name, is_dir, allocated, apparent })
}

pub fn try_scan(root: &Path, cancel: &AtomicBool, started: std::time::Instant) -> Option<DiskScan> {
    // 只对整卷根（如 C:\）启用
    let s = root.to_string_lossy().to_string();
    let drive = s.chars().next()?;
    if !(s.len() <= 3 && s[1..].starts_with(':')) { return None; }
    let mut vol = std::fs::OpenOptions::new().read(true)
        .custom_flags(0x0200_0000) // FILE_FLAG_BACKUP_SEMANTICS
        .open(format!(r"\\.\{drive}:")).ok()?;
    let mut boot = [0u8; 512];
    vol.read_exact(&mut boot).ok()?;
    if &boot[3..11] != b"NTFS    " { return None; }
    let sector = u16le(&boot, 11) as u64;
    let cluster = sector * boot[13] as u64;
    let mft_lcn = u64le(&boot, 48);
    let rec_size = if (boot[64] as i8) < 0 { 1u64 << (-(boot[64] as i8) as u32) } else { boot[64] as u64 * cluster } as usize;
    // 读 MFT 第 0 条记录，取 $DATA runs 得到整张 MFT 的簇分布
    vol.seek(SeekFrom::Start(mft_lcn * cluster)).ok()?;
    let mut rec0 = vec![0u8; rec_size];
    vol.read_exact(&mut rec0).ok()?;
    let mut runs = Vec::new();
    let mut off = u16le(&rec0, 20) as usize;
    while off + 16 <= rec0.len() {
        let ty = u32le(&rec0, off);
        if ty == 0xFFFF_FFFF { break; }
        let len = u32le(&rec0, off + 4) as usize;
        if len < 16 || off + len > rec0.len() { break; }
        if ty == 0x80 && rec0[off + 8] != 0 {
            let ro = off + u16le(&rec0, off + 32) as usize;
            runs = parse_runs(&rec0[ro..off + len]);
        }
        off += len;
    }
    if runs.is_empty() { return None; }
    let mut records: HashMap<u64, Rec> = HashMap::new();
    let (mut lcn, mut idx) = (0i64, 0u64);
    let mut buf = vec![0u8; rec_size];
    for (delta, clusters) in runs {
        lcn += delta;
        let bytes = clusters * cluster;
        vol.seek(SeekFrom::Start((lcn as u64) * cluster)).ok()?;
        let mut read = 0u64;
        while read + rec_size as u64 <= bytes {
            if cancel.load(Ordering::Relaxed) { return None; }
            if vol.read_exact(&mut buf).is_err() { break; }
            // fixup 还原
            let usa_off = u16le(&buf, 4) as usize;
            let usa_cnt = u16le(&buf, 6) as usize;
            for i in 1..usa_cnt {
                let pos = i * sector as usize - 2;
                if pos + 2 <= buf.len() && usa_off + i * 2 + 2 <= buf.len() {
                    buf[pos] = buf[usa_off + i * 2];
                    buf[pos + 1] = buf[usa_off + i * 2 + 1];
                }
            }
            if idx >= 16 {
                if let Some(r) = parse_record(&buf) { records.insert(idx, r); }
            }
            idx += 1;
            read += rec_size as u64;
        }
    }
    // 重建路径与目录聚合
    let path_of = |mut id: u64, records: &HashMap<u64, Rec>| -> Option<PathBuf> {
        let mut parts = Vec::new();
        for _ in 0..64 {
            if id == 5 { break; }
            let r = records.get(&id)?;
            parts.push(r.name.clone());
            id = r.parent;
        }
        parts.reverse();
        let mut p = PathBuf::from(format!(r"{drive}:\"));
        for part in parts { p.push(part); }
        Some(p)
    };
    let mut dir_alloc: HashMap<PathBuf, u64> = HashMap::new();
    let mut files: Vec<DiskEntry> = Vec::new();
    for (id, r) in &records {
        if r.is_dir { continue; }
        let Some(p) = path_of(*id, &records) else { continue };
        let mut d = p.parent().map(|x| x.to_path_buf());
        while let Some(dir) = d {
            *dir_alloc.entry(dir.clone()).or_default() += r.allocated;
            d = dir.parent().map(|x| x.to_path_buf());
        }
        files.push(entry(&p, false, r.allocated, r.apparent, 0, 1));
    }
    let root_buf = PathBuf::from(format!(r"{drive}:\"));
    let mut children: Vec<DiskEntry> = Vec::new();
    if let Ok(rd) = std::fs::read_dir(&root_buf) {
        for e in rd.flatten() {
            let p = e.path();
            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
            let alloc = if is_dir { dir_alloc.get(&p).copied().unwrap_or(0) }
                else { files.iter().find(|f| f.path == p.to_string_lossy()).map(|f| f.allocated).unwrap_or(0) };
            children.push(entry(&p, is_dir, alloc, alloc, 0, 1));
        }
    }
    children.sort_by_key(|c| std::cmp::Reverse(c.allocated));
    let scanned = files.len() as u64;
    let total: u64 = files.iter().map(|f| f.allocated).sum();
    let total_app: u64 = files.iter().map(|f| f.apparent).sum();
    let mut cats: HashMap<String, u64> = HashMap::new();
    for f in &files { *cats.entry(f.category.clone()).or_default() += f.allocated; }
    let mut categories: Vec<(String, u64)> = cats.into_iter().collect();
    categories.sort_by_key(|c| std::cmp::Reverse(c.1));
    files.sort_by_key(|c| std::cmp::Reverse(c.allocated));
    files.truncate(200);
    Some(DiskScan {
        root: root_buf.to_string_lossy().to_string(), engine: "NTFS MFT 直读".into(),
        total_allocated: total, total_apparent: total_app, scanned,
        elapsed_ms: started.elapsed().as_millis() as u64,
        children, largest: files, categories, unread: vec![], unread_count: 0,
        notes: vec!["MFT 直读整卷（管理员），硬链接按记录计".into()],
        reconcile: None, cancelled: false,
    })
}
