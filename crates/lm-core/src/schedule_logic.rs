//! 定时任务大模块纯逻辑：cron 解析/下次时间、变量渲染与表达式、
//! 健康分/失败聚类/热力图、依赖环检测、密钥剥离、crontab 互转、
//! 安静/维护窗口、阈值回滞、提取与断言、危险分级、spec 校验。
//! 不依赖 Tauri/网络，全部可单测；执行引擎在 src-tauri schedule_exec。
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub const ACTIONS: &[&str] = &[
    "local_command", "ssh_command", "docker_command", "terminal_script", "sql",
    "backup_db", "sync", "cleanup_data", "slow_query", "transfer", "compress",
    "decompress", "cleanup_files", "disk_analysis", "health", "restart_service",
    "cert_check", "patrol", "redis_bigkeys", "port_probe", "url", "dns", "notify",
    "report", "approval", "condition", "loop", "subtask", "js_script", "python",
    "remind", "check", "backup", "script", "disk_cleanup_safe", ];
pub const TARGET_TYPES: &[&str] = &["local", "ssh", "docker", "db", "redis", "ftp", "url"];
pub const TRIGGER_TYPES: &[&str] = &[
    "time", "file", "conn", "metric", "feed", "webhook", "heartbeat", "manual", ];
/// 已知只读动作（无外部副作用，可安全重试未知结果）。
pub const READ_ONLY_ACTIONS: &[&str] = &[
    "slow_query", "disk_analysis", "health", "cert_check", "patrol",
    "redis_bigkeys", "port_probe", "dns", "condition", "approval", "check", ];
/// 写类动作（只读/生产预授权拦截口径，S07 保守分类）：
/// 只有已知只读才算只读；url（方法未知可为 POST/PUT/DELETE）、
/// report（写文件）、notify/remind（外部通知）、loop/subtask
/// （可嵌套任意动作）与一切未知动作一律按写处理，禁止未知结果自动重试。
pub fn is_write_action(action: &str) -> bool {
    !READ_ONLY_ACTIONS.contains(&action) }
/// 步骤级递归写分类（S07）：结合 config 判断。
/// - url：method 为 GET/HEAD/OPTIONS 才只读，其余/缺省按写；
/// - loop/subtask/condition：递归看嵌套步骤（steps/items/inner/then/else
///   等常见键），找不到嵌套步骤时保守按写；
/// - 其余走 is_write_action 保守口径。
pub fn is_write_step(step: &Value) -> bool {
    let action = step.get("action").and_then(|v| v.as_str()).unwrap_or("");
    let cfg = step.get("config").cloned().unwrap_or(Value::Null);
    match action {
        "url" => {
            let method = cfg.get("method").and_then(|v| v.as_str())
                .unwrap_or("").trim().to_ascii_uppercase();
            !matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") }
        "loop" | "subtask" | "condition" => {
            let nested = nested_steps(&cfg);
            if nested.is_empty() {
                // condition 本身无副作用；loop/subtask 无嵌套信息按写
                action != "condition" }
            else { nested.iter().any(|s| is_write_step(s)) } }
        _ => is_write_action(action), } }
fn nested_steps(cfg: &Value) -> Vec<Value> {
    let mut out = Vec::new();
    for key in ["steps", "items", "inner", "then", "else", "body_steps"] {
        match cfg.get(key) {
            Some(Value::Array(a)) => out.extend(a.iter().cloned()),
            Some(v @ Value::Object(_)) if v.get("action").is_some() => out.push(v.clone()),
            _ => {} } }
    if let Some(spec_steps) = cfg.pointer("/spec/steps").and_then(|v| v.as_array()) {
        out.extend(spec_steps.iter().cloned()); }
    if let Some(step) = cfg.get("step").filter(|v| v.get("action").is_some()) {
        out.push(step.clone()); }
    out }
/// 整个 spec 是否含写步骤（递归口径，供 is_write 标记/预授权判断）。
pub fn spec_is_write(spec: &Value) -> bool {
    spec.get("steps").and_then(|v| v.as_array())
        .map(|ss| ss.iter().any(is_write_step)).unwrap_or(true) }
/// 危险等级：0 只读，1 普通写，2 敏感（删除/重启/清理），3 高危。
pub fn danger_of(action: &str) -> u8 {
    match action {
        "cleanup_data" | "cleanup_files" | "restart_service"
            | "disk_cleanup_safe" => 2, "sql" | "sync" | "transfer" | "decompress" => 1, a if is_write_action(a) => 1,
        _ => 0, } }

// ---------------- cron ----------------
#[derive(Debug, Clone, PartialEq)]
pub struct CronExpr {
    pub sec: BTreeSet<u32>, pub min: BTreeSet<u32>, pub hour: BTreeSet<u32>,
    pub dom: BTreeSet<u32>, pub month: BTreeSet<u32>, pub dow: BTreeSet<u32>,
    pub dom_restricted: bool, pub dow_restricted: bool, pub has_seconds: bool, }
const MONTHS: &[&str] = &["JAN","FEB","MAR","APR","MAY","JUN","JUL","AUG","SEP","OCT","NOV","DEC"];
const DOWS: &[&str] = &["SUN","MON","TUE","WED","THU","FRI","SAT"];
fn field_value(tok: &str, names: &[&str], base: u32) -> Result<u32, String> {
    let up = tok.to_ascii_uppercase();
    if let Some(i) = names.iter().position(|n| *n == up) { return Ok(base + i as u32); }
    tok.parse::<u32>().map_err(|_| format!("cron 字段值无效：{tok}")) }
fn parse_field(spec: &str, lo: u32, hi: u32, names: &[&str], base: u32)
    -> Result<(BTreeSet<u32>, bool), String> {
    let restricted = spec != "*" && spec != "?";
    let mut out = BTreeSet::new();
    for part in spec.split(',') {
        if part.is_empty() { return Err(format!("cron 字段为空段：{spec}")); }
        let (range, step) = match part.split_once('/') {
            Some((r, s)) => (r, s.parse::<u32>().map_err(|_| format!("cron 步长无效：{part}"))?), None => (part, 1), };
        if step == 0 { return Err("cron 步长不能为 0".into()); }
        let (a, b) = if range == "*" || range == "?" { (lo, hi) }
            else if let Some((x, y)) = range.split_once('-') {
                (field_value(x, names, base)?, field_value(y, names, base)?) } else {
                let v = field_value(range, names, base)?;
                // 「2/5」语义：从 2 到上限每 5（Vixie crontab）
                if part.contains('/') { (v, hi) } else { (v, v) } };
        if a < lo || b > hi || a > b {
            return Err(format!("cron 字段越界：{part}（允许 {lo}-{hi}）")); }
        // S16：大步长用 checked 加法，防 u32 overflow panic（如 */4294967295）
        let mut v = a;
        loop {
            out.insert(v);
            match v.checked_add(step) {
                Some(n) if n <= b => v = n,
                _ => break, } } }
    if out.is_empty() { return Err(format!("cron 字段无有效值：{spec}")); }
    Ok((out, restricted)) }
pub fn parse_cron(expr: &str) -> Result<CronExpr, String> {
    let expr = expr.trim();
    if expr.len() > 512 { return Err("cron 表达式过长".into()); }
    let alias = match expr {
        "@yearly" | "@annually" => "0 0 1 1 *", "@monthly" => "0 0 1 * *",
        "@weekly" => "0 0 * * 0", "@daily" | "@midnight" => "0 0 * * *",
        "@hourly" => "0 * * * *", "@minutely" => "* * * * *", _ => expr, };
    let f: Vec<&str> = alias.split_whitespace().collect();
    let (sec_s, rest): (Option<&str>, &[&str]) = match f.len() {
        5 => (None, &f[..]), 6 => (Some(f[0]), &f[1..]),
        n => return Err(format!("cron 须为 5 段（分 时 日 月 周）或 6 段（含秒），实际 {n} 段")), };
    let sec = match sec_s {
        Some(s) => parse_field(s, 0, 59, &[], 0)?.0, None => BTreeSet::from([0]), };
    let (min, _) = parse_field(rest[0], 0, 59, &[], 0)?;
    let (hour, _) = parse_field(rest[1], 0, 23, &[], 0)?;
    let (dom, dom_r) = parse_field(rest[2], 1, 31, &[], 1)?;
    let (month, _) = parse_field(rest[3], 1, 12, MONTHS, 1)?;
    let (mut dow, dow_r) = parse_field(rest[4], 0, 7, DOWS, 0)?;
    if dow.remove(&7) { dow.insert(0); } // 7 与 0 同为周日
    Ok(CronExpr { sec, min, hour, dom, month, dow,
        dom_restricted: dom_r, dow_restricted: dow_r, has_seconds: sec_s.is_some() }) }
/// 墙钟（naive 秒）严格晚于 after 的下一次；跨月/闰年/星期按公历。
/// dom 与 dow 都受限时按 crontab 语义取「或」。
pub fn cron_next_naive(cron: &CronExpr, after: i64) -> Option<i64> {
    use chrono::{Datelike, NaiveDateTime, Timelike};
    let mut t = NaiveDateTime::from_timestamp_opt(after + 1, 0)?;
    if !cron.has_seconds && t.second() != 0 {
        t += chrono::Duration::seconds(60 - i64::from(t.second())); }
    // 上限约 5 年，防无解表达式（如 2 月 30 日）死循环
    for _ in 0..600_000u32 {
        if !cron.month.contains(&t.month()) {
            let (y, m) = if t.month() == 12 { (t.year() + 1, 1) } else { (t.year(), t.month() + 1) };
            t = chrono::NaiveDate::from_ymd_opt(y, m, 1)?.and_hms_opt(0, 0, 0)?;
            continue; }
        let dom_ok = cron.dom.contains(&t.day());
        let dow_ok = cron.dow.contains(&t.weekday().num_days_from_sunday());
        let day_ok = match (cron.dom_restricted, cron.dow_restricted) {
            (true, true) => dom_ok || dow_ok, (true, false) => dom_ok, (false, true) => dow_ok,
            (false, false) => true, };
        if !day_ok {
            t = (t.date() + chrono::Duration::days(1)).and_hms_opt(0, 0, 0)?;
            continue; }
        if !cron.hour.contains(&t.hour()) {
            t = t.date().and_hms_opt(t.hour(), 0, 0)? + chrono::Duration::hours(1);
            continue; }
        if !cron.min.contains(&t.minute()) {
            t += chrono::Duration::minutes(1);
            t = t.date().and_hms_opt(t.hour(), t.minute(), 0)?;
            continue; }
        if !cron.sec.contains(&t.second()) { t += chrono::Duration::seconds(1); continue; }
        return Some(t.and_utc().timestamp()); }
    None }
pub fn cron_next_runs_naive(expr: &str, after: i64, n: usize) -> Result<Vec<i64>, String> {
    let cron = parse_cron(expr)?;
    let mut out = Vec::new();
    let mut cursor = after;
    for _ in 0..n.min(500) {
        match cron_next_naive(&cron, cursor) {
            Some(t) => { out.push(t); cursor = t; }
            None => break, } }
    Ok(out) }

// ---------------- 变量与表达式 ----------------
pub type VarMap = Map<String, Value>;
fn lookup(vars: &VarMap, path: &str) -> Option<Value> {
    // 支持 steps.备份.path：先整串键，再逐段下钻（段内含点时取最长匹配）
    if let Some(v) = vars.get(path) { return Some(v.clone()); }
    let parts: Vec<&str> = path.split('.').collect();
    for take in (1..parts.len()).rev() {
        let head = parts[..take].join(".");
        if let Some(mut cur) = vars.get(&head).cloned() {
            let mut ok = true;
            for p in &parts[take..] {
                cur = match &cur {
                    Value::Object(o) => match o.get(*p) { Some(v) => v.clone(), None => { ok = false; break; } },
                    Value::Array(a) => match p.parse::<usize>().ok().and_then(|i| a.get(i)) {
                        Some(v) => v.clone(), None => { ok = false; break; } }, _ => { ok = false; break; } }; }
            if ok { return Some(cur); } } }
    None }
pub fn truthy(v: &Value) -> bool {
    match v {
        Value::Null => false, Value::Bool(b) => *b, Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty() && s != "false" && s != "0",
        Value::Array(a) => !a.is_empty(), Value::Object(o) => !o.is_empty(), } }
fn as_num(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(), Value::String(s) => s.trim().parse().ok(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }), _ => None, } }
fn display(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(), Value::Null => String::new(), Value::Number(n) => {
            if let Some(i) = n.as_i64() { i.to_string() }
            else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 { format!("{f:.0}") } else { format!("{f}") } } else { n.to_string() } }
        other => other.to_string(), } }
