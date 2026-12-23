use super::*;

// ---------------------------------------------------------------------------
// 请求构建与响应解析（纯函数，便于单测）
// ---------------------------------------------------------------------------

/// ES 默认 `index.max_result_window`：`from + size` 超过它会被拒。
pub(crate) const MAX_RESULT_WINDOW: u64 = 10_000;
/// 深分页 search_after 逐批走的批大小（丢弃段）。
pub(crate) const DEEP_WALK_CHUNK: u64 = 1000;
/// PIT 保活时长（顺序翻页/导出续走窗口）。
pub(crate) const PIT_KEEP_ALIVE: &str = "5m";

/// table_page 浅页 `_search` 请求体（无 PIT 回退路径）。
pub(crate) fn search_body(page: u32, page_size: u32) -> Json {
    let (page, page_size) = normalize_page(page, page_size);
    json!({
        "from": page_offset(page, page_size),
        "size": page_size,
        "track_total_hits": true,
        "query": { "match_all": {} }
    })
}

/// 是否深分页（from/size 会撞 max_result_window）。
pub(crate) fn is_deep_page(page: u32, page_size: u32) -> bool {
    let (page, page_size) = normalize_page(page, page_size);
    page_offset(page, page_size) + u64::from(page_size) > MAX_RESULT_WINDOW
}

/// PIT 内搜索请求体：`_shard_doc` 唯一排序保证 search_after 不重不漏。
/// `from` 与 `search_after` 二选一（深页/续走用后者）。
pub(crate) fn pit_search_body(
    pit_id: &str,
    size: u64,
    from: Option<u64>,
    search_after: Option<&Json>,
) -> Json {
    let mut body = json!({
        "pit": { "id": pit_id, "keep_alive": PIT_KEEP_ALIVE },
        "sort": [{ "_shard_doc": "asc" }],
        "size": size,
        "track_total_hits": true,
        "query": { "match_all": {} }
    });
    if let Some(from) = from {
        body["from"] = json!(from);
    }
    if let Some(after) = search_after {
        body["search_after"] = after.clone();
    }
    body
}

/// 无 PIT 的 search_after 请求体（PIT 不可用时的深页回退）。
pub(crate) fn search_after_body(size: u64, search_after: Option<&Json>) -> Json {
    let mut body = json!({
        "sort": [{ "_shard_doc": "asc" }],
        "size": size,
        "track_total_hits": true,
        "query": { "match_all": {} }
    });
    if let Some(after) = search_after {
        body["search_after"] = after.clone();
    }
    body
}

/// 深分页逐批走的下一步计划（纯函数）：还需跳过 `skip` 条时，
/// 本批请求 `size` 条，其中前 `skip_in_batch` 条丢弃。
/// 返回 (size, skip_in_batch)。
pub(crate) fn deep_walk_step(skip: u64, page_size: u32) -> (u64, u64) {
    if skip >= DEEP_WALK_CHUNK {
        (DEEP_WALK_CHUNK, DEEP_WALK_CHUNK)
    } else {
        (skip + u64::from(page_size), skip)
    }
}

/// `_sql` 请求体。
pub(crate) fn sql_body(query: &str) -> Json {
    json!({ "query": query })
}

/// execute 输入分类：DSL JSON（`{` 开头）或 SQL。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ExecuteKind {
    Dsl,
    Sql,
}

pub(crate) fn classify_execute(input: &str) -> ExecuteKind {
    if input.trim_start().starts_with('{') {
        ExecuteKind::Dsl
    } else {
        ExecuteKind::Sql
    }
}

/// `_cat/indices?format=json` 响应 → 索引名列表（隐藏系统索引）。
pub(crate) fn parse_indices(v: &Json) -> Vec<String> {
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.get("index").and_then(Json::as_str))
                .filter(|name| !name.starts_with('.'))
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

/// 递归展开 mapping 的 `properties` 为点分字段名列表。
pub(crate) fn flatten_properties(props: &Json, prefix: &str, out: &mut Vec<String>) {
    let Some(map) = props.as_object() else {
        return;
    };
    for (name, def) in map {
        let full = if prefix.is_empty() {
            name.clone()
        } else {
            format!("{prefix}.{name}")
        };
        out.push(full.clone());
        if let Some(nested) = def.get("properties") {
            flatten_properties(nested, &full, out);
        }
        // multi-fields（如 title.keyword）
        if let Some(fields) = def.get("fields") {
            flatten_properties(fields, &full, out);
        }
    }
}

/// `_mapping` 响应中某索引的字段列表。
pub(crate) fn mapping_fields(mapping: &Json, index: &str) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(props) = mapping
        .get(index)
        .and_then(|i| i.get("mappings"))
        .and_then(|m| m.get("properties"))
    {
        flatten_properties(props, "", &mut out);
    }
    out
}

