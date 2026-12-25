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
    pub fn finish(mut self) -> DiskIndex {
        for i in (1..self.index.nodes.len()).rev() {
            let (parent, alloc, app, count) = {
                let n = &self.index.nodes[i];
                (n.parent, n.allocated, n.apparent, n.file_count)
            };
            if parent != NONE {
                let p = &mut self.index.nodes[parent as usize];
                p.allocated += alloc;
                p.apparent += app;
                p.file_count += count;
            }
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

    /// 查某目录的一级子项（下钻/返回都走这里，不碰磁盘）。
    pub fn view(&self, path: &str) -> Result<DiskDirView, String> {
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
        let mut children = Vec::new();
        let mut child = node.first_child;
        while child != NONE {
            let c = &self.nodes[child as usize];
            let child_path = self.path_of(child);
            let mut e = entry(Path::new(&child_path), c.is_dir,
                c.allocated, c.apparent, c.mtime, c.hardlinks);
            e.name = self.name(child).to_string();
            e.file_count = c.file_count;
            children.push(e);
            child = c.next_sibling;
        }
        children.sort_by_key(|c| std::cmp::Reverse(c.allocated));
        // 子树分类合计：只遍历索引内存，不读磁盘
        let mut cat_sums = vec![0u64; self.cats.len()];
        let mut stack = vec![idx];
        while let Some(i) = stack.pop() {
            let n = &self.nodes[i as usize];
            if !n.is_dir && n.cat != u16::MAX {
                cat_sums[n.cat as usize] += n.allocated;
            }
            let mut ch = n.first_child;
            while ch != NONE {
                stack.push(ch);
                ch = self.nodes[ch as usize].next_sibling;
            }
        }
        let mut categories: Vec<(String, u64)> = cat_sums.into_iter().enumerate()
            .filter(|(_, v)| *v > 0)
            .map(|(i, v)| (self.cats[i].to_string(), v)).collect();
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
        })
    }
}
