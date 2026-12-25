//! 紧凑目录索引：首次扫描时把每级目录/文件的大小、文件数量与
//! 父子关系全部留下来（类似 WizTree 一次扫描逐级浏览）。
//! 节点只存名字（共享字节池）+ 父/首子/下一兄弟下标 + 大小计数，
//! 不存完整路径、不存知识库文案；下钻查询时才按需拼路径、生成
//! DiskEntry。前端下钻/返回只查索引一级子项，不再扫磁盘。

use std::collections::HashMap;
use std::path::{Component, Path, PathBuf};

use serde::Serialize;

use crate::disk::{entry, DiskEntry};

const NONE: u32 = u32::MAX;
/// 节点上限：超大整盘时保内存，超限后索引标记不完整并在扫描
/// 结果里明示，下钻可能缺项（手动重扫更小根目录可恢复完整）。
pub const INDEX_NODE_CAP: usize = 2_000_000;

#[derive(Debug, Clone)]
struct Node {
    parent: u32,
    first_child: u32,
    next_sibling: u32,
    name_off: u32,
    name_len: u32,
    cat: u16,
    is_dir: bool,
    allocated: u64,
    apparent: u64,
    file_count: u64,
    mtime: i64,
    hardlinks: u64,
}

#[derive(Debug, Clone)]
pub struct DiskIndex {
    root: String,
    root_path: PathBuf,
    nodes: Vec<Node>,
    names: Vec<u8>,
    cats: Vec<&'static str>,
    pub complete: bool,
    /// M02：finish 时增量聚合的每目录子树分类合计（稀疏），
    /// view 不再遍历子树。下标与 nodes 对齐，文件节点为空。
    dir_cats: Vec<Vec<(u16, u64)>>,
    /// M02：宽目录（子项 >64）的名字->子项索引，find 不再逐个扫兄弟。
    wide_children: HashMap<u32, HashMap<Box<str>, u32>>,
}

/// 下钻一层的结果：当前目录合计 + 一级子项 + 子树分类合计。
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DiskDirView {
    pub root: String,
    pub path: String,
    pub parent_path: Option<String>,
    pub total_allocated: u64,
    pub total_apparent: u64,
    pub file_count: u64,
    pub children: Vec<DiskEntry>,
    pub categories: Vec<(String, u64)>,
    /// M02 分页/top-K：一级子项总数与是否还有未返回项。
    pub total_children: u64,
    pub has_more: bool,
}

pub struct DiskIndexBuilder {
    root_path: PathBuf,
    index: DiskIndex,
    dir_map: HashMap<PathBuf, u32>,
}

impl DiskIndexBuilder {
    pub fn new(root: &Path) -> Self {
        let root_str = root.to_string_lossy().to_string();
        let mut b = Self {
            root_path: root.to_path_buf(),
            index: DiskIndex {
                root: root_str.clone(),
                root_path: root.to_path_buf(),
                nodes: Vec::new(),
                names: Vec::new(),
                cats: Vec::new(),
                complete: true,
                dir_cats: Vec::new(),
                wide_children: HashMap::new(),
            },
            dir_map: HashMap::new(),
        };
        let idx = b.push_node(NONE, &root_str, true, 0, 0, 0, 0, 1, u16::MAX);
        b.dir_map.insert(root.to_path_buf(), idx);
        b
    }

    fn push_node(&mut self, parent: u32, name: &str, is_dir: bool,
                 allocated: u64, apparent: u64, file_count: u64,
                 mtime: i64, hardlinks: u64, cat: u16) -> u32 {
        if self.index.nodes.len() >= INDEX_NODE_CAP {
            self.index.complete = false;
            return NONE;
        }
        let name_off = self.index.names.len() as u32;
        self.index.names.extend_from_slice(name.as_bytes());
        let idx = self.index.nodes.len() as u32;
        let next_sibling = if parent == NONE {
            NONE
        } else {
            let first = self.index.nodes[parent as usize].first_child;
            self.index.nodes[parent as usize].first_child = idx;
            first
        };
        self.index.nodes.push(Node {
            parent, first_child: NONE, next_sibling,
            name_off, name_len: name.len() as u32, cat, is_dir,
            allocated, apparent, file_count, mtime, hardlinks,
        });
        idx
    }

