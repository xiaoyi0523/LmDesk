//! DB11 数据字典：从表结构生成 Markdown / HTML / Excel，含注释、
//! 默认值、关系（外键）和索引；目录可跳到字段定义（锚点）。
//! 指定模式时由调用方只传该模式的表（fetch_schema 按 schema 拉取）。

use super::*;

fn anchor(table: &str) -> String {
    table
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c.to_ascii_lowercase()
            } else {
                '-'
            }
        })
        .collect()
}

fn pk_columns(table: &TableSchema) -> Vec<String> {
    table
        .columns
        .iter()
        .filter(|c| c.primary_key)
        .map(|c| c.name.clone())
        .collect()
}

/// Markdown 数据字典。
pub fn dictionary_markdown(title: &str, schema: Option<&str>, tables: &[TableSchema]) -> String {
    let mut out = format!("# {title}\n\n");
    if let Some(schema) = schema.filter(|s| !s.is_empty()) {
        out.push_str(&format!("模式/库：`{schema}`，共 {} 张表。\n\n", tables.len()));
    }
    out.push_str("## 表目录\n\n");
    for table in tables {
        out.push_str(&format!(
            "- [{}](#table-{})（{} 列）\n",
            table.name,
            anchor(&table.name),
            table.columns.len()
        ));
    }
    out.push('\n');
    for table in tables {
        out.push_str(&format!(
            "## <a id=\"table-{}\"></a>{}\n\n",
            anchor(&table.name),
            table.name
        ));
        let pk = pk_columns(table);
        if !pk.is_empty() {
            out.push_str(&format!("主键：{}\n\n", pk.join(", ")));
        }
        out.push_str("| 字段 | 类型 | 可空 | 默认值 | 主键 | 自增 | 注释 |\n|---|---|---|---|---|---|---|\n");
        for col in &table.columns {
            out.push_str(&format!(
                "| {} | {} | {} | {} | {} | {} | {} |\n",
                col.name.replace('|', "\\|"),
                col.data_type.replace('|', "\\|"),
                if col.nullable { "是" } else { "否" },
                col.default.as_deref().unwrap_or("").replace('|', "\\|"),
                if col.primary_key { "是" } else { "" },
                if col.auto_increment { "是" } else { "" },
                col.comment.as_deref().unwrap_or("").replace('|', "\\|"),
            ));
        }
        if !table.indexes.is_empty() {
            out.push_str("\n索引：\n\n| 索引 | 列 | 唯一 |\n|---|---|---|\n");
            for index in &table.indexes {
                out.push_str(&format!(
                    "| {} | {} | {} |\n",
                    index.name,
                    index.columns.join(", "),
                    if index.unique { "是" } else { "否" }
                ));
            }
        }
        if !table.foreign_keys.is_empty() {
            out.push_str("\n外键关系：\n\n| 外键 | 列 | 引用表 | 引用列 | 删除 | 更新 |\n|---|---|---|---|---|---|\n");
            for fk in &table.foreign_keys {
                out.push_str(&format!(
                    "| {} | {} | [{}](#table-{}) | {} | {} | {} |\n",
                    fk.name,
                    fk.columns.join(", "),
                    fk.ref_table,
                    anchor(&fk.ref_table),
                    fk.ref_columns.join(", "),
                    fk.on_delete.as_deref().unwrap_or(""),
                    fk.on_update.as_deref().unwrap_or(""),
                ));
            }
        }
        out.push('\n');
    }
    out
}