#[derive(Debug, Clone, PartialEq)]
enum Tok { Num(f64), Str(String), Ident(String), Op(String), LParen, RParen }
fn tokenize(s: &str) -> Result<Vec<Tok>, String> {
    let cs: Vec<char> = s.chars().collect();
    let mut i = 0; let mut out = Vec::new();
    while i < cs.len() {
        let c = cs[i];
        if c.is_whitespace() { i += 1; continue; }
        match c {
            '(' => { out.push(Tok::LParen); i += 1; }
            ')' => { out.push(Tok::RParen); i += 1; }
            '\'' | '"' => {
                let mut j = i + 1; let mut buf = String::new();
                while j < cs.len() && cs[j] != c {
                    if cs[j] == '\\' && j + 1 < cs.len() { j += 1; }
                    buf.push(cs[j]); j += 1; }
                if j >= cs.len() { return Err("表达式字符串未闭合".into()); }
                out.push(Tok::Str(buf)); i = j + 1; }
            _ if c.is_ascii_digit() || (c == '.' && cs.get(i + 1).map(|x| x.is_ascii_digit()).unwrap_or(false)) => {
                let mut j = i;
                while j < cs.len() && (cs[j].is_ascii_digit() || cs[j] == '.') { j += 1; }
                let text: String = cs[i..j].iter().collect();
                out.push(Tok::Num(text.parse().map_err(|_| format!("数字无效：{text}"))?));
                i = j; }
            _ if c.is_alphabetic() || c == '_' => {
                let mut j = i;
                while j < cs.len() && (cs[j].is_alphanumeric() || cs[j] == '_' || cs[j] == '.') { j += 1; }
                let text: String = cs[i..j].iter().collect();
                out.push(Tok::Ident(text.trim_end_matches('.').to_string()));
                i = j; }
            _ => {
                let two: String = cs[i..(i + 2).min(cs.len())].iter().collect();
                if ["==", "!=", ">=", "<=", "&&", "||"].contains(&two.as_str()) {
                    out.push(Tok::Op(two)); i += 2; } else if "><!+-*/%".contains(c) {
                    out.push(Tok::Op(c.to_string())); i += 1; } else { return Err(format!("表达式含不支持的字符：{c}")); } } } }
    Ok(out) }