    fn cat_id(&mut self, cat: &'static str) -> u16 {
        if let Some(i) = self.index.cats.iter().position(|c| *c == cat) {
            return i as u16;
        }
        self.index.cats.push(cat);
        (self.index.cats.len() - 1) as u16
    }

    /// 确保目录链存在（父目录先建，finish 时逆序聚合才成立），
    /// 返回该目录节点下标；不在根下或超限返回 NONE。
    fn ensure_dir(&mut self, path: &Path, mtime: i64) -> u32 {
        if let Some(&idx) = self.dir_map.get(path) {
            if mtime != 0 && self.index.nodes[idx as usize].mtime == 0 {
                self.index.nodes[idx as usize].mtime = mtime;
            }
            return idx;
        }
        let Ok(rel) = path.strip_prefix(&self.root_path) else { return NONE };
        let mut cur_path = self.root_path.clone();
        let mut cur = 0u32;
        for comp in rel.components() {
            let Component::Normal(name) = comp else { continue };
            cur_path.push(name);
            if let Some(&idx) = self.dir_map.get(&cur_path) {
                cur = idx;
                continue;
            }
            let idx = self.push_node(cur, &name.to_string_lossy(), true,
                0, 0, 0, 0, 1, u16::MAX);
            if idx == NONE { return NONE; }
            self.dir_map.insert(cur_path.clone(), idx);
            cur = idx;
        }
        if mtime != 0 {
            self.index.nodes[cur as usize].mtime = mtime;
        }
        cur
    }

    pub fn add_dir(&mut self, path: &Path, mtime: i64) {
        self.ensure_dir(path, mtime);
    }

    pub fn add_file(&mut self, path: &Path, allocated: u64, apparent: u64,
                    mtime: i64, hardlinks: u64, category: &'static str) {
        let Some(parent_path) = path.parent() else { return };
        let parent = self.ensure_dir(parent_path, 0);
        if parent == NONE { return; }
        let Some(name) = path.file_name() else { return };
        let cat = self.cat_id(category);
        self.push_node(parent, &name.to_string_lossy(), false,
            allocated, apparent, 1, mtime, hardlinks, cat);
    }

    pub fn node_count(&self) -> usize { self.index.nodes.len() }

    /// 把另一线程的局部索引嫁接进本索引（P06 阶段性 reduce）：
    /// 同名目录合并为一个节点、文件节点直接拷贝，不重走路径哈希
    /// ensure_dir。other 必须是未 finish 的 builder（目录大小仍为
    /// 0，聚合统一在本索引 finish 时逆序累加）；新节点父先于子
    /// 追加，finish 的逆序聚合不变量保持。超节点上限时跳过剩余
    /// 子树并标记不完整（与单线程超限同口径，合计不受影响）。
    pub fn merge_from(&mut self, other: DiskIndexBuilder) {
        self.index.complete &= other.index.complete;
        if other.index.nodes.len() <= 1 { return; }
        let cat_map: Vec<u16> = other.index.cats.iter()
            .map(|c| self.cat_id(c)).collect();
        // 全局目录 -> 其目录子项名映射，合并期间缓存，避免每目录
        // 线性扫兄弟链（大目录多线程分片合并时是平方级）。
        let mut dir_children: HashMap<u32, HashMap<String, u32>> = HashMap::new();
        // (other 目录下标, 对应的全局目录下标)；根对根。
        let mut stack: Vec<(u32, u32)> = vec![(0, 0)];
        while let Some((o_dir, g_dir)) = stack.pop() {
            let mut kids: Vec<u32> = Vec::new();
            let mut child = other.index.nodes[o_dir as usize].first_child;
            while child != NONE {
                kids.push(child);
                child = other.index.nodes[child as usize].next_sibling;
            }
            for k in kids {
                let n = &other.index.nodes[k as usize];
                let name = other.index.name(k);
                if n.is_dir {
                    if !dir_children.contains_key(&g_dir) {
                        let mut map = HashMap::new();
                        let mut c = self.index.nodes[g_dir as usize].first_child;
                        while c != NONE {
                            let cn = &self.index.nodes[c as usize];
                            if cn.is_dir {
                                map.insert(self.index.name(c).to_string(), c);
                            }
                            c = cn.next_sibling;
                        }
                        dir_children.insert(g_dir, map);
                    }
                    if let Some(&existing) = dir_children[&g_dir].get(name) {
                        if n.mtime != 0
                            && self.index.nodes[existing as usize].mtime == 0 {
                            self.index.nodes[existing as usize].mtime = n.mtime;
                        }
                        stack.push((k, existing));
                        continue;
                    }
                    let idx = self.push_node(g_dir, name, true,
                        0, 0, 0, n.mtime, 1, u16::MAX);
                    if idx == NONE { continue; }
                    dir_children.get_mut(&g_dir).expect("just built")
                        .insert(name.to_string(), idx);
                    // 维持 dir_map 完整：合并后若再走 add_dir/add_file
                    // 的 ensure_dir，不会重复建同名目录节点。
                    self.dir_map.insert(
                        PathBuf::from(other.index.path_of(k)), idx);
                    stack.push((k, idx));
                } else {
                    let cat = if n.cat == u16::MAX { u16::MAX }
                        else { cat_map[n.cat as usize] };
                    self.push_node(g_dir, name, false, n.allocated,
                        n.apparent, n.file_count, n.mtime, n.hardlinks, cat);
                }
            }
        }
    }

