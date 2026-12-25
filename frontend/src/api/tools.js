// ER 图 / 同步 / 隧道 / 查询历史共享工具：连接归一化、设置读写、浏览器模拟数据。
// Tauri 环境走真命令；浏览器预览用下方模拟数据降级，保持可预览。
import { inTauriEnv, assetList, settingGet, settingSet } from './tauri.js'
import { allAssets } from '../mock/data.js'
import { t as $t } from '../locales/index.js'

export const kindType = { mysql:'MySQL', postgres:'PostgreSQL', sqlite:'SQLite', redis:'Redis', duckdb:'DuckDB',
  sql_server:'SQLServer', mongo:'MongoDB', ssh:'SSH', docker:'Docker', ftp:'SFTP', telnet:'Telnet', serial:'串口',
  clickhouse:'ClickHouse', elasticsearch:'Elasticsearch', cassandra:'Cassandra', doris:'Doris', starrocks:'StarRocks', tdengine:'TDengine' }
export const typeKind = Object.fromEntries(Object.entries(kindType).map(([k, v]) => [v, k]))
typeKind['MariaDB'] = 'mysql'; typeKind['SFTP'] = 'ftp'; typeKind['Serial'] = 'serial'
// 可做 ER 图 / 结构数据同步的关系型数据库 kind
export const DB_KINDS = ['mysql', 'postgres', 'sqlite', 'duckdb', 'sql_server', 'clickhouse', 'doris', 'starrocks', 'tdengine', 'cassandra']
export const TAG_COLORS = ['#3671E8', '#2E9E5B', '#D64545', '#D9930D', '#7C4DBE', '#0E9BB5', '#E5639B', '#5B6B7C']

export function normalizeAsset(a) {
  return { id: a.id, name: a.name, kind: a.kind, type: kindType[a.kind] || a.kind, host: a.host || '',
    port: a.port || 0, group: a.group || '未分组', favorite: !!a.favorite, tags: a.tags || [], raw: a }
}
// 连接列表：真环境读连接库，浏览器用模拟连接（raw 为同构对象，命令参数形状一致）
export async function loadAssets() {
  if (inTauriEnv()) return (await assetList(null) || []).map(normalizeAsset)
  return allAssets.map(a => normalizeAsset({ id: String(a.id), name: a.name, kind: typeKind[a.type] || 'mysql',
    host: a.host, port: a.port, username: a.user || '', database: '', group: a.group || '未分组',
    favorite: !!a.favorite, tags: a.tags || [] }))
}
// 设置读写：真环境走 setting_get/setting_set，浏览器 localStorage 降级
export async function getSetting(key) {
  if (inTauriEnv()) return settingGet(key)
  try { return localStorage.getItem('lmdesk-setting:' + key) } catch { return null }
}
export async function setSetting(key, value) {
  if (inTauriEnv()) return settingSet(key, value)
  try { localStorage.setItem('lmdesk-setting:' + key, value) } catch {}
}
export const fmtBytes = (n) => {
  if (!n) return '0 B'
  const u = ['B', 'KB', 'MB', 'GB', 'TB']; let i = 0, v = n
  while (v >= 1024 && i < u.length - 1) { v /= 1024; i++ }
  return (i === 0 ? v : v.toFixed(1)) + ' ' + u[i]
}
export function fmtTime(ts) {
  if (!ts) return ''
  const d = typeof ts === 'number' ? new Date(ts < 1e12 ? ts * 1000 : ts) : new Date(ts)
  return isNaN(d) ? String(ts) : d.toLocaleString('zh-CN', { hour12: false })
}
const delay = (ms) => new Promise(r => setTimeout(r, ms))

/* ---------------- 浏览器模拟数据 ---------------- */
const col = (name, data_type, o = {}) => ({ name, data_type, nullable: true, default: null,
  primary_key: false, auto_increment: false, comment: '', ...o })
