//! 元数据树切片（库/表/列）。

use super::*;

/// 全量树 -> 第一层节点（库/schema，去 children 标 has_children）。
/// 顶层若直接是表（SQLite 等单库形态的 database 根除外）原样保留。
pub fn slice_databases(tree: &[TreeNode]) -> Vec<TreeNode> {
    tree.iter()
        .map(|n| {
            let mut node = TreeNode::new(n.name.clone(), n.kind.clone());
            node.comment = n.comment.clone();
            node.has_children = !n.children.is_empty() || n.has_children;
            // schema 子节点只留名字（前端填 schemasByDb），表/列不带
            node.children = n
                .children
                .iter()
                .filter(|c| c.kind == "schema")
                .map(|c| {
                    let mut sc = TreeNode::new(c.name.clone(), c.kind.clone());
                    sc.has_children = !c.children.is_empty() || c.has_children;
                    sc
                })
                .collect();
            node
        })
        .collect()
}

pub(crate) fn is_table_kind(kind: &str) -> bool {
    matches!(kind, "table" | "view" | "collection" | "index" | "routine" | "function")
}

/// 全量树 -> 某库/schema 下的表节点（去列 children，补 column_count）。
pub fn slice_tables(
    tree: &[TreeNode],
    database: Option<&str>,
    schema: Option<&str>,
) -> Vec<TreeNode> {
    fn collect(
        nodes: &[TreeNode],
        database: Option<&str>,
        schema: Option<&str>,
        db_ok: bool,
        schema_ok: bool,
        under_schema: bool,
        out: &mut Vec<TreeNode>,
    ) {
        for n in nodes {
            match n.kind.as_str() {
                "database" => collect(
                    &n.children,
                    database,
                    schema,
                    database.is_none_or(|d| d == n.name),
                    schema_ok,
                    under_schema,
                    out,
                ),
                "schema" => collect(
                    &n.children,
                    database,
                    schema,
                    db_ok,
                    schema.is_none_or(|s| s == n.name),
                    true,
                    out,
                ),
                _ if is_table_kind(&n.kind) => {
                    // 指定 schema 时，只收该 schema 层下的表（无 schema 层的表不混入）
                    if db_ok && schema_ok && (schema.is_none() || under_schema) {
                        let mut node = TreeNode::new(n.name.clone(), n.kind.clone());
                        node.comment = n.comment.clone();
                        node.column_count = n
                            .column_count
                            .or_else(|| u64::try_from(n.children.len()).ok())
                            .filter(|c| *c > 0);
                        node.has_children = !n.children.is_empty() || n.has_children;
                        node.stats = n.stats.clone();
                        out.push(node);
                    }
                }
                _ => collect(&n.children, database, schema, db_ok, schema_ok, under_schema, out),
            }
        }
    }
    let mut out = Vec::new();
    collect(tree, database, schema, true, true, false, &mut out);
    out
}

/// 全量树 -> 单表列节点。
pub fn slice_columns(
    tree: &[TreeNode],
    database: Option<&str>,
    schema: Option<&str>,
    table: &str,
) -> Vec<TreeNode> {
    fn find(
        nodes: &[TreeNode],
        database: Option<&str>,
        schema: Option<&str>,
        table: &str,
        db_ok: bool,
        schema_ok: bool,
    ) -> Option<Vec<TreeNode>> {
        for n in nodes {
            match n.kind.as_str() {
                "database" => {
                    if let Some(v) = find(
                        &n.children,
                        database,
                        schema,
                        table,
                        database.is_none_or(|d| d == n.name),
                        schema_ok,
                    ) {
                        return Some(v);
                    }
                }
                "schema" => {
                    if let Some(v) = find(
                        &n.children,
                        database,
                        schema,
                        table,
                        db_ok,
                        schema.is_none_or(|s| s == n.name),
                    ) {
                        return Some(v);
                    }
                }
                _ if is_table_kind(&n.kind) && n.name == table && db_ok && schema_ok => {
                    return Some(n.children.clone());
                }
                _ => {
                    if let Some(v) = find(&n.children, database, schema, table, db_ok, schema_ok)
                    {
                        return Some(v);
                    }
                }
            }
        }
        None
    }
    find(tree, database, schema, table, true, true).unwrap_or_default()
}