struct Parser<'a> { toks: Vec<Tok>, pos: usize, vars: &'a VarMap }
impl Parser<'_> {
    fn peek_op(&self, ops: &[&str]) -> Option<String> {
        match self.toks.get(self.pos) {
            Some(Tok::Op(o)) if ops.contains(&o.as_str()) => Some(o.clone()), _ => None, } }
    fn expr(&mut self) -> Result<Value, String> { self.or() }
    fn or(&mut self) -> Result<Value, String> {
        let mut l = self.and()?;
        while self.peek_op(&["||"]).is_some() {
            self.pos += 1; let r = self.and()?;
            l = json!(truthy(&l) || truthy(&r)); }
        Ok(l) }
    fn and(&mut self) -> Result<Value, String> {
        let mut l = self.cmp()?;
        while self.peek_op(&["&&"]).is_some() {
            self.pos += 1; let r = self.cmp()?;
            l = json!(truthy(&l) && truthy(&r)); }
        Ok(l) }
    fn cmp(&mut self) -> Result<Value, String> {
        let l = self.add()?;
        if let Some(op) = self.peek_op(&["==", "!=", ">", "<", ">=", "<="]) {
            self.pos += 1; let r = self.add()?;
            let ord = match (as_num(&l), as_num(&r)) {
                (Some(a), Some(b)) => a.partial_cmp(&b), _ => display(&l).partial_cmp(&display(&r)), };
            use std::cmp::Ordering::*;
            return Ok(json!(match op.as_str() {
                "==" => ord == Some(Equal), "!=" => ord != Some(Equal),
                ">" => ord == Some(Greater), "<" => ord == Some(Less), ">=" => matches!(ord, Some(Greater | Equal)),
                _ => matches!(ord, Some(Less | Equal)), })); }
        Ok(l) }
    fn add(&mut self) -> Result<Value, String> {
        let mut l = self.mul()?;
        while let Some(op) = self.peek_op(&["+", "-"]) {
            self.pos += 1; let r = self.mul()?;
            l = if op == "+" && (l.is_string() || r.is_string()) {
                json!(format!("{}{}", display(&l), display(&r))) } else {
                let (a, b) = (as_num(&l).ok_or("加减运算需要数字")?, as_num(&r).ok_or("加减运算需要数字")?);
                json!(if op == "+" { a + b } else { a - b }) }; }
        Ok(l) }
    fn mul(&mut self) -> Result<Value, String> {
        let mut l = self.unary()?;
        while let Some(op) = self.peek_op(&["*", "/", "%"]) {
            self.pos += 1; let r = self.unary()?;
            let (a, b) = (as_num(&l).ok_or("乘除运算需要数字")?, as_num(&r).ok_or("乘除运算需要数字")?);
            if (op == "/" || op == "%") && b == 0.0 { return Err("除以零".into()); }
            l = json!(match op.as_str() { "*" => a * b, "/" => a / b, _ => a % b }); }
        Ok(l) }
    fn unary(&mut self) -> Result<Value, String> {
        if self.peek_op(&["!"]).is_some() {
            self.pos += 1; return Ok(json!(!truthy(&self.unary()?))); }
        if self.peek_op(&["-"]).is_some() {
            self.pos += 1;
            let v = self.unary()?;
            return Ok(json!(-as_num(&v).ok_or("负号需要数字")?)); }
        self.atom() }
    fn atom(&mut self) -> Result<Value, String> {
        match self.toks.get(self.pos).cloned() {
            Some(Tok::Num(n)) => { self.pos += 1; Ok(json!(n)) }
            Some(Tok::Str(s)) => { self.pos += 1; Ok(json!(s)) }
            Some(Tok::LParen) => {
                self.pos += 1; let v = self.expr()?;
                if self.toks.get(self.pos) != Some(&Tok::RParen) {
                    return Err("表达式括号未闭合".into()); }
                self.pos += 1; Ok(v) }
            Some(Tok::Ident(name)) => {
                self.pos += 1;
                match name.as_str() {
                    "true" => return Ok(json!(true)), "false" => return Ok(json!(false)),
                    "null" => return Ok(Value::Null), _ => {} }
                lookup(self.vars, &name) .ok_or_else(|| format!("未定义变量：{name}")) }
            other => Err(format!("表达式语法错误：{other:?}")), } } }
/// 求值简单表达式：`disk.percent > 90`、`a + b * 2`、`name == 'x'`。
pub fn eval_expr(expr: &str, vars: &VarMap) -> Result<Value, String> {
    let mut p = Parser { toks: tokenize(expr)?, pos: 0, vars };
    let v = p.expr()?;
    if p.pos != p.toks.len() { return Err("表达式尾部有多余内容".into()); }
    Ok(v) }
/// 按顶层单个 `|` 切分表达式与过滤器链（S16 tokenizer）：
/// `||` 是逻辑或、引号/括号内的 `|` 不切，避免 `{{false || true}}`
/// 被 split_once('|') 截断成 `false`。
pub fn split_template_filters(inner: &str) -> Vec<String> {
    let cs: Vec<char> = inner.chars().collect();
    let mut parts = Vec::new();
    let mut buf = String::new();
    let mut depth = 0i32;
    let mut quote: Option<char> = None;
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if let Some(q) = quote {
            buf.push(c);
            if c == '\\' && i + 1 < cs.len() { buf.push(cs[i + 1]); i += 2; continue; }
            if c == q { quote = None; }
            i += 1; continue; }
        match c {
            '\'' | '"' => { quote = Some(c); buf.push(c); }
            '(' => { depth += 1; buf.push(c); }
            ')' => { depth -= 1; buf.push(c); }
            '|' if depth == 0 => {
                if cs.get(i + 1) == Some(&'|') {
                    buf.push_str("||"); i += 2; continue; }
                parts.push(buf.trim().to_string());
                buf = String::new(); }
            _ => buf.push(c), }
        i += 1; }
    parts.push(buf.trim().to_string());
    parts }
/// 渲染 `{{expr}}` / `{{expr | default('x')}}` / `| upper|lower|len`（可链式）。
/// 未定义变量且无 default 时报错（避免拿空串拼出错误命令）。
pub fn render_template(text: &str, vars: &VarMap) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    loop {
        let Some(start) = rest.find("{{") else { out.push_str(rest); break; };
        out.push_str(&rest[..start]);
        let after = &rest[start + 2..];
        let Some(end) = after.find("}}") else { return Err("模板 {{ 未闭合".into()); };
        let parts = split_template_filters(after[..end].trim());
        let (expr, filters) = parts.split_first()
            .map(|(e, f)| (e.as_str(), f)).unwrap_or(("", &[]));
        let mut value = match eval_expr(expr, vars) {
            Ok(v) => v, Err(e) => {
                match filters.iter().find_map(|f| f.strip_prefix("default(")
                    .and_then(|x| x.strip_suffix(')'))) {
                    Some(arg) => json!(arg.trim().trim_matches(['\'', '"'])),
                    None => return Err(e), } } };
        for f in filters {
            value = match f.as_str() {
                "upper" => json!(display(&value).to_uppercase()),
                "lower" => json!(display(&value).to_lowercase()),
                "len" => json!(match &value {
                    Value::String(s) => s.chars().count(),
                    Value::Array(a) => a.len(),
                    _ => display(&value).len(), }),
                _ if f.starts_with("default(") => value,
                other => return Err(format!("未知模板过滤器：{other}")), }; }
        out.push_str(&display(&value));
        rest = &after[end + 2..]; }
    Ok(out) }
/// 递归渲染 JSON 里所有字符串（config 变量替换）。
pub fn render_value(v: &Value, vars: &VarMap) -> Result<Value, String> {
    Ok(match v {
        Value::String(s) if s.contains("{{") => json!(render_template(s, vars)?), Value::Array(a) => Value::Array(
            a.iter().map(|x| render_value(x, vars)).collect::<Result<_, _>>()?),
        Value::Object(o) => Value::Object(o.iter() .map(|(k, x)| render_value(x, vars).map(|y| (k.clone(), y)))
            .collect::<Result<_, _>>()?), other => other.clone(), }) }
/// 静态收集模板里引用的变量名（保存校验/ dry-run 提示）。
pub fn template_vars(text: &str) -> Vec<String> {
    let mut out = BTreeSet::new();
    let mut rest = text;
    while let Some(s) = rest.find("{{") {
        let after = &rest[s + 2..];
        let Some(e) = after.find("}}") else { break; };
        if let Ok(toks) = tokenize(&split_template_filters(&after[..e])[0]) {
            for t in toks {
                if let Tok::Ident(n) = t {
                    if !matches!(n.as_str(), "true" | "false" | "null") { out.insert(n); } } } }
        rest = &after[e + 2..]; }
    out.into_iter().collect() }

// ---------------- 提取 / 断言 / SSRF ----------------
pub fn json_path(root: &Value, path: &str) -> Option<Value> {
    let mut cur = root.clone();
    for seg in path.trim().trim_start_matches('$').trim_start_matches('.').split('.') {
        if seg.is_empty() { continue; }
        let (key, idx) = match seg.split_once('[') {
            Some((k, rest)) => (k, rest.trim_end_matches(']').parse::<usize>().ok()), None => (seg, None), };
        if !key.is_empty() {
            cur = cur.get(key)?.clone(); }
        if let Some(i) = idx { cur = cur.get(i)?.clone(); } }
    Some(cur) }