export function mockSchema(database) {
  if (inTauriEnv()) return { database: database || '', tables: [] }
  return { database: database || 'order_db', tables: [
    { name: 'users', comment: $t('用户表'), columns: [
        col('id', 'bigint', { nullable: false, primary_key: true, auto_increment: true, comment: $t('主键') }),
        col('username', 'varchar(64)', { nullable: false, comment: $t('用户名') }),
        col('email', 'varchar(128)', { comment: $t('邮箱') }),
        col('status', 'tinyint', { nullable: false, default: '1', comment: $t('状态') }),
        col('created_at', 'datetime', { nullable: false, default: 'CURRENT_TIMESTAMP' }) ],
      indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true }, { name: 'uk_username', columns: ['username'], unique: true }],
      foreign_keys: [] },
    { name: 'products', comment: $t('商品表'), columns: [
        col('id', 'bigint', { nullable: false, primary_key: true, auto_increment: true }),
        col('name', 'varchar(128)', { nullable: false, comment: $t('商品名') }),
        col('price', 'decimal(12,2)', { nullable: false, default: '0.00' }),
        col('stock', 'int', { nullable: false, default: '0' }) ],
      indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true }], foreign_keys: [] },
    { name: 'orders', comment: $t('订单表'), columns: [
        col('id', 'bigint', { nullable: false, primary_key: true, auto_increment: true }),
        col('order_no', 'varchar(32)', { nullable: false, comment: $t('订单号') }),
        col('user_id', 'bigint', { nullable: false, comment: $t('用户ID') }),
        col('amount', 'decimal(12,2)', { nullable: false, default: '0.00' }),
        col('status', 'tinyint', { nullable: false, default: '0' }),
        col('created_at', 'datetime', { nullable: false, default: 'CURRENT_TIMESTAMP' }) ],
      indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true }, { name: 'idx_user_status', columns: ['user_id', 'status'], unique: false }],
      foreign_keys: [{ name: 'fk_orders_user', columns: ['user_id'], ref_table: 'users', ref_columns: ['id'], on_delete: 'RESTRICT', on_update: 'CASCADE' }] },
    { name: 'order_items', comment: $t('订单明细'), columns: [
        col('id', 'bigint', { nullable: false, primary_key: true, auto_increment: true }),
        col('order_id', 'bigint', { nullable: false }),
        col('product_id', 'bigint', { nullable: false }),
        col('qty', 'int', { nullable: false, default: '1' }),
        col('price', 'decimal(12,2)', { nullable: false }) ],
      indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true }],
      foreign_keys: [
        { name: 'fk_items_order', columns: ['order_id'], ref_table: 'orders', ref_columns: ['id'], on_delete: 'CASCADE', on_update: 'CASCADE' },
        { name: 'fk_items_product', columns: ['product_id'], ref_table: 'products', ref_columns: ['id'], on_delete: 'RESTRICT', on_update: 'CASCADE' }] },
    { name: 'payments', comment: $t('支付流水'), columns: [
        col('id', 'bigint', { nullable: false, primary_key: true, auto_increment: true }),
        col('order_id', 'bigint', { nullable: false }),
        col('channel', 'varchar(32)', { nullable: false, comment: $t('支付渠道') }),
        col('amount', 'decimal(12,2)', { nullable: false }),
        col('paid_at', 'datetime', {}) ],
      indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true }],
      foreign_keys: [{ name: 'fk_payments_order', columns: ['order_id'], ref_table: 'orders', ref_columns: ['id'], on_delete: 'RESTRICT', on_update: 'CASCADE' }] },
    { name: 'sys_config', columns: [
        col('id', 'int', { nullable: false, primary_key: true, auto_increment: true }),
        col('cfg_key', 'varchar(64)', { nullable: false }),
        col('cfg_value', 'text', {}) ],
      indexes: [{ name: 'PRIMARY', columns: ['id'], unique: true }], foreign_keys: [] },
  ] }
}
export async function mockSyncSchema() {
  if (inTauriEnv()) return []
  await delay(500)
  return [
    { id: 's1', category: 'create_table', table: 'coupon', description: $t('目标不存在表 coupon，需新建'),
      sql: "CREATE TABLE `coupon` (\n  `id` bigint NOT NULL AUTO_INCREMENT,\n  `code` varchar(32) NOT NULL,\n  `amount` decimal(10,2) NOT NULL DEFAULT 0.00,\n  PRIMARY KEY (`id`),\n  UNIQUE KEY `uk_code` (`code`)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;" },
    { id: 's2', category: 'add_column', table: 'orders', description: $t('orders 新增字段 coupon_id'),
      sql: "ALTER TABLE `orders` ADD COLUMN `coupon_id` bigint DEFAULT NULL COMMENT '优惠券ID';" },
    { id: 's3', category: 'modify_column', table: 'users', description: $t('users.email 类型 varchar(64) → varchar(128)'),
      sql: 'ALTER TABLE `users` MODIFY COLUMN `email` varchar(128) DEFAULT NULL;' },
    { id: 's4', category: 'add_index', table: 'orders', description: $t('orders 新增索引 idx_user_status'),
      sql: 'ALTER TABLE `orders` ADD KEY `idx_user_status` (`user_id`,`status`);' },
    { id: 's5', category: 'add_foreign_key', table: 'payments', description: $t('payments 新增外键 fk_payments_order'),
      sql: 'ALTER TABLE `payments` ADD CONSTRAINT `fk_payments_order` FOREIGN KEY (`order_id`) REFERENCES `orders` (`id`);' },
    { id: 's6', category: 'drop_table', table: 'tmp_import_2025', description: $t('源不存在、目标多余表 tmp_import_2025'),
      sql: 'DROP TABLE `tmp_import_2025`;' },
  ]
}
export async function mockSyncData(tables, allowFullReplace) {
  if (inTauriEnv()) return []
  await delay(500)
  return (tables || []).map(t => {
    if (t === 'sys_config') return { table: t, primary_key: [], warning: $t('表 sys_config 无主键，无法增量对比') +
        (allowFullReplace ? $t('，已按整表覆盖生成全量替换项') : $t('，请开启整表覆盖或跳过该表')),
      items: allowFullReplace ? [{ id: t + '-full', category: 'full_replace', action: 'replace', table: t,
        description: $t('整表覆盖 sys_config（128 行）'), sql: 'DELETE FROM `sys_config`; -- 后全量 INSERT 128 行' }] : [] }
    const pk = ['id']
    return { table: t, primary_key: pk, warning: null, items: [
      { id: t + '-i1', category: 'insert_row', action: 'insert', table: t, description: $t('新增行 id=10021'), sql: `INSERT INTO \`${t}\` (\`id\`) VALUES (10021);` },
      { id: t + '-i2', category: 'insert_row', action: 'insert', table: t, description: $t('新增行 id=10022'), sql: `INSERT INTO \`${t}\` (\`id\`) VALUES (10022);` },
      { id: t + '-u1', category: 'update_row', action: 'update', table: t, description: $t('更新行 id=10003（status 0 → 1）'), sql: `UPDATE \`${t}\` SET \`status\` = 1 WHERE \`id\` = 10003;` },
      { id: t + '-d1', category: 'delete_row', action: 'delete', table: t, description: $t('删除行 id=9871（目标多余）'), sql: `DELETE FROM \`${t}\` WHERE \`id\` = 9871;` },
    ] }
  })
}
// 模拟隧道：模块级状态，弹窗重开不丢（ssh_asset_id 对齐 mock/data.js 应用服务器 SSH = 4）
export const mockTunnels = {
  list: [
    { id: 'tun-1', name: $t('生产 MySQL 转发'), kind: 'local', ssh_asset_id: '4', bind_host: '127.0.0.1', bind_port: 13306, target_host: '192.168.1.10', target_port: 3306 },
    { id: 'tun-2', name: $t('SOCKS5 代理'), kind: 'dynamic', ssh_asset_id: '4', bind_host: '127.0.0.1', bind_port: 11080, target_host: '', target_port: 0 },
    { id: 'tun-3', name: $t('回调远程转发'), kind: 'remote', ssh_asset_id: '4', bind_host: '0.0.0.0', bind_port: 18080, target_host: '127.0.0.1', target_port: 8080 },
    { id: 'tun-4', name: $t('支付库转发'), kind: 'local', ssh_asset_id: '10', bind_host: '127.0.0.1', bind_port: 13307, target_host: '192.168.1.14', target_port: 3306 },
    { id: 'tun-5', name: $t('预发 Redis 转发'), kind: 'local', ssh_asset_id: '4', bind_host: '127.0.0.1', bind_port: 16379, target_host: '172.16.0.12', target_port: 6379 },
    { id: 'tun-6', name: $t('ES 转发'), kind: 'local', ssh_asset_id: '4', bind_host: '127.0.0.1', bind_port: 19200, target_host: '192.168.1.31', target_port: 9200 },
  ],
  status: {
    'tun-1': { id: 'tun-1', running: true, local_addr: '127.0.0.1:13306', stats: { bytes_up: 1284500, bytes_down: 8642000, connections: 3 }, error: null },
    'tun-2': { id: 'tun-2', running: false, local_addr: null, stats: { bytes_up: 0, bytes_down: 0, connections: 0 }, error: null },
    'tun-3': { id: 'tun-3', running: false, local_addr: null, stats: { bytes_up: 0, bytes_down: 0, connections: 0 }, error: $t('远程端口 18080 已被占用') },
    'tun-4': { id: 'tun-4', running: true, local_addr: '127.0.0.1:13307', stats: { bytes_up: 420800, bytes_down: 2104500, connections: 1 }, error: null },
    'tun-5': { id: 'tun-5', running: false, local_addr: null, stats: { bytes_up: 0, bytes_down: 0, connections: 0 }, error: null },
    'tun-6': { id: 'tun-6', running: true, local_addr: '127.0.0.1:19200', stats: { bytes_up: 86000, bytes_down: 1284000, connections: 2 }, error: null },
  },
}
// 模拟查询历史（asset_id 对齐 mock/data.js：1 订单库 / 2 PG / 3 Redis / 9 支付库 / 12 测试 MySQL）
const now = Date.now()
export const mockHistory = [
  { id: 'h1', asset_id: '1', asset_name: $t('订单库 MySQL'), kind: 'query',
    sql: 'SELECT id, order_no, user_id, amount, status\nFROM orders\nWHERE status = 1\nORDER BY created_at DESC\nLIMIT 100;',
    result_json: JSON.stringify({ columns: ['id', 'order_no', 'user_id', 'amount', 'status'],
      rows: [[10001, '202612201000', 5000, '128.50', 1], [10002, '202612201001', 5013, '165.70', 1], [10003, '202612201002', 5026, '202.90', 1]] }),
    duration_ms: 18, success: true, error: null, favorite: true, created_at: now - 3600e3 },
  { id: 'h2', asset_id: '1', asset_name: $t('订单库 MySQL'), kind: 'query',
    sql: "UPDATE orders SET status = 2 WHERE id = 10001;",
    result_json: JSON.stringify({ columns: [], rows: [], affected: 1 }),
    duration_ms: 8, success: true, error: null, favorite: false, created_at: now - 7200e3 },
  { id: 'h3', asset_id: '2', asset_name: $t('用户中心 PostgreSQL'), kind: 'query',
    sql: 'SELECT count(*) AS total FROM public.users;',
    result_json: JSON.stringify({ columns: ['total'], rows: [[128450]] }),
    duration_ms: 42, success: true, error: null, favorite: false, created_at: now - 86400e3 },
  { id: 'h4', asset_id: '1', asset_name: $t('订单库 MySQL'), kind: 'query',
    sql: "DELETE FROM payments WHERE created_at < '2025-01-01';",
    result_json: null, duration_ms: 3, success: false, error: $t('只读模式已阻止该变更语句'), favorite: false, created_at: now - 90000e3 },
  { id: 'h5', asset_id: '12', asset_name: $t('测试 MySQL'), kind: 'query',
    sql: 'ALTER TABLE users ADD COLUMN nickname VARCHAR(64);',
    result_json: JSON.stringify({ columns: [], rows: [], affected: 0 }),
    duration_ms: 46, success: true, error: null, favorite: true, created_at: now - 172800e3 },
  { id: 'h6', asset_id: '1', asset_name: $t('订单库 MySQL'), kind: 'query',
    sql: 'SELECT p.name, SUM(oi.qty) AS sold\nFROM order_items oi\nJOIN products p ON p.id = oi.product_id\nGROUP BY p.id\nORDER BY sold DESC\nLIMIT 20;',
    result_json: JSON.stringify({ columns: ['name', 'sold'], rows: [['冬季羽绒服', 8420], ['蓝牙耳机', 6310], ['保温杯', 4208]] }),
    duration_ms: 96, success: true, error: null, favorite: true, created_at: now - 5400e3 },
  { id: 'h7', asset_id: '3', asset_name: $t('缓存 Redis'), kind: 'query',
    sql: 'SCAN 0 MATCH session:* COUNT 50',
    result_json: JSON.stringify({ columns: ['cursor', 'keys'], rows: [['42', 'session:9f31ac,session:a82b1e']] }),
    duration_ms: 5, success: true, error: null, favorite: false, created_at: now - 10800e3 },
  { id: 'h8', asset_id: '2', asset_name: $t('用户中心 PostgreSQL'), kind: 'query',
    sql: "SELECT city, COUNT(*) FROM users GROUP BY city ORDER BY 2 DESC;",
    result_json: JSON.stringify({ columns: ['city', 'count'], rows: [['上海', 28420], ['北京', 24110], ['广州', 19880]] }),
    duration_ms: 68, success: true, error: null, favorite: false, created_at: now - 150000e3 },
  { id: 'h9', asset_id: '9', asset_name: $t('支付库 MySQL'), kind: 'query',
    sql: 'SELECT channel, COUNT(*), SUM(amount) FROM payments WHERE status=1 GROUP BY channel;',
    result_json: JSON.stringify({ columns: ['channel', 'cnt', 'sum'], rows: [['alipay', 42010, '1280450.00'], ['wechat', 38120, '1102800.50']] }),
    duration_ms: 55, success: true, error: null, favorite: true, created_at: now - 200000e3 },
  { id: 'h10', asset_id: '1', asset_name: $t('订单库 MySQL'), kind: 'query',
    sql: 'EXPLAIN SELECT * FROM orders WHERE user_id = 5001;',
    result_json: JSON.stringify({ columns: ['id', 'select_type', 'table', 'type', 'key', 'rows'],
      rows: [[1, 'SIMPLE', 'orders', 'ref', 'idx_user_id', 12]] }),
    duration_ms: 4, success: true, error: null, favorite: false, created_at: now - 250000e3 },
  { id: 'h11', asset_id: '15', asset_name: $t('报表 ClickHouse'), kind: 'query',
    sql: 'SELECT toDate(created_at) d, sum(amount) FROM ods_orders GROUP BY d ORDER BY d DESC LIMIT 7;',
    result_json: JSON.stringify({ columns: ['d', 'sum'], rows: [['2026-12-20', '1284500.00'], ['2026-12-19', '1198200.50']] }),
    duration_ms: 120, success: true, error: null, favorite: false, created_at: now - 300000e3 },
  { id: 'h12', asset_id: '12', asset_name: $t('测试 MySQL'), kind: 'query',
    sql: "INSERT INTO products (name, price) VALUES ('demo', 9.9);",
    result_json: null, duration_ms: 2, success: false, error: $t('Column \'stock\' cannot be null'), favorite: false, created_at: now - 320000e3 },
]