    /// 逆序把子项大小/文件数累加到父目录（父必先于子创建）。
    /// M02：同遍增量聚合每目录子树分类合计（稀疏合并，分类种数
    /// 有界），并给宽目录建名字索引，下钻不再遍历子树/扫兄弟。
    pub fn finish(mut self) -> DiskIndex {
        let n = self.index.nodes.len();
        let mut dir_cats: Vec<Vec<(u16, u64)>> = vec![Vec::new(); n];
        for i in (1..n).rev() {
            let (parent, alloc, app, count, cat, is_dir) = {
                let node = &self.index.nodes[i];
                (node.parent, node.allocated, node.apparent,
                 node.file_count, node.cat, node.is_dir)
            };
            if parent == NONE { continue; }
            {
                let p = &mut self.index.nodes[parent as usize];
                p.allocated += alloc;
                p.apparent += app;
                p.file_count += count;
            }
            // 分类上卷：克隆本级聚合向上合并（本级保留供 view 读），
            // 文件则以自身分类为起点
            let mut entries = if is_dir { dir_cats[i].clone() } else { Vec::new() };
            if !is_dir && cat != u16::MAX && alloc > 0 {
                match entries.iter_mut().find(|(c, _)| *c == cat) {
                    Some(e) => e.1 += alloc,
                    None => entries.push((cat, alloc)),
                }
            }
            for (c, v) in entries {
                match dir_cats[parent as usize].iter_mut().find(|(pc, _)| *pc == c) {
                    Some(e) => e.1 += v,
                    None => dir_cats[parent as usize].push((c, v)),
                }
            }
        }
        self.index.dir_cats = dir_cats;
        // 宽目录名字索引（总条目封顶，超限的目录回退线性扫，不爆内存）
        const WIDE_THRESHOLD: usize = 64;
        const WIDE_INDEX_CAP: usize = 4_000_000;
        let mut indexed = 0usize;
        for i in 0..n {
            if !self.index.nodes[i].is_dir { continue; }
            let mut count = 0usize;
            let mut child = self.index.nodes[i].first_child;
            while child != NONE {
                count += 1;
                child = self.index.nodes[child as usize].next_sibling;
            }
            if count <= WIDE_THRESHOLD || indexed + count > WIDE_INDEX_CAP {
                continue;
            }
            let mut map = HashMap::with_capacity(count);
            let mut child = self.index.nodes[i].first_child;
            while child != NONE {
                map.insert(self.index.name(child).into(), child);
                child = self.index.nodes[child as usize].next_sibling;
            }
            indexed += count;
            self.index.wide_children.insert(i as u32, map);
        }
        self.index
    }
}

