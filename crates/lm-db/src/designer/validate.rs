//! 表设计器子模块：validate（由 designer.rs 按功能拆分，行为不变）。

use super::*;

/// 校验设计合法性，返回「该方言会忽略的项」警告；不合法返回中文错误。
pub(super) fn validate_design(kind: &str, design: &TableDesign) -> Result<Vec<String>> {
    let mut warnings = Vec::new();
    if design.name.trim().is_empty() {
        return Err(err("表名不能为空"));
    }
    if design.columns.is_empty() {
        return Err(err("至少需要一列"));
    }
    let tdengine_stable = kind == "tdengine" && tdengine_is_super(design);
    if tdengine_stable && design.tags.is_empty() {
        return Err(err("TDengine 超级表至少需要一个标签列"));
    }
    if kind != "tdengine" && !design.tags.is_empty() {
        warnings.push("标签列仅 TDengine 超级表支持，已忽略".to_string());
    }
    if kind == "tdengine"
        && !tdengine_stable
        && !tdengine_is_child(design)
        && !design.tags.is_empty()
    {
        warnings.push("普通表不支持标签列，已忽略；需要标签请改用超级表".to_string());
    }

    // 列名非空不重复（标签列与普通列也不能重名）
    let mut seen: HashSet<String> = HashSet::new();
    for column in design.columns.iter().chain(design.tags.iter()) {
        let name = column.name.trim();
        if name.is_empty() {
            return Err(err("字段名不能为空"));
        }
        if !seen.insert(name.to_ascii_lowercase()) {
            return Err(err(format!("字段名重复：{name}")));
        }
        if column.data_type.trim().is_empty() {
            if kind != "sqlite" {
                return Err(err(format!("字段 {name} 未选择类型")));
            }
        } else if !valid_data_type(&column.data_type) {
            return Err(err(format!("字段 {name} 的类型不合法：{}", column.data_type)));
        }
        if let Some(length) = clean(column.length.as_deref()) {
            if !valid_length(length) {
                return Err(err(format!(
                    "字段 {name} 的长度不合法：{length}（应如 255 或 10,2）"
                )));
            }
            if column.data_type.contains('(') {
                warnings.push(format!(
                    "字段 {name} 的类型已包含括号，长度 {length} 已忽略"
                ));
            }
        }
        if let Some(default) = clean(column.default.as_deref()) {
            if default.contains(';') {
                warnings.push(format!(
                    "字段 {name} 的默认值含分号，执行时可能被拆成多条语句，请确认"
                ));
            }
        }
    }

    // 主键与自增限制
    let pk = pk_columns(design);
    let auto_columns: Vec<&DesignColumn> = design
        .columns
        .iter()
        .filter(|c| effective_auto(kind, c))
        .collect();
    if auto_columns.len() > 1 {
        return Err(err("一张表最多只能有一个自增列"));
    }
    if let Some(column) = auto_columns.first() {
        match kind {
            "clickhouse" | "tdengine" => warnings.push(format!(
                "{kind} 不支持自增列，字段 {} 的自增已忽略",
                column.name
            )),
            _ => {
                if !is_integer_type(&column.data_type) {
                    return Err(err(format!(
                        "自增列 {} 必须是整数类型，当前是 {}",
                        column.name, column.data_type
                    )));
                }
                if kind == "mysql" {
                    let indexed = pk.iter().any(|p| eq_ci(p, &column.name))
                        || design
                            .indexes
                            .iter()
                            .any(|i| i.columns.iter().any(|c| eq_ci(c, &column.name)));
                    if !indexed {
                        return Err(err(format!(
                            "MySQL 自增列 {} 必须是主键或索引列",
                            column.name
                        )));
                    }
                }
                if kind == "sqlite" && !(pk.len() == 1 && eq_ci(&pk[0], &column.name)) {
                    return Err(err(format!(
                        "SQLite 自增列 {} 必须是唯一主键列",
                        column.name
                    )));
                }
            }
        }
    }
    if kind == "tdengine" && !pk.is_empty() {
        warnings.push("TDengine 无主键概念，主键标记已忽略".to_string());
    }
    if matches!(kind, "doris" | "starrocks") && pk.is_empty() {
        warnings.push(
            "未标记键列（主键），将按全部列作为 DUPLICATE KEY，排序与去重语义请确认"
                .to_string(),
        );
    }
    if matches!(kind, "doris" | "starrocks") && !pk.is_empty() {
        let leading: Vec<&str> = design
            .columns
            .iter()
            .take(pk.len())
            .map(|c| c.name.trim())
            .collect();
        let pk_refs: Vec<&str> = pk.iter().map(|s| s.as_str()).collect();
        if leading != pk_refs {
            warnings.push(
                "Doris/StarRocks 键列必须是表的前几列且顺序一致，当前标记不满足，执行可能被拒绝"
                    .to_string(),
            );
        }
    }

    // 索引校验
    let mut index_names: HashSet<String> = HashSet::new();
    for index in &design.indexes {
        if index.columns.is_empty() {
            return Err(err(format!(
                "索引 {} 未选择字段",
                if index.name.trim().is_empty() { "（未命名）" } else { index.name.trim() }
            )));
        }
        for column in &index.columns {
            if find_column(design, column).is_none() {
                return Err(err(format!(
                    "索引 {} 引用的字段 {column} 不存在",
                    index.name.trim()
                )));
            }
        }
        let name = index_display_name(design, index);
        if !index_names.insert(name.to_ascii_lowercase()) {
            return Err(err(format!("索引名重复：{name}")));
        }
        if kind == "tdengine" {
            warnings.push(format!("TDengine 不支持二级索引，索引 {name} 已忽略"));
        }
        if matches!(kind, "doris" | "starrocks") && index.unique {
            warnings.push(format!(
                "Doris/StarRocks 不支持唯一索引，索引 {name} 将按普通索引创建；唯一性请用 UNIQUE/PRIMARY 模型"
            ));
        }
        if kind == "clickhouse" && index.unique {
            warnings.push(format!("ClickHouse 索引无唯一性，索引 {name} 的唯一标记已忽略"));
        }
    }

    // 外键校验
    let mut fk_names: HashSet<String> = HashSet::new();
    for fk in &design.foreign_keys {
        if fk.columns.is_empty() {
            return Err(err("外键未选择字段"));
        }
        if fk.ref_table.trim().is_empty() {
            return Err(err("外键未选择引用表"));
        }
        for column in &fk.columns {
            if find_column(design, column).is_none() {
                return Err(err(format!("外键引用的本表字段 {column} 不存在")));
            }
        }
        if !fk.ref_columns.is_empty() && fk.ref_columns.len() != fk.columns.len() {
            return Err(err(format!(
                "外键字段数（{}）与引用字段数（{}）不一致",
                fk.columns.len(),
                fk.ref_columns.len()
            )));
        }
        for (label, action) in [("删除", &fk.on_delete), ("更新", &fk.on_update)] {
            if let Some(action) = normalize_action(action.as_deref()) {
                if !FK_ACTIONS.contains(&action.as_str()) {
                    return Err(err(format!("外键{label}动作不合法：{action}")));
                }
            }
        }
        let name = fk_display_name(design, fk);
        if !fk_names.insert(name.to_ascii_lowercase()) {
            return Err(err(format!("外键名重复：{name}")));
        }
        if matches!(kind, "clickhouse" | "doris" | "starrocks" | "tdengine") {
            warnings.push(format!("{kind} 不支持外键，外键 {name} 已忽略"));
        }
    }

    // 表级选项校验
    if let Some(engine) = clean(design.engine.as_deref()) {
        if !valid_engine(engine) {
            return Err(err(format!("引擎名不合法：{engine}")));
        }
    }
    for (label, value) in [("字符集", &design.charset), ("排序规则", &design.collation)] {
        if let Some(value) = clean(value.as_deref()) {
            if !valid_charset(value) {
                return Err(err(format!("{label}不合法：{value}")));
            }
        }
    }
    for (label, value) in [("排序键", &design.order_by), ("分区表达式", &design.partition_by)] {
        if let Some(value) = clean(value.as_deref()) {
            if value.contains(';') {
                return Err(err(format!("{label}不能包含分号")));
            }
        }
    }
    if let Some(model) = clean(design.model.as_deref()) {
        if !matches!(
            model.to_ascii_lowercase().as_str(),
            "duplicate" | "unique" | "aggregate" | "primary"
        ) {
            return Err(err(format!(
                "数据模型不合法：{model}（应为 duplicate / unique / aggregate / primary）"
            )));
        }
        if !matches!(kind, "doris" | "starrocks") {
            warnings.push("数据模型仅 Doris/StarRocks 支持，已忽略".to_string());
        }
    }
    for column in &design.distributed_by {
        if find_column(design, column).is_none() {
            return Err(err(format!("分桶键字段 {column} 不存在")));
        }
    }
    if let Some(buckets) = design.buckets {
        if buckets <= 0 {
            return Err(err("分桶数必须大于 0"));
        }
    }
    if let Some(replication) = design.replication {
        if replication <= 0 {
            return Err(err("副本数必须大于 0"));
        }
    }
    if kind == "tdengine" {
        let first = &design.columns[0];
        if !first.data_type.trim().eq_ignore_ascii_case("timestamp") {
            warnings.push(format!(
                "TDengine 首列必须是时间戳列，当前首列 {} 是 {}，执行会被拒绝",
                first.name, first.data_type
            ));
        }
    }
    Ok(warnings)
}

/// 索引显示名（未命名时自动生成，与生成 SQL 时一致）。
pub(super) fn index_display_name(design: &TableDesign, index: &DesignIndex) -> String {
    if index.name.trim().is_empty() {
        format!(
            "idx_{}_{}",
            design.name.trim(),
            index
                .columns
                .iter()
                .map(|c| c.trim())
                .collect::<Vec<_>>()
                .join("_")
        )
    } else {
        index.name.trim().to_string()
    }
}

/// 外键显示名（未命名时自动生成）。
pub(super) fn fk_display_name(design: &TableDesign, fk: &DesignForeignKey) -> String {
    if fk.name.trim().is_empty() {
        format!(
            "fk_{}_{}",
            design.name.trim(),
            fk.columns
                .iter()
                .map(|c| c.trim())
                .collect::<Vec<_>>()
                .join("_")
        )
    } else {
        fk.name.trim().to_string()
    }
}