if (inTauriEnv()) { mockTunnels.list = []; mockTunnels.status = {}; mockHistory.length = 0 }
// 全局查询历史「填回编辑器」跨视图传递：目标视图可能尚未挂载，先存待办，挂载时取走
export function setPendingFill(fill) {
  try { localStorage.setItem('lmdesk-pending-fill', JSON.stringify({ ...fill, at: Date.now() })) } catch {}
}
export function takePendingFill(asset) {
  try {
    const raw = localStorage.getItem('lmdesk-pending-fill'); if (!raw) return null
    const fill = JSON.parse(raw)
    const match = (fill.assetId == null && !fill.assetName) || String(fill.assetId) === String(asset?.raw?.id ?? asset?.id) || fill.assetName === asset?.name
    if (!match || Date.now() - fill.at > 30000) return null
    localStorage.removeItem('lmdesk-pending-fill')
    return fill
  } catch { return null }
}

// 全局搜索点表跨视图传递：目标数据库视图可能尚未挂载（新标签/异步组件），
// 先存待办，视图挂载并连上元数据后取走打开对应表；已挂载时走 lmdesk:db-nav 事件，
// 视图处理事件时清掉待办，避免下次挂载重复打开。
export function setPendingDbNav(nav) {
  try { localStorage.setItem('lmdesk-pending-db-nav', JSON.stringify({ ...nav, at: Date.now() })) } catch {}
}
export function takePendingDbNav(asset) {
  try {
    const raw = localStorage.getItem('lmdesk-pending-db-nav'); if (!raw) return null
    const nav = JSON.parse(raw)
    const match = String(nav.assetId) === String(asset?.raw?.id ?? asset?.id)
    if (!match || Date.now() - nav.at > 30000) return null
    localStorage.removeItem('lmdesk-pending-db-nav')
    return nav
  } catch { return null }
}
export function clearPendingDbNav(assetId) {
  try {
    const raw = localStorage.getItem('lmdesk-pending-db-nav'); if (!raw) return
    const nav = JSON.parse(raw)
    if (String(nav.assetId) === String(assetId)) localStorage.removeItem('lmdesk-pending-db-nav')
  } catch {}
}