impl DiskIndex {
    pub fn root(&self) -> &str { &self.root }
    pub fn node_count(&self) -> usize { self.nodes.len() }

    fn name(&self, idx: u32) -> &str {
        let n = &self.nodes[idx as usize];
        let (off, len) = (n.name_off as usize, n.name_len as usize);
        std::str::from_utf8(&self.names[off..off + len]).unwrap_or("")
    }

    fn sep(&self) -> char {
        if self.root.contains('\\') { '\\' } else { '/' }
    }

    fn path_of(&self, mut idx: u32) -> String {
        let mut parts: Vec<&str> = Vec::new();
        while idx != 0 && idx != NONE {
            parts.push(self.name(idx));
            idx = self.nodes[idx as usize].parent;
        }
        if parts.is_empty() { return self.root.clone(); }
        parts.reverse();
        let sep = self.sep();
        let base = self.root.trim_end_matches(['/', '\\']);
        format!("{base}{sep}{}", parts.join(&sep.to_string()))
    }

    fn find(&self, path: &str) -> Option<u32> {
        let rel = Path::new(path).strip_prefix(&self.root_path).ok()?;
        let mut cur = 0u32;
        for comp in rel.components() {
            let Component::Normal(name) = comp else { continue };
            let name = name.to_string_lossy();
            if let Some(map) = self.wide_children.get(&cur) {
                match map.get(name.as_ref()) {
                    Some(&idx) => { cur = idx; continue; }
                    None => return None,
                }
            }
            let mut child = self.nodes[cur as usize].first_child;
            let mut found = NONE;
            while child != NONE {
                if self.name(child) == name {
                    found = child;
                    break;
                }
                child = self.nodes[child as usize].next_sibling;
            }
            if found == NONE { return None; }
            cur = found;
        }
        Some(cur)
    }

    pub fn file_count_of(&self, path: &str) -> Option<u64> {
        self.find(path).map(|i| self.nodes[i as usize].file_count)
    }

    /// M02：索引常驻字节估算（节点+名字池+分类聚合+宽目录索引），
    /// 命令层据此做跨源留存上限与淘汰。
    pub fn estimated_bytes(&self) -> u64 {
        let nodes = self.nodes.len() as u64 * std::mem::size_of::<Node>() as u64;
        let names = self.names.len() as u64;
        let cats: u64 = self.dir_cats.iter()
            .map(|v| (v.len() * 16 + 24) as u64).sum();
        let wide: u64 = self.wide_children.values()
            .map(|m| m.iter().map(|(k, _)| (k.len() + 48) as u64).sum::<u64>())
            .sum();
        nodes + names + cats + wide + self.root.len() as u64
    }

    /// 查某目录的一级子项（下钻/返回都走这里，不碰磁盘）。
    pub fn view(&self, path: &str) -> Result<DiskDirView, String> {
        self.view_paged(path, 0, usize::MAX)
    }