/// extract 配置：{变量名: {json_path}|{regex}|{first_line:true}|{header:name}}
/// output 为文本，parsed 为尝试解析的 JSON（可为 Null），headers 小写键。
pub fn extract_vars(spec: &Value, output: &str, parsed: &Value, headers: &HashMap<String, String>) -> VarMap {
    let mut out = Map::new();
    let Some(obj) = spec.as_object() else { return out; };
    for (name, rule) in obj {
        let value = if let Some(p) = rule.get("json_path").and_then(|v| v.as_str()) {
            json_path(parsed, p) } else if let Some(p) = rule.get("regex").and_then(|v| v.as_str()) {
            regex::Regex::new(p).ok() .and_then(|re| re.captures(output)) .and_then(|c| c.get(1).or_else(|| c.get(0)))
                .map(|m| json!(m.as_str())) } else if rule.get("first_line").and_then(|v| v.as_bool()) == Some(true) {
            output.lines().next().map(|l| json!(l.trim()))
        } else if let Some(h) = rule.get("header").and_then(|v| v.as_str()) {
            headers.get(&h.to_ascii_lowercase()).map(|v| json!(v)) } else if let Some(p) = rule.as_str() {
            // 简写：字符串即 json_path（$. 开头）或正则
            if p.starts_with('$') { json_path(parsed, p) }
            else { regex::Regex::new(p).ok() .and_then(|re| re.captures(output))
                .and_then(|c| c.get(1).or_else(|| c.get(0))) .map(|m| json!(m.as_str())) } } else { None };
        if let Some(v) = value { out.insert(name.clone(), v); } }
    out }
/// URL 断言：expect_status / contains / not_contains / json_path+equals。
/// 返回失败原因列表（空 = 通过）。
pub fn url_assertions(cfg: &Value, status: u16, body: &str) -> Vec<String> {
    let mut fails = Vec::new();
    if let Some(expect) = cfg.get("expect_status").and_then(|v| v.as_u64()) {
        if u64::from(status) != expect {
            fails.push(format!("状态码 {status}，期望 {expect}")); } } else if !(200..400).contains(&status) {
        fails.push(format!("状态码 {status} 非 2xx/3xx")); }
    if let Some(s) = cfg.get("contains").and_then(|v| v.as_str()) {
        if !s.is_empty() && !body.contains(s) {
            fails.push(format!("响应未包含「{s}」")); } }
    if let Some(s) = cfg.get("not_contains").and_then(|v| v.as_str()) {
        if !s.is_empty() && body.contains(s) {
            fails.push(format!("响应不应包含「{s}」")); } }
    if let (Some(p), Some(eq)) = (cfg.get("json_path").and_then(|v| v.as_str()), cfg.get("equals")) {
        let parsed: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        match json_path(&parsed, p) {
            Some(v) if &v == eq || display(&v) == display(eq) => {}
            Some(v) => fails.push(format!("JSON {p} = {}，期望 {}", display(&v), display(eq))),
            None => fails.push(format!("JSON 路径 {p} 不存在")), } }
    fails }
pub fn ip_is_private(ip: &std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local()
            || v4.is_unspecified() || v4.is_broadcast()
            || v4.octets()[0] == 100 && (64..128).contains(&v4.octets()[1]), IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4_mapped() {
                return ip_is_private(&IpAddr::V4(v4)); }
            v6.is_loopback() || v6.is_unspecified()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80 } } }

// ---------------- 窗口 / 回滞 / 退避 / jitter ----------------
fn hm_minutes(s: &str) -> Option<i64> {
    let (h, m) = s.trim().split_once(':')?;
    let (h, m): (i64, i64) = (h.parse().ok()?, m.parse().ok()?);
    if (0..24).contains(&h) && (0..60).contains(&m) { Some(h * 60 + m) } else { None } }
/// 当地分钟数是否落在 [from,to)（支持跨午夜，如 23:00-07:00）。
pub fn in_hm_window(now_min: i64, from: &str, to: &str) -> bool {
    let (Some(f), Some(t)) = (hm_minutes(from), hm_minutes(to)) else { return false; };
    if f == t { return false; }
    if f < t { now_min >= f && now_min < t } else { now_min >= f || now_min < t } }
/// 维护窗口（S12 双形态兼容）：后端 array [{from,to}] 与前端 object
/// {enabled,from,to} 都认；enabled=false 的窗口不生效。
/// from/to 可为 epoch 秒或 "HH:MM"（每日，支持跨午夜）。
pub fn in_maintenance(windows: &Value, now: i64, now_min: i64) -> bool {
    fn one(w: &Value, now: i64, now_min: i64) -> bool {
        if w.get("enabled").and_then(|v| v.as_bool()) == Some(false) { return false; }
        let (f, t) = (w.get("from"), w.get("to"));
        match (f.and_then(|v| v.as_i64()), t.and_then(|v| v.as_i64())) {
            (Some(a), Some(b)) => now >= a && now < b,
            _ => match (f.and_then(|v| v.as_str()), t.and_then(|v| v.as_str())) {
                (Some(a), Some(b)) => in_hm_window(now_min, a, b), _ => false, }, } }
    match windows {
        Value::Array(arr) => arr.iter().any(|w| one(w, now, now_min)),
        Value::Object(_) => one(windows, now, now_min),
        _ => false, } }
/// 任务变量双形态解析（S12）：前端 array [{key,value,secret}] 与
/// 后端 object {name: value} 都认，统一成 VarMap；空键跳过，
/// 后出现的同名覆盖先出现的。
pub fn parse_variables(v: &Value) -> VarMap {
    let mut out = Map::new();
    match v {
        Value::Object(o) => {
            for (k, x) in o {
                if k.trim().is_empty() || k.ends_with("_secret_ref") { continue; }
                // {value,secret} 包装解包为真实值（前端 wire 形态）
                let v = match x { Value::Object(w) if w.contains_key("value")
                    && (w.contains_key("secret") || w.len() == 1) =>
                    w.get("value").cloned().unwrap_or(Value::Null), _ => x.clone() };
                out.insert(k.clone(), v); } }
        Value::Array(a) => {
            for item in a {
                let key = item.get("key").and_then(|x| x.as_str()).unwrap_or("").trim();
                if key.is_empty() { continue; }
                let value = item.get("value").cloned().unwrap_or(Value::Null);
                out.insert(key.to_string(), value); } }
        _ => {} }
    out }
/// 变量中标记 secret:true（或键名敏感）的变量名，供输出掩码/不回显。
pub fn secret_variable_keys(v: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(o) = v.as_object() {
        for (k, x) in o {
            if x.get("secret").and_then(|s| s.as_bool()) == Some(true)
                || is_secret_key(k) { out.push(k.clone()); } } }
    if let Some(a) = v.as_array() {
        for item in a {
            let key = item.get("key").and_then(|x| x.as_str()).unwrap_or("").trim();
            if key.is_empty() { continue; }
            if item.get("secret").and_then(|x| x.as_bool()) == Some(true)
                || is_secret_key(key) { out.push(key.to_string()); } } }
    out }
/// 阈值回滞：active 表示已越界告警中；返回 (本次是否新触发, 新 active)。
/// op ">"：value>threshold 触发，value<threshold-hysteresis 才复位；"<" 对称。
pub fn threshold_edge(value: f64, threshold: f64, hysteresis: f64, op: &str, active: bool) -> (bool, bool) {
    let h = hysteresis.abs();
    if op == "<" {
        if !active && value < threshold { (true, true) }
        else if active && value > threshold + h { (false, false) }
        else { (false, active) } } else if !active && value > threshold { (true, true) }
    else if active && value < threshold - h { (false, false) }
    else { (false, active) } }
/// 指数退避秒数（attempt 从 1 起），封顶 cap。
pub fn backoff_secs(base: u64, attempt: u32, cap: u64) -> u64 {
    let shift = attempt.saturating_sub(1).min(16);
    base.saturating_mul(1u64 << shift).min(cap.max(base)) }