fn html_escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// 自包含 HTML 数据字典（内联样式，目录锚点跳转）。
pub fn dictionary_html(title: &str, schema: Option<&str>, tables: &[TableSchema]) -> String {
    let mut out = format!(
        "<!DOCTYPE html>\n<html lang=\"zh-CN\"><head><meta charset=\"utf-8\"><title>{}</title><style>body{{font-family:system-ui,sans-serif;margin:24px;color:#222}}table{{border-collapse:collapse;margin:8px 0 20px}}th,td{{border:1px solid #ccc;padding:4px 10px;text-align:left;font-size:13px}}th{{background:#f3f3f3}}a{{color:#2563eb;text-decoration:none}}</style></head><body><h1>{}</h1>",
        html_escape(title),
        html_escape(title)
    );
    if let Some(schema) = schema.filter(|s| !s.is_empty()) {
        out.push_str(&format!(
            "<p>模式/库：{}，共 {} 张表。</p>",
            html_escape(schema),
            tables.len()
        ));
    }
    out.push_str("<h2>表目录</h2><ul>");
    for table in tables {
        out.push_str(&format!(
            "<li><a href=\"#table-{}\">{}</a>（{} 列）</li>",
            anchor(&table.name),
            html_escape(&table.name),
            table.columns.len()
        ));
    }
    out.push_str("</ul>");
    for table in tables {
        out.push_str(&format!(
            "<h2 id=\"table-{}\">{}</h2>",
            anchor(&table.name),
            html_escape(&table.name)
        ));
        let pk = pk_columns(table);
        if !pk.is_empty() {
            out.push_str(&format!("<p>主键：{}</p>", html_escape(&pk.join(", "))));
        }
        out.push_str("<table><tr><th>字段</th><th>类型</th><th>可空</th><th>默认值</th><th>主键</th><th>自增</th><th>注释</th></tr>");
        for col in &table.columns {
            out.push_str(&format!(
                "<tr><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td><td>{}</td></tr>",
                html_escape(&col.name),
                html_escape(&col.data_type),
                if col.nullable { "是" } else { "否" },
                html_escape(col.default.as_deref().unwrap_or("")),
                if col.primary_key { "是" } else { "" },
                if col.auto_increment { "是" } else { "" },
                html_escape(col.comment.as_deref().unwrap_or("")),
            ));
        }
        out.push_str("</table>");
        if !table.indexes.is_empty() {
            out.push_str("<h3>索引</h3><table><tr><th>索引</th><th>列</th><th>唯一</th></tr>");
            for index in &table.indexes {
                out.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td>{}</td></tr>",
                    html_escape(&index.name),
                    html_escape(&index.columns.join(", ")),
                    if index.unique { "是" } else { "否" }
                ));
            }
            out.push_str("</table>");
        }
        if !table.foreign_keys.is_empty() {
            out.push_str("<h3>外键关系</h3><table><tr><th>外键</th><th>列</th><th>引用表</th><th>引用列</th><th>删除</th><th>更新</th></tr>");
            for fk in &table.foreign_keys {
                out.push_str(&format!(
                    "<tr><td>{}</td><td>{}</td><td><a href=\"#table-{}\">{}</a></td><td>{}</td><td>{}</td><td>{}</td></tr>",
                    html_escape(&fk.name),
                    html_escape(&fk.columns.join(", ")),
                    anchor(&fk.ref_table),
                    html_escape(&fk.ref_table),
                    html_escape(&fk.ref_columns.join(", ")),
                    html_escape(fk.on_delete.as_deref().unwrap_or("")),
                    html_escape(fk.on_update.as_deref().unwrap_or("")),
                ));
            }
            out.push_str("</table>");
        }
    }
    out.push_str("</body></html>");
    out
}

/// Excel 数据字典工作表（目录 + 每表一页字段定义）。
pub fn dictionary_sheets(tables: &[TableSchema]) -> Vec<XlsxSheet> {
    let mut sheets = vec![XlsxSheet {
        name: "表目录".into(),
        columns: vec!["表名".into(), "列数".into(), "主键".into(), "索引数".into(), "外键数".into()],
        rows: tables
            .iter()
            .map(|t| {
                vec![
                    Value::String(t.name.clone()),
                    Value::Number((t.columns.len() as i64).into()),
                    Value::String(pk_columns(t).join(", ")),
                    Value::Number((t.indexes.len() as i64).into()),
                    Value::Number((t.foreign_keys.len() as i64).into()),
                ]
            })
            .collect(),
        text_columns: vec!["表名".into()],
        date_columns: Vec::new(),
    }];
    for table in tables {
        let mut rows: Vec<Vec<Value>> = table
            .columns
            .iter()
            .map(|c| {
                vec![
                    Value::String(c.name.clone()),
                    Value::String(c.data_type.clone()),
                    Value::String(if c.nullable { "是" } else { "否" }.into()),
                    Value::String(c.default.clone().unwrap_or_default()),
                    Value::String(if c.primary_key { "是" } else { "" }.into()),
                    Value::String(if c.auto_increment { "是" } else { "" }.into()),
                    Value::String(c.comment.clone().unwrap_or_default()),
                ]
            })
            .collect();
        for index in &table.indexes {
            rows.push(vec![
                Value::String(format!("索引 {}", index.name)),
                Value::String(index.columns.join(", ")),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::String(if index.unique { "唯一索引" } else { "普通索引" }.into()),
            ]);
        }
        for fk in &table.foreign_keys {
            rows.push(vec![
                Value::String(format!("外键 {}", fk.name)),
                Value::String(format!(
                    "{} -> {}.{}",
                    fk.columns.join(", "),
                    fk.ref_table,
                    fk.ref_columns.join(", ")
                )),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::String(String::new()),
                Value::String(format!(
                    "删除 {} / 更新 {}",
                    fk.on_delete.as_deref().unwrap_or("-"),
                    fk.on_update.as_deref().unwrap_or("-")
                )),
            ]);
        }
        sheets.push(XlsxSheet {
            name: table.name.clone(),
            columns: vec![
                "字段".into(),
                "类型".into(),
                "可空".into(),
                "默认值".into(),
                "主键".into(),
                "自增".into(),
                "注释".into(),
            ],
            rows,
            text_columns: vec!["字段".into()],
            date_columns: Vec::new(),
        });
    }
    sheets
}