/// `_cat/indices?h=index,docs.count,store.size,pri.store.size&bytes=b`
/// 响应 -> 带统计的索引节点（文档数/存储大小/主分片大小，隐藏系统索引）。
pub(crate) fn parse_index_nodes(v: &Json) -> Vec<TreeNode> {
    let num = |item: &Json, key: &str| {
        item.get(key).and_then(|x| x.as_u64()
            .or_else(|| x.as_str().and_then(|t| TableStats::parse_u64_text(Some(t)))))
    };
    v.as_array()
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    let name = item.get("index").and_then(Json::as_str)?;
                    if name.starts_with('.') {
                        return None;
                    }
                    let stats = TableStats {
                        table_rows: num(item, "docs.count"),
                        data_length: num(item, "store.size"),
                        primary_size: num(item, "pri.store.size"),
                        ..Default::default()
                    };
                    Some(TreeNode::new(name, "index").lazy().with_stats(Some(stats)))
                })
                .collect()
        })
        .unwrap_or_default()
}

/// 索引节点 + mapping 组树（索引=表、字段=列，保留统计与字段数）。
pub(crate) fn build_tree(indices: Vec<TreeNode>, mapping: &Json) -> Vec<TreeNode> {
    indices
        .into_iter()
        .map(|mut node| {
            let fields = mapping_fields(mapping, &node.name);
            node.column_count = Some(fields.len() as u64);
            node.kind = "table".to_string();
            node.has_children = !fields.is_empty();
            node.children = fields
                .into_iter()
                .map(|f| TreeNode::new(f, "column"))
                .collect();
            node
        })
        .collect()
}

/// `_search` 响应 → (总数, hits 数组克隆)。
pub(crate) fn search_hits(v: &Json) -> (i64, Vec<Json>) {
    let hits = v.get("hits");
    let total = hits
        .and_then(|h| h.get("total"))
        .and_then(|t| match t {
            Json::Number(n) => n.as_i64(),
            _ => t.get("value").and_then(Json::as_i64),
        })
        .unwrap_or(0);
    let docs = hits
        .and_then(|h| h.get("hits"))
        .and_then(Json::as_array)
        .cloned()
        .unwrap_or_default();
    (total, docs)
}

/// 一条 hit 的 sort 值（search_after 游标）；无排序时为 None。
pub(crate) fn hit_sort(hit: &Json) -> Option<Json> {
    hit.get("sort").filter(|s| s.is_array()).cloned()
}

/// hits 切片 → (列, 行)。列为 `_id` + `_source` 字段并集
/// （按首次出现顺序），缺字段填 Null。
pub(crate) fn hits_to_rows(docs: &[Json]) -> (Vec<String>, Vec<Vec<Json>>) {
    let mut columns: Vec<String> = vec!["_id".to_string()];
    for doc in docs {
        if let Some(source) = doc.get("_source").and_then(Json::as_object) {
            for key in source.keys() {
                if !columns.contains(key) {
                    columns.push(key.clone());
                }
            }
        }
    }
    let rows = docs
        .iter()
        .map(|doc| {
            columns
                .iter()
                .map(|c| {
                    if c == "_id" {
                        doc.get("_id").cloned().unwrap_or(Json::Null)
                    } else {
                        doc.get("_source")
                            .and_then(|s| s.get(c))
                            .cloned()
                            .unwrap_or(Json::Null)
                    }
                })
                .collect()
        })
        .collect();
    (columns, rows)
}

/// `_search` 响应 → (列, 行, 总数)。
pub(crate) fn parse_search_response(v: &Json) -> (Vec<String>, Vec<Vec<Json>>, i64) {
    let (total, docs) = search_hits(v);
    let (columns, rows) = hits_to_rows(&docs);
    (columns, rows, total)
}

/// `_sql?format=json` 响应 → QueryResult。
pub(crate) fn parse_sql_response(v: &Json) -> QueryResult {
    let columns: Vec<String> = v
        .get("columns")
        .and_then(Json::as_array)
        .map(|cols| {
            cols.iter()
                .filter_map(|c| c.get("name").and_then(Json::as_str).map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    let rows: Vec<Vec<Json>> = v
        .get("rows")
        .and_then(Json::as_array)
        .map(|rows| {
            rows.iter()
                .map(|r| r.as_array().cloned().unwrap_or_default())
                .collect()
        })
        .unwrap_or_default();
    QueryResult::new(columns, rows)
}

/// 顺序翻页游标缓存：键为连接标识+索引+页大小，值为
/// (下一页页码, PIT id, search_after 游标)。导出/顺序浏览时
/// 同一 PIT 快照续走；PIT 过期（5 分钟无访问）时搜索报错后
/// 自动丢弃缓存重走。容量封顶，超限整体清空。
pub(crate) static CURSOR_CACHE: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<String, (u32, String, Json)>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(std::collections::HashMap::new()));

pub(crate) fn cursor_cache_key(p: &ConnectionParams, index: &str, page_size: u32) -> String {
    let conn = match p.asset_id.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        Some(id) => format!("asset:{id}"),
        None => format!(
            "{}:{}:{}",
            base_url(p).unwrap_or_default(),
            p.username.as_deref().unwrap_or_default(),
            index_filter(p).unwrap_or_default()
        ),
    };
    format!("{conn}|{index}|{page_size}")
}

pub(crate) fn cursor_cache_take(key: &str) -> Option<(u32, String, Json)> {
    CURSOR_CACHE.lock().ok()?.remove(key)
}

pub(crate) fn cursor_cache_put(key: &str, next_page: u32, pit_id: String, after: Json) {
    if let Ok(mut guard) = CURSOR_CACHE.lock() {
        if guard.len() > 64 {
            guard.clear();
        }
        guard.insert(key.to_string(), (next_page, pit_id, after));
    }
}

