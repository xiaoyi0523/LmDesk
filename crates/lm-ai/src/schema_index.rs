//! 连接结构索引：由 list_db_objects 元数据树 / db_table_ddl 解析填充，
//! 查询返回紧凑行（表名 + 列名类型），一次拿全、不反复探测。

use std::collections::HashSet;

use serde_json::Value;

use crate::tool_compact::char_count;

/// 结构索引里的一张表。
#[derive(Debug, Clone, PartialEq)]
pub struct IndexedTable {
    pub asset_id: String,
    pub schema: String,
    pub name: String,
    pub columns: Vec<(String, String)>, // (列名, 类型)
}

/// 连接结构索引：由 list_db_objects 元数据树 / db_table_ddl 解析填充，
/// 查询返回紧凑行（表名 + 列名类型），一次拿全、不反复探测。
#[derive(Debug, Default)]
pub struct SchemaIndex {
    tables: Vec<IndexedTable>,
    /// 已完整探测过的 (asset_id, schema) —— 命中后不再重复探测。
    probed: HashSet<(String, String)>,
}

impl SchemaIndex {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_probed(&self, asset_id: &str, schema: &str) -> bool {
        self.probed
            .contains(&(asset_id.to_string(), schema.to_string()))
    }

    pub fn table_count(&self, asset_id: &str) -> usize {
        self.tables.iter().filter(|t| t.asset_id == asset_id).count()
    }

    fn upsert(&mut self, table: IndexedTable) {
        if let Some(existing) = self.tables.iter_mut().find(|t| {
            t.asset_id == table.asset_id && t.schema == table.schema && t.name == table.name
        }) {
            if !table.columns.is_empty() {
                existing.columns = table.columns;
            }
        } else {
            self.tables.push(table);
        }
    }

    /// 从 list_db_objects 的元数据树 JSON 建索引。
    /// 树形：库/schema 节点 -> 表节点 -> 列节点（kind 含 table/column 等）。
    pub fn ingest_metadata_tree(&mut self, asset_id: &str, schema_hint: &str, text: &str) -> usize {
        let Ok(value) = serde_json::from_str::<Value>(text.trim()) else {
            return 0;
        };
        let mut added = 0usize;
        fn walk(
            index: &mut SchemaIndex,
            asset_id: &str,
            schema: &str,
            node: &Value,
            added: &mut usize,
        ) {
            let name = node.get("name").and_then(|v| v.as_str()).unwrap_or("");
            let kind = node
                .get("kind")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let children = node
                .get("children")
                .and_then(|v| v.as_array())
                .cloned()
                .unwrap_or_default();
            let is_table = kind.contains("table") || kind.contains("view") || kind == "collection";
            if is_table && !name.is_empty() {
                let columns = children
                    .iter()
                    .filter_map(|c| {
                        let cname = c.get("name").and_then(|v| v.as_str())?;
                        let ckind = c.get("kind").and_then(|v| v.as_str()).unwrap_or("");
                        // 列节点 kind 常为类型名或 column；有子节点的不是列
                        let has_children = c
                            .get("children")
                            .and_then(|v| v.as_array())
                            .is_some_and(|a| !a.is_empty());
                        if has_children {
                            return None;
                        }
                        Some((cname.to_string(), ckind.to_string()))
                    })
                    .collect();
                index.upsert(IndexedTable {
                    asset_id: asset_id.to_string(),
                    schema: schema.to_string(),
                    name: name.to_string(),
                    columns,
                });
                *added += 1;
                return;
            }
            let child_schema = if kind.contains("schema")
                || kind.contains("database")
                || kind == "db"
            {
                name
            } else {
                schema
            };
            for child in &children {
                walk(index, asset_id, child_schema, child, added);
            }
        }
        match &value {
            Value::Array(nodes) => {
                for node in nodes {
                    walk(self, asset_id, schema_hint, node, &mut added);
                }
            }
            Value::Object(_) => walk(self, asset_id, schema_hint, &value, &mut added),
            _ => {}
        }
        if added > 0 {
            self.probed
                .insert((asset_id.to_string(), schema_hint.to_string()));
        }
        added
    }