/// 确定性 jitter：同任务同计划时刻偏移一致，重启不重复抖动。
pub fn jitter_offset(id: &str, base_time: i64, jitter_sec: u64) -> u64 {
    if jitter_sec == 0 { return 0; }
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in id.bytes().chain(base_time.to_le_bytes()) {
        h ^= u64::from(b); h = h.wrapping_mul(0x100_0000_01b3); }
    h % (jitter_sec + 1) }

// ---------------- 健康分 / 聚类 / 热力图 ----------------
#[derive(Debug, Clone, Default)]
pub struct RunStat { pub status: String, pub started_at: i64, pub finished_at: i64, pub error: String }
/// 健康分 0..100：成功率 60 + 最近连续失败扣分 25 + 耗时稳定性 15。
pub fn health_score(runs: &[RunStat]) -> Value {
    let finished: Vec<&RunStat> = runs.iter()
        .filter(|r| matches!(r.status.as_str(), "completed" | "partial" | "failed")) .collect();
    if finished.is_empty() {
        return json!({ "score": null, "runs": 0, "success_rate": null,
            "avg_duration_ms": null, "consecutive_failures": 0,
            "last_status": runs.first().map(|r| r.status.clone()) }); }
    let ok = finished.iter().filter(|r| r.status != "failed").count();
    let rate = ok as f64 / finished.len() as f64;
    // runs 约定新→旧
    let streak = finished.iter().take_while(|r| r.status == "failed").count();
    let durations: Vec<f64> = finished.iter() .filter(|r| r.finished_at > r.started_at && r.started_at > 0)
        .map(|r| (r.finished_at - r.started_at) as f64 * 1000.0).collect();
    let (avg, stability) = if durations.is_empty() { (None, 0.5) } else {
        let avg = durations.iter().sum::<f64>() / durations.len() as f64;
        let var = durations.iter().map(|d| (d - avg).powi(2)).sum::<f64>()
            / durations.len() as f64;
        let cv = if avg > 0.0 { var.sqrt() / avg } else { 0.0 };
        (Some(avg), (1.0 - cv.min(1.0)).max(0.0)) };
    let score = (rate * 60.0 + (25.0 - (streak as f64 * 8.0).min(25.0))
        + stability * 15.0).round().clamp(0.0, 100.0);
    json!({ "score": score, "runs": finished.len(), "success_rate": (rate * 1000.0).round() / 10.0,
        "avg_duration_ms": avg.map(|a| a.round()), "consecutive_failures": streak,
        "last_status": finished.first().map(|r| r.status.clone()),
        "last_error": finished.first().map(|r| r.error.clone()).unwrap_or_default() }) }
pub fn classify_error(error: &str) -> &'static str {
    let e = error.to_lowercase();
    if e.contains("超时") || e.contains("timeout") || e.contains("timed out") { "超时" }
    else if e.contains("连接被拒绝") || e.contains("connection refused")
        || e.contains("离线") || e.contains("unreachable") { "连接失败" }
    else if e.contains("权限") || e.contains("permission") || e.contains("denied")
        || e.contains("认证") || e.contains("auth") { "权限/认证" }
    else if e.contains("断言") || e.contains("状态码") || e.contains("未包含") { "断言失败" }
    else if e.contains("不存在") || e.contains("not found") || e.contains("no such") { "目标/文件不存在" }
    else if e.contains("预授权") || e.contains("只读") || e.contains("审批") { "安全拦截" }
    else if e.contains("dns") || e.contains("域名") || e.contains("解析") { "DNS" }
    else if e.contains("内网") || e.contains("ssrf") { "SSRF 拦截" }
    else { "其他" } }
pub fn failure_clusters(runs: &[RunStat]) -> Vec<Value> {
    let mut map: BTreeMap<&str, (usize, String, i64)> = BTreeMap::new();
    for r in runs.iter().filter(|r| r.status == "failed") {
        let cat = classify_error(&r.error);
        let e = map.entry(cat).or_insert((0, r.error.clone(), r.started_at));
        e.0 += 1;
        if r.started_at > e.2 { e.1 = r.error.clone(); e.2 = r.started_at; } }
    let mut out: Vec<Value> = map.into_iter().map(|(cat, (n, sample, at))|
        json!({ "category": cat, "count": n, "sample": sample, "last_at": at })).collect();
    out.sort_by(|a, b| b["count"].as_u64().cmp(&a["count"].as_u64()));
    out }
/// 排期热力图：window 内按 bucket_secs 分桶计数，返回桶与峰值。
pub fn heatmap(times: &[i64], from: i64, to: i64, bucket_secs: i64) -> Value {
    let bucket = bucket_secs.max(60);
    let n = (((to - from).max(0)) / bucket + 1).min(24 * 31) as usize;
    let mut buckets = vec![0u64; n];
    for t in times {
        if *t >= from && *t < to {
            let i = ((*t - from) / bucket) as usize;
            if i < n { buckets[i] += 1; } } }
    let peak = buckets.iter().max().copied().unwrap_or(0);
    json!({ "from": from, "to": to, "bucket_secs": bucket, "buckets": buckets.iter().enumerate()
            .map(|(i, c)| json!({ "at": from + i as i64 * bucket, "count": c })) .collect::<Vec<_>>(),
        "peak": peak, "total": buckets.iter().sum::<u64>() }) }

// ---------------- 依赖环 / 密钥剥离 / crontab ----------------
/// edges: task_id -> 依赖的 task_id 列表。返回环路径（无环 None）。
pub fn find_cycle(edges: &HashMap<String, Vec<String>>) -> Option<Vec<String>> {
    #[derive(Clone, Copy, PartialEq)] enum Mark { Visiting, Done }
    fn dfs(node: &str, edges: &HashMap<String, Vec<String>>,
        marks: &mut HashMap<String, Mark>, stack: &mut Vec<String>)
        -> Option<Vec<String>> {
        marks.insert(node.to_string(), Mark::Visiting);
        stack.push(node.to_string());
        for next in edges.get(node).cloned().unwrap_or_default() {
            match marks.get(&next) {
                Some(Mark::Visiting) => {
                    let pos = stack.iter().position(|x| x == &next).unwrap_or(0);
                    let mut cycle = stack[pos..].to_vec();
                    cycle.push(next);
                    return Some(cycle); }
                Some(Mark::Done) => {}
                None => if let Some(c) = dfs(&next, edges, marks, stack) { return Some(c); }, } }
        stack.pop();
        marks.insert(node.to_string(), Mark::Done);
        None }
    let mut marks = HashMap::new();
    let mut stack = Vec::new();
    for node in edges.keys() {
        if !marks.contains_key(node) {
            if let Some(c) = dfs(node, edges, &mut marks, &mut stack) { return Some(c); } } }
    None }
const SECRET_KEY_PARTS: &[&str] = &["password", "passwd", "pwd", "token", "secret",
    "api_key", "apikey", "authorization", "private_key", "credential", "cookie", "passphrase", "密钥", "密码", "令牌"];
pub(crate) fn is_secret_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    SECRET_KEY_PARTS.iter().any(|p| k.contains(p))
        || k == "auth" || k.ends_with("_auth") || k == "bearer" || k == "basic" }
