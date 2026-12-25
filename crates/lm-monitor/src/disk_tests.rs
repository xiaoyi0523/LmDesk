//! disk.rs 单测：流式聚合 TopN 堆 + 回收站跨盘复制校验/符号链接安全。

use super::disk_trash::*;
use super::*;

fn tmpdir(tag: &str) -> PathBuf {
    static SEQ: AtomicU64 = AtomicU64::new(0);
    let dir = std::env::temp_dir().join(format!("lm-disk-test-{}-{tag}-{}",
        std::process::id(), SEQ.fetch_add(1, Ordering::Relaxed)));
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[test]
fn scan_tmp_tree() {
    let dir = tmpdir("scan");
    let sub = dir.join("node_modules/pkg");
    std::fs::create_dir_all(&sub).unwrap();
    std::fs::write(sub.join("big.bin"), vec![7u8; 100_000]).unwrap();
    std::fs::write(dir.join("a.log"), vec![1u8; 5_000]).unwrap();
    let cancel = AtomicBool::new(false);
    let scan = scan_local(dir.to_str().unwrap(), &cancel, &|_, _| {}).unwrap();
    assert!(scan.total_allocated >= 100_000);
    assert_eq!(scan.children[0].name, "node_modules");
    assert!(scan.categories.iter().any(|(c, _)| c == "构建产物"));
    assert!(category_of("/var/lib/mysql/x.ibd").2);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn topn_heap_bounded_and_aggregates_exact() {
    let root = Path::new("/scan");
    let mut acc = Acc::new(true);
    for i in 0..10_000u64 {
        acc.add_file(root, &root.join(format!("sub/f{i}.bin")), i, i, 0, 1);
    }
    assert_eq!(acc.largest.len(), LARGEST_CAP);
    let largest = std::mem::replace(&mut acc.largest, TopN::new(0)).into_sorted_desc();
    assert_eq!(largest.len(), 200);
    assert_eq!(largest[0].allocated, 9_999);
    assert_eq!(largest[199].allocated, 9_800);
    let expect_total: u64 = (0..10_000u64).sum();
    assert_eq!(acc.total_alloc, expect_total);
    assert_eq!(acc.child.get(Path::new("/scan/sub")).copied(), Some((expect_total, expect_total, 10_000)));
    assert_eq!(acc.child.len(), 1, "只保留直属子目录一层");
    let cats = acc.finish_categories();
    assert_eq!(cats.iter().map(|c| c.1).sum::<u64>(), expect_total);
    // 根目录直属文件同样有界
    for i in 0..6_000u64 {
        acc.add_file(root, &root.join(format!("r{i}.bin")), 1, 1, 0, 1);
    }
    assert_eq!(acc.root_files.len(), ROOT_FILES_CAP);
    assert_eq!(acc.scanned, 16_000);
}

#[test]
fn remote_aggregate() {
    let lines = "d\t0\t0\t0\t/var/log\nd\t0\t0\t0\t/var/lib\nf\t4096\t100\t1700000000\t/var/log/a.log\nf\t8192\t200\t1700000000\t/var/lib/b.bin\nu\t0\t0\t0\t/var/secret\n";
    let scan = aggregate_remote("/var", lines, std::time::Instant::now());
    assert_eq!(scan.total_allocated, 12288);
    assert_eq!(scan.unread_count, 1);
    assert_eq!(scan.children.len(), 2);
    // 大量远程行：largest 仍固定 200，合计精确
    let mut many = String::from("d\t0\t0\t0\t/var/log\n");
    for i in 0..5_000u64 {
        many.push_str(&format!("f\t{i}\t{i}\t1700000000\t/var/log/f{i}.log\n"));
    }
    let scan = aggregate_remote("/var", &many, std::time::Instant::now());
    assert_eq!(scan.largest.len(), 200);
    assert_eq!(scan.total_allocated, (0..5_000u64).sum::<u64>());
    assert_eq!(scan.children[0].allocated, scan.total_allocated);
}

#[cfg(unix)]
fn trash_one(src: &Path, trash: &Path, info: &Path, force_copy: bool) -> Result<(), String> {
    let md = std::fs::symlink_metadata(src).unwrap();
    move_to_trash(src, &md, trash, Some(info), force_copy)
}

#[cfg(unix)]
#[test]
fn trash_same_fs_collision_dir_and_broken_link() {
    let base = tmpdir("samefs");
    let (trash, info) = (base.join("trash/files"), base.join("trash/info"));
    std::fs::create_dir_all(&trash).unwrap();
    std::fs::write(trash.join("a.txt"), b"old").unwrap();
    let src = base.join("a.txt");
    std::fs::write(&src, b"new").unwrap();
    trash_one(&src, &trash, &info, false).unwrap();
    assert!(!src.exists());
    assert_eq!(std::fs::read(trash.join("a.txt")).unwrap(), b"old", "同名旧文件不被覆盖");
    assert_eq!(std::fs::read(trash.join("a.txt.1")).unwrap(), b"new");
    let info_body = std::fs::read_to_string(info.join("a.txt.1.trashinfo")).unwrap();
    assert!(info_body.contains("Path=") && info_body.contains("a.txt"), "{info_body}");
    // 真实目录同盘 rename 到占位空目录上
    let dir_src = base.join("tree");
    std::fs::create_dir_all(dir_src.join("sub")).unwrap();
    std::fs::write(dir_src.join("sub/x.bin"), b"x").unwrap();
    trash_one(&dir_src, &trash, &info, false).unwrap();
    assert_eq!(std::fs::read(trash.join("tree/sub/x.bin")).unwrap(), b"x");
    // 断链可移入，只移链接本身
    let link = base.join("broken");
    std::os::unix::fs::symlink(base.join("nope"), &link).unwrap();
    trash_one(&link, &trash, &info, false).unwrap();
    assert_eq!(std::fs::read_link(trash.join("broken")).unwrap(), base.join("nope"));
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn trash_cross_device_tree_links_not_followed() {
    let base = tmpdir("xdev");
    let (trash, info) = (base.join("trash/files"), base.join("trash/info"));
    let outside = base.join("outside.bin");
    std::fs::write(&outside, b"outside-data").unwrap();
    let src = base.join("tree");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("sub/big.bin"), vec![9u8; 300_000]).unwrap();
    std::fs::write(src.join("empty.log"), b"").unwrap();
    std::os::unix::fs::symlink(&outside, src.join("link-out")).unwrap();
    std::os::unix::fs::symlink(src.join("sub"), src.join("link-dir")).unwrap();
    std::os::unix::fs::symlink(base.join("gone"), src.join("link-broken")).unwrap();
    trash_one(&src, &trash, &info, true).unwrap();
    assert!(!src.exists(), "校验通过后源被删除");
    let dest = trash.join("tree");
    assert_eq!(std::fs::read(dest.join("sub/big.bin")).unwrap(), vec![9u8; 300_000]);
    assert_eq!(std::fs::read_link(dest.join("link-out")).unwrap(), outside);
    assert_eq!(std::fs::read_link(dest.join("link-dir")).unwrap(), src.join("sub"));
    assert_eq!(std::fs::read_link(dest.join("link-broken")).unwrap(), base.join("gone"));
    assert_eq!(std::fs::read(&outside).unwrap(), b"outside-data", "链接目标未被动");
    let leftovers: Vec<_> = std::fs::read_dir(&trash).unwrap().flatten()
        .filter(|e| e.file_name().to_string_lossy().contains("partial")).collect();
    assert!(leftovers.is_empty(), "无暂存残留");
    assert!(info.join("tree.trashinfo").exists());
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn trash_cross_device_symlink_to_dir_moves_link_only() {
    let base = tmpdir("xlink");
    let (trash, info) = (base.join("trash/files"), base.join("trash/info"));
    let real = base.join("real");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("keep.bin"), b"keep").unwrap();
    let link = base.join("linkdir");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    trash_one(&link, &trash, &info, true).unwrap();
    assert_eq!(std::fs::read_link(trash.join("linkdir")).unwrap(), real);
    assert_eq!(std::fs::read(real.join("keep.bin")).unwrap(), b"keep", "目标目录原样保留");
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn trash_cross_device_special_file_aborts_and_cleans() {
    let base = tmpdir("fifo");
    let (trash, info) = (base.join("trash/files"), base.join("trash/info"));
    let src = base.join("tree");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.bin"), b"data").unwrap();
    let ok = std::process::Command::new("mkfifo").arg(src.join("pipe")).status().unwrap();
    assert!(ok.success());
    let err = trash_one(&src, &trash, &info, true).unwrap_err();
    assert!(err.contains("特殊文件"), "{err}");
    assert_eq!(std::fs::read(src.join("a.bin")).unwrap(), b"data", "失败后源原样保留");
    assert_eq!(std::fs::read_dir(&trash).unwrap().count(), 0, "占位与暂存已清理");
    assert_eq!(std::fs::read_dir(&info).unwrap().count(), 0, "info 已清理");
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn trash_refuses_inside_trash_and_ancestor() {
    let base = tmpdir("guard");
    let (trash, info) = (base.join("trash/files"), base.join("trash/info"));
    std::fs::create_dir_all(&trash).unwrap();
    let inside = trash.join("x.bin");
    std::fs::write(&inside, b"x").unwrap();
    let err = trash_one(&inside, &trash, &info, false).unwrap_err();
    assert!(err.contains("已在回收站内"), "{err}");
    assert!(inside.exists());
    // 回收站位于待删目录内
    let big = base.join("big");
    let inner_trash = big.join("trash/files");
    std::fs::create_dir_all(&inner_trash).unwrap();
    let err = trash_one(&big, &inner_trash, &big.join("trash/info"), false).unwrap_err();
    assert!(err.contains("回收站位于待删目录内"), "{err}");
    assert!(big.exists());
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn copy_verify_detects_corruption_and_counts() {
    let base = tmpdir("verify");
    let src = base.join("f.bin");
    std::fs::write(&src, vec![3u8; 10_000]).unwrap();
    let dst = base.join("copy.bin");
    let md = std::fs::symlink_metadata(&src).unwrap();
    assert_eq!(copy_file_verified(&src, &dst, &md).unwrap().0, 10_000);
    // 篡改副本后按原哈希复核必须报错
    let (len, fnv, hash) = {
        let data = std::fs::read(&src).unwrap();
        let mut h = std::collections::hash_map::DefaultHasher::new();
        std::hash::Hasher::write(&mut h, &data);
        (data.len() as u64, fnv1a(0xcbf2_9ce4_8422_2325, &data), std::hash::Hasher::finish(&h))
    };
    verify_file_hash(&dst, len, fnv, hash).unwrap();
    std::fs::write(&dst, vec![4u8; 10_000]).unwrap();
    assert!(verify_file_hash(&dst, len, fnv, hash).is_err());
    // 整树统计
    let tree = base.join("tree");
    std::fs::create_dir_all(tree.join("sub")).unwrap();
    std::fs::write(tree.join("a.bin"), b"12345").unwrap();
    std::os::unix::fs::symlink(tree.join("a.bin"), tree.join("ln")).unwrap();
    let (stats, _manifest) = copy_tree_verified(&tree, &base.join("tree-copy")).unwrap();
    assert_eq!(stats, CopyStats { files: 1, dirs: 2, links: 1, bytes: 5 });
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn trashinfo_encoding_and_date() {
    assert_eq!(format_utc(1_700_000_000), "2023-11-14T22:13:20");
    assert_eq!(format_utc(0), "1970-01-01T00:00:00");
    assert_eq!(percent_encode_path(Path::new("/tmp/a b/中文")),
        "/tmp/a%20b/%E4%B8%AD%E6%96%87");
}

#[cfg(unix)]
#[test]
fn r12_manifest_detects_concurrent_change_and_keeps_source() {
    // 复制完成后源被改/新增/替换：清单复核必须发现，删除中止留源
    let base = tmpdir("r12-change");
    let src = base.join("tree");
    std::fs::create_dir_all(src.join("sub")).unwrap();
    std::fs::write(src.join("a.bin"), b"aaaa").unwrap();
    std::fs::write(src.join("sub/b.bin"), b"bbbb").unwrap();
    let (_stats, manifest) =
        copy_tree_verified(&src, &base.join("copy")).unwrap();
    // 1) 同大小改内容（mtime 可能同秒，哈希兜底）
    std::fs::write(src.join("a.bin"), b"zzzz").unwrap();
    let err = verify_source_manifest(&src, &manifest).unwrap_err();
    assert!(err.contains("变化"), "{err}");
    std::fs::write(src.join("a.bin"), b"aaaa").unwrap();
    // 内容恢复但 ctime 已变，仍应判变化（保守留源）
    assert!(verify_source_manifest(&src, &manifest).is_err());
    // 2) 新增文件
    let (_s, manifest2) = copy_tree_verified(&src, &base.join("copy2")).unwrap();
    std::fs::write(src.join("sub/new.bin"), b"new").unwrap();
    let err = verify_source_manifest(&src, &manifest2).unwrap_err();
    assert!(err.contains("新增") || err.contains("变化"), "{err}");
    // delete_manifest_tree 同样拒绝且一条不删
    let failure = delete_manifest_tree(&src, &manifest2).unwrap_err();
    assert!(!failure.deleted_any);
    assert!(src.join("a.bin").exists() && src.join("sub/new.bin").exists());
    // 3) 文件被替换（新 inode 同路径同内容）
    std::fs::remove_file(src.join("sub/new.bin")).unwrap();
    let (_s, manifest3) = copy_tree_verified(&src, &base.join("copy3")).unwrap();
    std::fs::remove_file(src.join("a.bin")).unwrap();
    std::fs::write(src.join("a.bin"), b"aaaa").unwrap();
    assert!(verify_source_manifest(&src, &manifest3).is_err(),
        "inode 变化必须被发现");
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn r12_quarantine_isolates_new_writes_at_original_path() {
    // 隔离改名后按原路径新建的文件不进隔离树、不会被删；
    // 隔离树按清单删净。模拟跨卷流程的后半段。
    let base = tmpdir("r12-quarantine");
    let src = base.join("tree");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("a.bin"), b"old").unwrap();
    let (_stats, manifest) =
        copy_tree_verified(&src, &base.join("copy")).unwrap();
    let quarantine = quarantine_source(&src, true).unwrap();
    assert!(!src.exists() && quarantine.exists());
    // 并发 writer 按原路径新建目录+文件
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("fresh.bin"), b"fresh").unwrap();
    delete_manifest_tree(&quarantine, &manifest).unwrap();
    assert!(!quarantine.exists(), "隔离树已按清单删净");
    assert_eq!(std::fs::read(src.join("fresh.bin")).unwrap(), b"fresh",
        "隔离后新建的内容不得被删");
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn r12_cross_device_aborts_and_restores_when_source_changes() {
    // 全流程：writer 在复制期间持续改文件，最终要么成功移入
    // （副本与源一致）要么中止恢复源，绝不出现源没了副本是旧的。
    // 用大文件拉长复制窗口，writer 线程改尾部字节。
    let base = tmpdir("r12-writer");
    let (trash, info) = (base.join("trash/files"), base.join("trash/info"));
    let src = base.join("big.bin");
    std::fs::write(&src, vec![7u8; 32 * 1024 * 1024]).unwrap();
    let src2 = src.clone();
    let writer = std::thread::spawn(move || {
        for i in 0..200u8 {
            use std::io::{Seek, SeekFrom, Write};
            if let Ok(mut f) = std::fs::OpenOptions::new().write(true).open(&src2) {
                let _ = f.seek(SeekFrom::Start(1024));
                let _ = f.write_all(&[i]);
            }
            std::thread::sleep(std::time::Duration::from_millis(2));
        }
    });
    let result = trash_one(&src, &trash, &info, true);
    writer.join().unwrap();
    match result {
        Ok(()) => {
            // 成功则源已删、回收站副本存在且大小一致
            assert!(!src.exists());
            assert_eq!(std::fs::metadata(trash.join("big.bin")).unwrap().len(),
                32 * 1024 * 1024);
        }
        Err(e) => {
            // 中止则源必须还在（恢复回原路径或隔离路径在报错里）
            assert!(src.exists() || e.contains("隔离路径"),
                "中止后源不得消失: {e}");
            if src.exists() {
                assert_eq!(std::fs::metadata(&src).unwrap().len(),
                    32 * 1024 * 1024);
            }
        }
    }
    std::fs::remove_dir_all(&base).unwrap();
}

#[cfg(unix)]
#[test]
fn r12_hardlink_and_sparse_preserved() {
    use std::os::unix::fs::MetadataExt;
    let base = tmpdir("r12-links");
    let src = base.join("tree");
    std::fs::create_dir_all(&src).unwrap();
    std::fs::write(src.join("orig.bin"), b"shared").unwrap();
    std::fs::hard_link(src.join("orig.bin"), src.join("alias.bin")).unwrap();
    // 稀疏文件：头尾有数据、中间 4MB 洞
    {
        use std::io::{Seek, SeekFrom, Write};
        let mut f = std::fs::File::create(src.join("sparse.bin")).unwrap();
        f.write_all(b"head").unwrap();
        f.seek(SeekFrom::Start(4 * 1024 * 1024)).unwrap();
        f.write_all(b"tail").unwrap();
    }
    let dest = base.join("copy");
    let (_stats, _manifest) = copy_tree_verified(&src, &dest).unwrap();
    assert_eq!(std::fs::metadata(dest.join("orig.bin")).unwrap().ino(),
        std::fs::metadata(dest.join("alias.bin")).unwrap().ino(),
        "硬链接关系保留");
    let sparse = std::fs::read(dest.join("sparse.bin")).unwrap();
    assert_eq!(sparse.len(), 4 * 1024 * 1024 + 4);
    assert_eq!(&sparse[..4], b"head");
    assert_eq!(&sparse[sparse.len() - 4..], b"tail");
    assert!(sparse[100..1000].iter().all(|&b| b == 0));
    std::fs::remove_dir_all(&base).unwrap();
}

#[test]
fn index_drill_and_back_without_rescan() {
    let dir = tmpdir("index");
    std::fs::create_dir_all(dir.join("a/b/c")).unwrap();
    std::fs::create_dir_all(dir.join("empty")).unwrap();
    std::fs::write(dir.join("a/b/c/deep.bin"), vec![1u8; 50_000]).unwrap();
    std::fs::write(dir.join("a/top.log"), vec![1u8; 2_000]).unwrap();
    std::fs::write(dir.join("root.txt"), b"hi").unwrap();
    let cancel = AtomicBool::new(false);
    let scan = scan_local(dir.to_str().unwrap(), &cancel, &|_, _| {}).unwrap();
    assert!(scan.index_complete && scan.index_nodes >= 7);
    let ix = scan.index.as_ref().expect("扫描必须带目录索引");
    // 根一级：a/empty/root.txt，a 的大小与文件数是整棵子树合计
    let root_view = ix.view(dir.to_str().unwrap()).unwrap();
    assert_eq!(root_view.parent_path, None);
    assert_eq!(root_view.file_count, 3);
    let a = root_view.children.iter().find(|c| c.name == "a").unwrap();
    assert_eq!(a.file_count, 2);
    assert!(a.allocated >= 50_000);
    assert!(root_view.children.iter().any(|c| c.name == "empty" && c.file_count == 0));
    // 下钻两级只查索引：a -> b -> c，parent 链可返回上级
    let a_view = ix.view(&a.path).unwrap();
    assert_eq!(a_view.parent_path.as_deref(), Some(dir.to_str().unwrap()));
    assert_eq!(a_view.children.len(), 2);
    let b = a_view.children.iter().find(|c| c.name == "b").unwrap();
    let b_view = ix.view(&b.path).unwrap();
    assert_eq!(b_view.parent_path.as_deref(), Some(a.path.as_str()));
    let c = &b_view.children[0];
    let c_view = ix.view(&c.path).unwrap();
    assert_eq!(c_view.children[0].name, "deep.bin");
    assert_eq!(c_view.file_count, 1);
    assert!(!c_view.categories.is_empty());
    // 索引外路径/文件路径明确报错，不假装有数据
    assert!(ix.view("/definitely/not/here").is_err());
    assert!(ix.view(&c_view.children[0].path).is_err());
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn remote_index_covers_all_levels_and_empty_dirs() {
    let lines = "f\t4096\t100\t1700000000\t/var/log/app/a.log\nf\t8192\t200\t1700000000\t/var/log/b.log\nd\t0\t0\t1700000000\t/var/log\nd\t0\t0\t1700000000\t/var/log/app\nd\t0\t0\t1700000000\t/var/empty\n";
    let scan = aggregate_remote("/var", lines, std::time::Instant::now());
    let ix = scan.index.as_ref().expect("远程扫描必须带目录索引");
    let log = ix.view("/var/log").unwrap();
    assert_eq!(log.file_count, 2);
    assert_eq!(log.total_allocated, 12288);
    assert_eq!(log.parent_path.as_deref(), Some("/var"));
    let app = ix.view("/var/log/app").unwrap();
    assert_eq!(app.children[0].name, "a.log");
    assert!(scan.children.iter().any(|c| c.name == "empty"));
}

#[test]
fn acc_merge_overlapping_dirs_index_and_topn() {
    // 两线程局部聚合：同名目录分片、文件不重叠，reduce 后索引
    // 目录合并为一个节点、合计/TopN 精确。
    let root = Path::new("/scan");
    let mut a = Acc::with_index(root, false);
    a.add_dir(&root.join("sub"), 0);
    a.add_file(root, &root.join("sub/a.bin"), 100, 100, 0, 1);
    a.add_file(root, &root.join("top.bin"), 50, 50, 0, 1);
    let mut b = Acc::with_index(root, false);
    b.add_dir(&root.join("sub"), 0);
    b.add_dir(&root.join("sub/nested"), 0);
    b.add_file(root, &root.join("sub/b.bin"), 200, 200, 0, 1);
    b.add_file(root, &root.join("sub/nested/c.bin"), 300, 300, 0, 1);
    a.merge(b);
    assert_eq!(a.total_alloc, 650);
    assert_eq!(a.scanned, 4);
    assert_eq!(a.child.get(Path::new("/scan/sub")).copied(), Some((600, 600, 3)));
    let scan = finish(root, "test", a, std::time::Instant::now(), false, Vec::new());
    assert_eq!(scan.largest[0].allocated, 300);
    let index = scan.index.expect("index");
    assert!(index.complete);
    let view = index.view("/scan/sub").unwrap();
    assert_eq!(view.total_allocated, 600);
    assert_eq!(view.file_count, 3);
    let names: Vec<&str> = view.children.iter().map(|c| c.name.as_str()).collect();
    assert!(names.contains(&"a.bin") && names.contains(&"b.bin")
        && names.contains(&"nested"), "{names:?}");
    let nested = index.view("/scan/sub/nested").unwrap();
    assert_eq!(nested.total_allocated, 300);
}

#[cfg(unix)]
#[test]
fn scan_local_hardlink_counted_once_across_dirs() {
    let dir = tmpdir("hardlink");
    std::fs::create_dir_all(dir.join("x")).unwrap();
    std::fs::create_dir_all(dir.join("y")).unwrap();
    std::fs::write(dir.join("x/big.bin"), vec![3u8; 50_000]).unwrap();
    std::fs::hard_link(dir.join("x/big.bin"), dir.join("y/big-link.bin")).unwrap();
    std::fs::write(dir.join("y/small.bin"), vec![1u8; 1_000]).unwrap();
    let cancel = AtomicBool::new(false);
    let scan = scan_local(dir.to_str().unwrap(), &cancel, &|_, _| {}).unwrap();
    // 硬链接两份只计一份：scanned=2，合计约 51k 而非 101k
    assert_eq!(scan.scanned, 2, "硬链接第二份不应计入 scanned");
    assert!(scan.total_allocated < 70_000, "total={}", scan.total_allocated);
    assert!(scan.total_allocated >= 50_000);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn scan_local_stage_flush_many_files() {
    // 超过单线程局部 flush 阈值（32768）的文件量：阶段性 reduce
    // 后合计/scanned/索引完整性不丢。
    let dir = tmpdir("many");
    let per_dir = 4_000usize;
    let dirs = 10usize;
    for d in 0..dirs {
        let sub = dir.join(format!("d{d}"));
        std::fs::create_dir_all(&sub).unwrap();
        for i in 0..per_dir {
            std::fs::write(sub.join(format!("f{i}.bin")), b"x").unwrap();
        }
    }
    let cancel = AtomicBool::new(false);
    let progress_calls = AtomicU64::new(0);
    let scan = scan_local(dir.to_str().unwrap(), &cancel,
        &|_, _| { progress_calls.fetch_add(1, Ordering::Relaxed); }).unwrap();
    assert_eq!(scan.scanned, (per_dir * dirs) as u64);
    assert_eq!(scan.children.len(), dirs);
    assert!(scan.index_complete, "索引应完整");
    assert!(progress_calls.load(Ordering::Relaxed) >= 1, "至少终值进度回调");
    std::fs::remove_dir_all(&dir).unwrap();
}