    /// M02 分页/top-K 下钻：只对本页子项生成 DiskEntry（宽目录
    /// 先按大小部分选择，不全量展开/排序），分类合计读 finish 时
    /// 的增量聚合，不遍历子树。
    pub fn view_paged(&self, path: &str, offset: usize, limit: usize)
        -> Result<DiskDirView, String> {
        let idx = self.find(path)
            .ok_or_else(|| format!("目录不在本次扫描索引中：{path}"))?;
        let node = &self.nodes[idx as usize];
        if !node.is_dir {
            return Err(format!("不是目录：{path}"));
        }
        let cur_path = self.path_of(idx);
        let parent_path = if idx == 0 {
            None
        } else {
            Some(self.path_of(node.parent))
        };
        // 一级子项下标（只收集 u32，不先生成全部 DiskEntry）
        let mut child_ids: Vec<u32> = Vec::new();
        let mut child = node.first_child;
        while child != NONE {
            child_ids.push(child);
            child = self.nodes[child as usize].next_sibling;
        }
        let total_children = child_ids.len() as u64;
        // 按 allocated 降序取 [offset, offset+limit)：页外不排序
        let want = offset.saturating_add(limit).min(child_ids.len());
        if want > 0 && want < child_ids.len() {
            child_ids.select_nth_unstable_by(want - 1, |a, b| {
                self.nodes[*b as usize].allocated
                    .cmp(&self.nodes[*a as usize].allocated)
            });
            child_ids.truncate(want);
        }
        child_ids.sort_by(|a, b| {
            self.nodes[*b as usize].allocated
                .cmp(&self.nodes[*a as usize].allocated)
        });
        let page: Vec<u32> = child_ids.into_iter().skip(offset).collect();
        let has_more = (offset + page.len()) < total_children as usize;
        let mut children = Vec::with_capacity(page.len());
        for child in page {
            let c = &self.nodes[child as usize];
            let child_path = self.path_of(child);
            let mut e = entry(Path::new(&child_path), c.is_dir,
                c.allocated, c.apparent, c.mtime, c.hardlinks);
            e.name = self.name(child).to_string();
            e.file_count = c.file_count;
            children.push(e);
        }
        // 子树分类合计：读增量聚合（旧索引无聚合时回退空表）
        let mut categories: Vec<(String, u64)> = self.dir_cats
            .get(idx as usize).map(|v| v.iter()
                .filter(|(_, val)| *val > 0)
                .map(|(c, val)| (self.cats[*c as usize].to_string(), *val))
                .collect()).unwrap_or_default();
        categories.sort_by_key(|c| std::cmp::Reverse(c.1));
        Ok(DiskDirView {
            root: self.root.clone(),
            path: cur_path,
            parent_path,
            total_allocated: node.allocated,
            total_apparent: node.apparent,
            file_count: node.file_count,
            children,
            categories,
            total_children,
            has_more,
        })
    }
}

#[cfg(test)]
mod index_paging_tests {
    use super::*;
    fn build_wide(files: usize) -> DiskIndex {
        let mut b = DiskIndexBuilder::new(Path::new("/scan"));
        for i in 0..files {
            b.add_file(&PathBuf::from(format!("/scan/f{i:06}.bin")),
                (i as u64 + 1) * 10, (i as u64 + 1) * 10, 0, 1,
                if i % 2 == 0 { "日志" } else { "缓存" });
        }
        b.add_file(Path::new("/scan/sub/deep.bin"), 999, 999, 0, 1, "日志");
        b.finish()
    }
    #[test]
    fn wide_dir_top_k_and_categories() {
        let ix = build_wide(10_000);
        let page = ix.view_paged("/scan", 0, 5).unwrap();
        assert_eq!(page.total_children, 10_001);
        assert!(page.has_more);
        assert_eq!(page.children.len(), 5);
        // 最大文件在前（f009999 = 100000 字节）
        assert_eq!(page.children[0].allocated, 100_000);
        assert!(page.children.windows(2)
            .all(|w| w[0].allocated >= w[1].allocated));
        let page2 = ix.view_paged("/scan", 5, 5).unwrap();
        assert!(page2.children[0].allocated <= page.children[4].allocated);
        // 分类聚合与全量 view 一致且含子树
        let full = ix.view("/scan").unwrap();
        assert_eq!(full.children.len(), 10_001);
        assert!(!full.has_more);
        assert_eq!(page.categories, full.categories);
        let cat_total: u64 = page.categories.iter().map(|c| c.1).sum();
        assert_eq!(cat_total, page.total_allocated);
        // 宽目录 find 走名字索引仍能定位
        assert_eq!(ix.file_count_of("/scan/f000123.bin"), Some(1));
        assert_eq!(ix.file_count_of("/scan/sub"), Some(1));
        assert!(ix.estimated_bytes() > 0);
    }
    #[test]
    fn deep_tree_categories_roll_up() {
        let mut b = DiskIndexBuilder::new(Path::new("/r"));
        let mut path = PathBuf::from("/r");
        for i in 0..200 {
            path.push(format!("d{i}"));
            b.add_file(&path.join("x.log"), 10, 10, 0, 1, "日志");
        }
        let ix = b.finish();
        let v = ix.view("/r").unwrap();
        assert_eq!(v.categories, vec![("日志".to_string(), 2000)]);
        assert_eq!(v.total_allocated, 2000);
    }
}