/// 导出/历史/日志/AI 上下文前剥离密钥：敏感键值置空、SecretRef
/// 引用一并移除（引用本身不导出），返回 (剥离后, 被剥离的键路径)。
/// R03：除字段名与 {key,value,secret:true} 变量条目外，审批
/// resume.vars 全部按密钥处理（普通变量名也可能源自 secret 变量），
/// run_detail.variables 中与 resume 变量同名/标密的展示值一并掩码。
pub fn strip_secrets(v: &Value) -> (Value, Vec<String>) {
    fn nonempty(x: &Value) -> bool {
        !x.is_null() && x.as_str().map(|s| !s.is_empty()).unwrap_or(true) }
    // resume 变量名集合（来源追踪）：展示变量同名即掩码
    fn collect_resume_keys(v: &Value, out: &mut std::collections::HashSet<String>) {
        match v {
            Value::Object(o) => {
                if let Some(vars) = o.get("resume")
                    .and_then(|r| r.get("vars")).and_then(|x| x.as_object()) {
                    for k in vars.keys() {
                        if !k.ends_with("_secret_ref") { out.insert(k.clone()); } }
                }
                if let Some(keys) = o.get("resume")
                    .and_then(|r| r.get("secret_keys")).and_then(|x| x.as_array()) {
                    for k in keys.iter().filter_map(|x| x.as_str()) {
                        out.insert(k.to_string()); } }
                for x in o.values() { collect_resume_keys(x, out); } }
            Value::Array(a) => for x in a { collect_resume_keys(x, out); },
            _ => {} } }
    let mut resume_keys = std::collections::HashSet::new();
    collect_resume_keys(v, &mut resume_keys);
    fn walk(v: &Value, path: &str, in_resume_vars: bool,
        in_display_vars: bool,
        resume_keys: &std::collections::HashSet<String>,
        stripped: &mut Vec<String>) -> Value {
        match v {
            Value::Object(o) => {
                // {key, value, secret:true} 变量条目：掩码 value
                let var_key = o.get("key").and_then(|x| x.as_str()).unwrap_or("");
                let is_secret_var = o.contains_key("value") && !var_key.is_empty()
                    && (o.get("secret").and_then(|x| x.as_bool()) == Some(true)
                        || is_secret_key(var_key));
                // {value, secret:true} 包装（variables 对象形态）
                let is_secret_wrap = o.contains_key("value")
                    && o.get("secret").and_then(|x| x.as_bool()) == Some(true);
                let mut out = Map::new();
                for (k, x) in o {
                    let p = if path.is_empty() { k.clone() }
                        else { format!("{path}.{k}") };
                    if k == "secret_ref" || k.ends_with("_secret_ref") {
                        stripped.push(p); continue; }
                    let mask = (k == "value" && (is_secret_var || is_secret_wrap))
                        || (in_resume_vars && !k.ends_with("_secret_ref"))
                        || (in_display_vars
                            && (resume_keys.contains(k) || is_secret_key(k)))
                        || (is_secret_key(k)
                            && !(k == "secret" && x.is_boolean()));
                    if mask && nonempty(x) {
                        stripped.push(p);
                        out.insert(k.clone(), json!(""));
                    } else {
                        let child_resume = k == "vars"
                            && path.ends_with("resume");
                        let child_display = k == "variables"
                            && path.ends_with("run_detail");
                        out.insert(k.clone(), walk(x, &p, child_resume,
                            child_display, resume_keys, stripped)); } }
                Value::Object(out) }
            Value::Array(a) => Value::Array(a.iter().enumerate()
                .map(|(i, x)| walk(x, &format!("{path}[{i}]"), false, false,
                    resume_keys, stripped)).collect()),
            other => other.clone(), } }
    let mut stripped = Vec::new();
    let out = walk(v, "", false, false, &resume_keys, &mut stripped);
    (out, stripped) }
/// crontab 文本 → [(cron 表达式, 命令, 注释名)]，跳过环境变量/空行。
pub fn parse_crontab(text: &str) -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    let mut comment = String::new();
    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() { continue; }
        if let Some(c) = line.strip_prefix('#') {
            comment = c.trim().trim_start_matches("LmDesk:").trim().to_string();
            continue; }
        if line.contains('=') && !line.starts_with('@')
            && line.split_whitespace().count() <= 2 { continue; } // 环境变量行
        if let Some(rest) = line.strip_prefix('@') {
            let mut it = rest.splitn(2, char::is_whitespace);
            let alias = it.next().unwrap_or("");
            let cmd = it.next().unwrap_or("").trim();
            if !cmd.is_empty() && alias != "reboot" {
                out.push((format!("@{alias}"), cmd.to_string(), comment.clone())); }
            comment.clear();
            continue; }
        let parts: Vec<&str> = line.splitn(6, char::is_whitespace) .filter(|s| !s.is_empty()).collect();
        if parts.len() == 6 && parse_cron(&parts[..5].join(" ")).is_ok() {
            out.push((parts[..5].join(" "), parts[5].trim().to_string(), comment.clone())); }
        comment.clear(); }
    out }
pub fn to_crontab_line(name: &str, cron: &str, command: &str) -> String {
    // S08：导出 crontab 不带原始 command 里的敏感内容，先脱敏再拼行
    format!("# LmDesk: {}\n{} {}\n", name.replace('\n', " "), cron,
        crate::guard::redact_str(command)) }
/// UTF-8 边界安全的尾部截断（S19）：保留最后 max_bytes 字节，
/// 起点落在多字节字符中间时向前对齐到字符边界，绝不 panic。
pub fn truncate_utf8_tail(s: &str, max_bytes: usize) -> String {
    if s.len() <= max_bytes { return s.to_string(); }
    let mut start = s.len() - max_bytes;
    while start < s.len() && !s.is_char_boundary(start) { start += 1; }
    s[start..].to_string() }
/// 下一个版本号（S19）：按现有最大 version+1，不用 len+1
/// （保留 20 项裁剪后 len+1 会重复，如已有 2..=21 时应给 22）。
pub fn next_version_number(existing: &[Value]) -> u64 {
    existing.iter().filter_map(|e| e.get("version").and_then(|v| v.as_u64()))
        .max().unwrap_or(0) + 1 }
/// 给版本列表追加一条（分配递增 version + UUID id）并裁剪到 keep 条，
/// 返回分配的 version。id 保证回滚定位不靠可能重复的 version 数字。
pub fn push_version_entry(list: &mut Vec<Value>, mut entry: Value, keep: usize) -> u64 {
    let version = next_version_number(list);
    if let Some(obj) = entry.as_object_mut() {
        obj.insert("version".into(), json!(version));
        obj.entry("id").or_insert_with(|| json!(uuid::Uuid::new_v4().to_string())); }
    list.push(entry);
    if keep > 0 && list.len() > keep { list.drain(..list.len() - keep); }
    version }

// ---------------- spec 校验 ----------------
/// 校验 pipeline spec，返回错误列表（空 = 通过）。旧 payload 不走此函数。
pub fn validate_spec(spec: &Value) -> Vec<String> {
    let mut errs = Vec::new();
    let targets = spec.get("targets").and_then(|v| v.as_array());
    if let Some(ts) = targets {
        for (i, t) in ts.iter().enumerate() {
            let ty = t.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if !TARGET_TYPES.contains(&ty) {
                errs.push(format!("目标 {} 类型无效：{ty}", i + 1)); }
            if matches!(ty, "ssh" | "docker" | "db" | "redis" | "ftp")
                && t.get("asset_id").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty() {
                errs.push(format!("目标 {}（{ty}）未选择连接", i + 1)); } } }
    let steps = spec.get("steps").and_then(|v| v.as_array());
    match steps {
        None => errs.push("流水线缺少 steps".into()), Some(ss) if ss.is_empty() => errs.push("流水线至少需要一个步骤".into()),
        Some(ss) => {
            let mut ids = HashSet::new();
            for (i, s) in ss.iter().enumerate() {
                let action = s.get("action").and_then(|v| v.as_str()).unwrap_or("");
                if !ACTIONS.contains(&action) {
                    errs.push(format!("步骤 {} 动作无效：{action}", i + 1)); }
                if let Some(id) = s.get("id").and_then(|v| v.as_str()) {
                    if !id.is_empty() && !ids.insert(id.to_string()) {
                        errs.push(format!("步骤 id 重复：{id}")); } }
                let cond = s.get("condition").and_then(|v| v.as_str()).unwrap_or("success");
                if !matches!(cond, "success" | "failure" | "always") {
                    errs.push(format!("步骤 {} condition 无效：{cond}", i + 1)); }
                if s.get("config").map(|c| !c.is_object()).unwrap_or(false) {
                    errs.push(format!("步骤 {} config 须为对象", i + 1)); } }
            // S05：审批是屏障步骤，禁止放进并行组（执行层只拦截单步组，
            // 并行组里的审批会被当作已通过直接放行）
            let mut group_sizes: HashMap<String, usize> = HashMap::new();
            for s in ss {
                let g = s.get("parallel_group").and_then(|v| v.as_str())
                    .unwrap_or("").trim();
                if !g.is_empty() { *group_sizes.entry(g.to_string()).or_default() += 1; } }
            for (i, s) in ss.iter().enumerate() {
                let g = s.get("parallel_group").and_then(|v| v.as_str())
                    .unwrap_or("").trim();
                if s.get("action").and_then(|v| v.as_str()) == Some("approval")
                    && !g.is_empty()
                    && group_sizes.get(g).copied().unwrap_or(0) > 1 {
                    errs.push(format!(
                        "步骤 {} 是审批步骤，不能放在并行组「{g}」中（审批须单独成组）",
                        i + 1)); } } } }
    if let Some(ts) = spec.get("triggers").and_then(|v| v.as_array()) {
        for (i, t) in ts.iter().enumerate() {
            let ty = t.get("type").and_then(|v| v.as_str()).unwrap_or("");
            if !TRIGGER_TYPES.contains(&ty) {
                errs.push(format!("触发器 {} 类型无效：{ty}", i + 1)); } } }
    if let Some(cron) = spec.pointer("/schedule/cron").and_then(|v| v.as_str()) {
        if !cron.trim().is_empty() {
            if let Err(e) = parse_cron(cron) { errs.push(e); } } }
    if let Some(deps) = spec.get("dependencies").and_then(|v| v.as_array()) {
        for d in deps {
            let on = d.get("on").and_then(|v| v.as_str()).unwrap_or("success");
            if !matches!(on, "success" | "failure" | "always") {
                errs.push(format!("依赖 on 无效：{on}")); }
            if d.get("task_id").and_then(|v| v.as_str()).unwrap_or("").trim().is_empty() {
                errs.push("依赖缺少 task_id".into()); } } }
    errs }