    /// 从 DDL 文本建索引：解析 CREATE TABLE 名与列定义行。
    pub fn ingest_ddl(&mut self, asset_id: &str, schema_hint: &str, text: &str) -> usize {
        let mut added = 0usize;
        let upper = text.to_ascii_uppercase();
        let mut search_from = 0usize;
        while let Some(pos) = upper[search_from..].find("CREATE TABLE") {
            let start = search_from + pos + "CREATE TABLE".len();
            let rest = &text[start..];
            let rest = rest.trim_start();
            let rest = rest
                .strip_prefix("IF NOT EXISTS")
                .map(|r| r.trim_start())
                .unwrap_or(rest);
            // 表名：到空白或左括号为止，去引号与库前缀
            let raw_name: String = rest
                .chars()
                .take_while(|c| !c.is_whitespace() && *c != '(')
                .collect();
            let name = raw_name
                .trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']')
                .rsplit('.')
                .next()
                .unwrap_or("")
                .trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']')
                .to_string();
            // 列定义括号块
            let mut columns = Vec::new();
            if let Some(open) = rest.find('(') {
                let mut depth = 0i32;
                let mut end = rest.len();
                for (i, ch) in rest[open..].char_indices() {
                    match ch {
                        '(' => depth += 1,
                        ')' => {
                            depth -= 1;
                            if depth == 0 {
                                end = open + i;
                                break;
                            }
                        }
                        _ => {}
                    }
                }
                for line in rest[open + 1..end].lines() {
                    let line = line.trim().trim_end_matches(',');
                    if line.is_empty() {
                        continue;
                    }
                    let first = line.split_whitespace().next().unwrap_or("");
                    let upper_first = first.to_ascii_uppercase();
                    if ["PRIMARY", "KEY", "INDEX", "UNIQUE", "CONSTRAINT", "FOREIGN", "CHECK"]
                        .contains(&upper_first.as_str())
                    {
                        continue;
                    }
                    let col = first
                        .trim_matches(|c| c == '"' || c == '`' || c == '[' || c == ']')
                        .to_string();
                    let col_type = line
                        .split_whitespace()
                        .nth(1)
                        .unwrap_or("")
                        .trim_end_matches(',')
                        .to_string();
                    if !col.is_empty() {
                        columns.push((col, col_type));
                    }
                }
            }
            if !name.is_empty() {
                self.upsert(IndexedTable {
                    asset_id: asset_id.to_string(),
                    schema: schema_hint.to_string(),
                    name,
                    columns,
                });
                added += 1;
            }
            search_from = start;
        }
        if added > 0 {
            self.probed
                .insert((asset_id.to_string(), schema_hint.to_string()));
        }
        added
    }

    /// 查询索引：query 为空列全部表名；非空按表名/列名子串匹配，
    /// 返回紧凑行 `表名(列 类型, …)`，上限约 6000 字。
    pub fn query(&self, asset_id: &str, query: &str) -> String {
        let mine: Vec<&IndexedTable> = self
            .tables
            .iter()
            .filter(|t| t.asset_id == asset_id)
            .collect();
        if mine.is_empty() {
            return "结构索引为空：该连接尚未探测。".to_string();
        }
        let q = query.trim().to_ascii_lowercase();
        if q.is_empty() {
            let names: Vec<String> = mine
                .iter()
                .map(|t| {
                    if t.schema.is_empty() {
                        t.name.clone()
                    } else {
                        format!("{}.{}", t.schema, t.name)
                    }
                })
                .collect();
            return format!(
                "共 {} 张表：{}\n（用 schema_index 带 query 查某表/列的紧凑结构）",
                mine.len(),
                names.join(", ")
            );
        }
        let hits: Vec<&&IndexedTable> = mine
            .iter()
            .filter(|t| {
                t.name.to_ascii_lowercase().contains(&q)
                    || t.columns
                        .iter()
                        .any(|(c, _)| c.to_ascii_lowercase().contains(&q))
            })
            .collect();
        if hits.is_empty() {
            return format!(
                "索引中没有匹配「{query}」的表或列（共 {} 张表已索引）。",
                mine.len()
            );
        }
        let mut out = format!("匹配 {} 张表：\n", hits.len());
        for t in hits {
            let cols: Vec<String> = t
                .columns
                .iter()
                .map(|(c, ty)| {
                    if ty.is_empty() {
                        c.clone()
                    } else {
                        format!("{c} {ty}")
                    }
                })
                .collect();
            let prefix = if t.schema.is_empty() {
                t.name.clone()
            } else {
                format!("{}.{}", t.schema, t.name)
            };
            out.push_str(&format!("{prefix}({})\n", cols.join(", ")));
            if char_count(&out) > 6_000 {
                out.push_str("…（结果过长已截断，缩小 query 再查）");
                break;
            }
        }
        out
    }
}


#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn schema_index_from_tree_and_ddl() {
        let tree = json!([{
            "name": "shop", "kind": "database", "children": [
                {"name": "orders", "kind": "table", "children": [
                    {"name": "id", "kind": "bigint", "children": []},
                    {"name": "user_id", "kind": "bigint", "children": []}
                ]},
                {"name": "users", "kind": "table", "children": [
                    {"name": "id", "kind": "bigint", "children": []}
                ]}
            ]
        }]);
        let mut index = SchemaIndex::new();
        let added = index.ingest_metadata_tree("a1", "", &tree.to_string());
        assert_eq!(added, 2);
        assert!(index.is_probed("a1", ""));
        let all = index.query("a1", "");
        assert!(all.contains("shop.orders"));
        let hit = index.query("a1", "user_id");
        assert!(hit.contains("orders(id bigint, user_id bigint)"));
        let ddl = "CREATE TABLE `payments` (\n  `id` bigint NOT NULL,\n  `amount` decimal(10,2),\n  PRIMARY KEY (`id`)\n);";
        assert_eq!(index.ingest_ddl("a1", "shop", ddl), 1);
        let hit = index.query("a1", "payments");
        assert!(hit.contains("payments(id bigint, amount decimal(10,2))"));
    }
}