/// 内置模板（8 个，spec 为 pipeline 骨架，目标/关键参数待填）。
pub fn builtin_templates() -> Value {
    let step = |id: &str, name: &str, action: &str, config: Value| json!({
        "id": id, "name": name, "action": action, "config": config,
        "condition": "success", "timeout_secs": 600, "retry_count": 0 });
    let tpl = |name: &str, kind: &str, cron: &str, targets: Value, steps: Value| json!({
        "name": name, "kind": kind, "builtin": true, "payload": { "action": "pipeline", "spec": {
            "group": "模板", "targets": targets, "steps": steps, "triggers": [{ "type": "time", "config": {} }],
            "schedule": { "cron": cron }, "policies": { "overlap": "skip" },
            "variables": {}, "dependencies": [] } } });
    json!([
tpl("每日备份数据库", "cron", "0 3 * * *", json!([{ "type": "db", "asset_id": "", "label": "选择数据库" }]),
json!([step("s1", "备份库", "backup_db", json!({ "dir": "~/lmdesk-backups", "keep": 7 }))])),
tpl("每周磁盘分析", "cron", "0 4 * * 1", json!([{ "type": "local", "label": "本机" }]),
json!([step("s1", "磁盘分析", "disk_analysis", json!({ "path": "~", "threshold_percent": 90 }))])),
tpl("每小时健康检查", "cron", "0 * * * *", json!([{ "type": "db", "asset_id": "", "label": "选择连接" }]),
json!([step("s1", "健康检查", "health", json!({}))])), tpl("每晚清理日志", "cron", "30 2 * * *",
            json!([{ "type": "local", "label": "本机" }]), json!([step("s1", "清理日志", "cleanup_files",
                json!({ "path": "~/logs", "keep_days": 14, "max_delete": 500 }))])),
tpl("证书到期周检", "cron", "0 9 * * 1", json!([{ "type": "url", "label": "域名", "host": "example.com", "port": 443 }]),
json!([step("s1", "证书检查", "cert_check", json!({ "warn_days": 14 }))])),
tpl("Redis 大 key 日检", "cron", "0 5 * * *", json!([{ "type": "redis", "asset_id": "", "label": "选择 Redis" }]),
json!([step("s1", "大 key 分析", "redis_bigkeys", json!({ "pattern": "*", "threshold_bytes": 1048576 }))])),
tpl("接口探活（执行 URL）", "cron", "*/5 * * * *", json!([{ "type": "url", "label": "接口", "host": "https://example.com/health" }]),
json!([step("s1", "执行 URL", "url", json!({ "method": "GET", "expect_status": 200 }))])),
tpl("巡检日报", "cron", "0 8 * * *", json!([{ "type": "local", "label": "本机" }]),
json!([step("s1", "一键巡检", "patrol", json!({})), step("s2", "生成日报", "report", json!({ "title": "巡检日报" }))])),
tpl("备份校验并上传", "cron", "30 3 * * *", json!([{ "type": "db", "asset_id": "", "label": "选择数据库" }]),
json!([step("s1", "备份库", "backup_db", json!({ "dir": "~/lmdesk-backups", "keep": 7, "compress": true })),
       step("s2", "校验备份文件", "local_command", json!({ "command": "ls -lh ~/lmdesk-backups | tail -5" })),
       step("s3", "上传备份", "transfer", json!({ "direction": "upload", "local_path": "~/lmdesk-backups", "remote_path": "/data/backup" })) ])),
tpl("磁盘预测清理", "cron", "0 22 * * *", json!([{ "type": "ssh", "asset_id": "", "label": "选择服务器" }]),
json!([step("s1", "磁盘分析", "disk_analysis", json!({ "path": "/", "threshold_percent": 85 })),
       step("s2", "安全清理", "disk_cleanup_safe", json!({ "paths": ["/var/log", "/tmp", "/var/cache"], "preauthorized": false, "max_bytes": 5368709120u64, "max_items": 1000 })) ])),
tpl("慢查询日报", "cron", "0 9 * * *", json!([{ "type": "db", "asset_id": "", "label": "选择数据库" }]),
json!([step("s1", "慢查询采集", "slow_query", json!({ "limit": 50 })),
       step("s2", "生成日报", "report", json!({ "title": "慢查询日报" })) ])),
tpl("证书到期提醒", "cron", "0 9 * * 1", json!([{ "type": "url", "label": "域名", "host": "example.com", "port": 443 }]),
json!([step("s1", "证书检查", "cert_check", json!({ "warn_days": 21 })),
       step("s2", "推送提醒", "notify", json!({ "title": "证书到期提醒", "channels": ["feed", "system"] })) ])),
tpl("容器异常回滚", "interval", "", json!([{ "type": "docker", "asset_id": "", "label": "选择 Docker", "container": "" }]),
json!([step("s1", "健康检查", "health", json!({})),
       step("s2", "回滚到上一镜像", "docker_command", json!({ "command": "echo 请填写回滚命令（docker compose 回滚到上一版本）" })) ])),
        // 用户例子：每天 23:30 对服务器（SSH 多选）磁盘分析后删 safe 垃圾
        { "name": "每晚磁盘清理（SSH）", "kind": "daily", "hour": 23, "minute": 30, "builtin": true,
          "payload": { "action": "pipeline", "spec": { "group": "模板", "important": false,
            "targets": [{ "type": "ssh", "asset_id": "", "label": "选择服务器（可多选）" }],
            "steps": [step("s1", "磁盘分析", "disk_analysis", json!({ "path": "/", "threshold_percent": 90 })),
                      step("s2", "清理可清理垃圾", "disk_cleanup_safe", json!({ "paths": ["/var/log", "/tmp", "/var/cache"], "preauthorized": false, "max_bytes": 5368709120u64, "max_items": 1000, "min_age_days": 1 }))],
            "triggers": [{ "type": "time", "config": {} }], "schedule": {},
            "policies": { "overlap": "skip", "notify": { "on_success": true, "on_failure": true, "channels": ["feed", "toast"] } },
            "variables": {}, "dependencies": [] } } }, ]) }

#[cfg(test)]
mod tests {
    use super::*;
    fn ts(y: i64, mo: u32, d: u32, h: u32, mi: u32, s: u32) -> i64 {
        chrono::NaiveDate::from_ymd_opt(y as i32, mo, d).unwrap()
            .and_hms_opt(h, mi, s).unwrap().and_utc().timestamp() }
    #[test]
    fn cron_basic_and_steps() {
        // 每天 03:00
        assert_eq!(cron_next_runs_naive("0 3 * * *", ts(2026, 1, 1, 2, 0, 0), 1).unwrap(),
            vec![ts(2026, 1, 1, 3, 0, 0)]);
        // 每 15 分钟，严格晚于
        assert_eq!(cron_next_runs_naive("*/15 * * * *", ts(2026, 1, 1, 0, 15, 0), 2).unwrap(),
            vec![ts(2026, 1, 1, 0, 30, 0), ts(2026, 1, 1, 0, 45, 0)]);
        // 6 段含秒
        assert_eq!(cron_next_runs_naive("30 * * * * *", ts(2026, 1, 1, 0, 0, 30), 1).unwrap(),
            vec![ts(2026, 1, 1, 0, 1, 30)]);
        // 范围+步长+列表+名称
        assert_eq!(cron_next_runs_naive("0 9-17/2 * * MON-FRI", ts(2026, 1, 2, 17, 0, 0), 1).unwrap(),
            vec![ts(2026, 1, 5, 9, 0, 0)]); // 2026-01-02 周五 -> 下周一
        assert!(parse_cron("0 0 * JAN *").is_ok());
        assert!(parse_cron("61 * * * *").is_err());
        assert!(parse_cron("* * * *").is_err());
        assert!(parse_cron("*/0 * * * *").is_err()); }
    #[test]
    fn cron_month_leap_weekday() {
        // 跨月：1 月 31 日 23:00 后每月 1 日
        assert_eq!(cron_next_runs_naive("0 0 1 * *", ts(2026, 1, 31, 23, 0, 0), 1).unwrap(),
            vec![ts(2026, 2, 1, 0, 0, 0)]);
        // 闰年：2027 非闰，2/29 下次在 2028
        assert_eq!(cron_next_runs_naive("0 0 29 2 *", ts(2027, 3, 1, 0, 0, 0), 1).unwrap(),
            vec![ts(2028, 2, 29, 0, 0, 0)]);
        // dom+dow 都受限取或：每月 1 日或周一（2026-01-01 周四）
        let runs = cron_next_runs_naive("0 0 1 * 1", ts(2026, 1, 1, 0, 0, 0), 2).unwrap();
        assert_eq!(runs, vec![ts(2026, 1, 5, 0, 0, 0), ts(2026, 1, 12, 0, 0, 0)]);
        // dow=7 同周日（2026-01-04 周日）
        assert_eq!(cron_next_runs_naive("0 0 * * 7", ts(2026, 1, 3, 0, 0, 0), 1).unwrap(),
            vec![ts(2026, 1, 4, 0, 0, 0)]);
        // 无解（2 月 30 日）不死循环
        assert!(cron_next_runs_naive("0 0 30 2 *", ts(2026, 1, 1, 0, 0, 0), 1).unwrap().is_empty()); }
    #[test]
    fn vars_and_expr() {
        let mut vars = Map::new();
        vars.insert("disk".into(), json!({ "percent": 93 }));
        vars.insert("name".into(), json!("备份"));
        vars.insert("steps".into(), json!({ "备份": { "path": "/tmp/a.sql" } }));
        assert_eq!(eval_expr("disk.percent > 90", &vars).unwrap(), json!(true));
        assert_eq!(eval_expr("disk.percent + 7", &vars).unwrap(), json!(100.0));
        assert_eq!(render_template("{{name}}到 {{steps.备份.path}}", &vars).unwrap(), "备份到 /tmp/a.sql");
        assert_eq!(render_template("{{missing | default('x')}}", &vars).unwrap(), "x");
        assert!(render_template("{{missing}}", &vars).is_err());
        assert_eq!(template_vars("{{a.b}} {{c + 1}}"), vec!["a.b", "c"]); }
    #[test]
    fn health_cluster_heat() {
        let runs = vec![
            RunStat { status: "failed".into(), started_at: 300, finished_at: 310, error: "连接被拒绝".into() },
            RunStat { status: "failed".into(), started_at: 200, finished_at: 210, error: "执行超时".into() },
            RunStat { status: "completed".into(), started_at: 100, finished_at: 110, error: String::new() }, ];
        let h = health_score(&runs);
        assert_eq!(h["consecutive_failures"], 2);
        assert_eq!(h["success_rate"], 33.3);
        let c = failure_clusters(&runs);
        assert_eq!(c.len(), 2);
        let heat = heatmap(&[0, 1800, 3600, 3700], 0, 7200, 3600);
        assert_eq!(heat["peak"], 2);
        assert_eq!(heat["total"], 4); }
    #[test]
    fn cycle_strip_crontab() {
        let mut edges = HashMap::new();
        edges.insert("a".into(), vec!["b".into()]);
        edges.insert("b".into(), vec!["a".into()]);
        assert!(find_cycle(&edges).is_some());
        edges.insert("b".into(), vec![]);
        assert!(find_cycle(&edges).is_none());
        let (clean, stripped) = strip_secrets(&json!({
            "url": "https://x", "headers": { "Authorization": "Bearer abc" }, "nested": [{ "api_key": "k" }] }));
        assert_eq!(clean["headers"]["Authorization"], "");
        assert_eq!(stripped.len(), 2);
        let lines = parse_crontab("# LmDesk: 备份\nPATH=/usr/bin\n0 3 * * * /bin/backup.sh\n@daily echo hi\n");
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].2, "备份");
        assert_eq!(lines[1].0, "@daily"); }
    #[test]
    fn windows_hysteresis_extract() {
        assert!(in_hm_window(23 * 60 + 30, "23:00", "07:00"));
        assert!(!in_hm_window(12 * 60, "23:00", "07:00"));
        assert!(in_maintenance(&json!([{ "from": 100, "to": 200 }]), 150, 0));
        // 回滞：>90 触发，降到 89 不复位，降到 84 复位
        assert_eq!(threshold_edge(91.0, 90.0, 5.0, ">", false), (true, true));
        assert_eq!(threshold_edge(89.0, 90.0, 5.0, ">", true), (false, true));
        assert_eq!(threshold_edge(84.0, 90.0, 5.0, ">", true), (false, false));
        let parsed = json!({ "data": { "id": 42 } });
        let out = extract_vars(&json!({ "id": { "json_path": "$.data.id" },
            "n": { "regex": "count=(\\d+)" } }), "count=7", &parsed, &HashMap::new());
        assert_eq!(out["id"], 42);
        assert_eq!(out["n"], "7");
        assert_eq!(url_assertions(&json!({ "expect_status": 200 }), 500, "x").len(), 1);
        assert!(ip_is_private(&"127.0.0.1".parse().unwrap()));
        assert!(ip_is_private(&"::ffff:10.0.0.1".parse().unwrap()));
        assert!(!ip_is_private(&"8.8.8.8".parse().unwrap()));
        assert_eq!(backoff_secs(2, 3, 60), 8);
        assert_eq!(jitter_offset("a", 100, 0), 0);
        assert!(jitter_offset("a", 100, 60) <= 60); }
    #[test]
    fn spec_validation() {
        let ok = json!({ "targets": [{ "type": "local" }], "steps": [{ "id": "s1", "action": "url", "config": {} }],
            "schedule": { "cron": "*/5 * * * *" } });
        assert!(validate_spec(&ok).is_empty());
        let bad = json!({ "targets": [{ "type": "ssh" }], "steps": [{ "action": "nope" }] });
        assert_eq!(validate_spec(&bad).len(), 2);
        let templates = builtin_templates();
        assert_eq!(templates.as_array().unwrap().len(), 14);
        let disk = templates.as_array().unwrap().iter()
            .find(|t| t["name"] == "每晚磁盘清理（SSH）").unwrap();
        assert_eq!(disk["kind"], "daily");
        assert_eq!(disk["hour"], 23);
        assert_eq!(disk["minute"], 30);
        assert_eq!(disk["payload"]["spec"]["steps"][1]["action"],
            "disk_cleanup_safe");
        assert!(validate_spec(&disk["payload"]["spec"]).iter()
            .all(|e| e.contains("未选择连接"))); } }
