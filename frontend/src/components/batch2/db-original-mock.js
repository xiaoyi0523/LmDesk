// DbOriginalView 模拟行构造与初始列表（原 DbOriginalView.vue 内联拆出，逻辑逐字保留并扩充）。
import { t as $t } from '../../locales/index.js'

export function useDbMock({ type, schema, db }) {
  function mockRow(name, comment, extra = {}) {
    return {
      name, comment, rows: '128,450', data: '48.2 MB', index: '12.6 MB', autoInc: '128451',
      engine: type === 'ClickHouse' ? 'MergeTree' : type === 'TDengine' ? $t('超级表') : type === 'Doris' || type === 'StarRocks' ? 'OLAP' : 'InnoDB',
      charset: 'utf8mb4',
      updated: '2026-12-20 09:12', created: '2026-12-01 10:00:00', owner: 'postgres', tablespace: 'pg_default',
      pk: 'id', fields: '5', indexes: '2', fks: '1', type: '', estDocs: '128,450', dataSize: '48.2 MB', indexSize: '12.6 MB',
      sampleFields: '_id, name, price', indexCount: '3', sortKey: 'id', partitionKey: 'toYYYYMM(created_at)',
      storagePolicy: 'default', temp: $t('否'), docCount: '128,450', storeSize: '96.3 MB', priSize: '48.1 MB', fieldCount: '8',
      schema: schema.value, _db: db.value, _kind: 'table', ...extra,
    }
  }

  const sqlish = [
    mockRow('users', $t('用户表')),
    mockRow('orders', $t('订单表'), { rows: '982,310', data: '386 MB', index: '96 MB', autoInc: '982311', fields: '12', indexes: '5', fks: '2' }),
    mockRow('order_items', $t('订单明细'), { rows: '2,410,880', data: '512 MB', index: '128 MB', autoInc: '2410881', fields: '8', indexes: '4', fks: '2' }),
    mockRow('products', $t('商品表'), { rows: '8,642', data: '8.4 MB', index: '2.1 MB', autoInc: '8643', fields: '16', indexes: '6' }),
    mockRow('payments', $t('支付流水'), { rows: '763,204', data: '210 MB', index: '64 MB', autoInc: '763205' }),
    mockRow('addresses', $t('收货地址'), { rows: '95,620', data: '18.4 MB', index: '4.2 MB', autoInc: '95621' }),
    mockRow('inventory', $t('库存'), { rows: '8,642', data: '3.2 MB', index: '1.1 MB' }),
    mockRow('shipments', $t('发货单'), { rows: '612,440', data: '128 MB', index: '36 MB' }),
    mockRow('refunds', $t('退款单'), { rows: '28,420', data: '12.6 MB', index: '3.4 MB' }),
    mockRow('reviews', $t('商品评价'), { rows: '156,204', data: '64 MB', index: '18 MB' }),
    mockRow('categories', $t('类目'), { rows: '186', data: '96 KB', index: '24 KB', autoInc: '187' }),
    mockRow('brands', $t('品牌'), { rows: '420', data: '180 KB', index: '48 KB' }),
    mockRow('operation_log', $t('操作日志'), { rows: '5,210,330', data: '1.2 GB', index: '340 MB', autoInc: '5210331' }),
    mockRow('user_login_log', $t('登录日志'), { rows: '4,201,880', data: '980 MB', index: '210 MB' }),
    mockRow('notifications', $t('站内信'), { rows: '890,120', data: '156 MB', index: '42 MB' }),
    mockRow('v_daily_sales', $t('日销售额视图'), { _kind: 'view', engine: 'VIEW', rows: '—', data: '—', index: '—', autoInc: '—' }),
    mockRow('v_user_order_stat', $t('用户订单统计视图'), { _kind: 'view', engine: 'VIEW', rows: '—', data: '—', index: '—', autoInc: '—' }),
    mockRow('v_hot_products', $t('热销商品视图'), { _kind: 'view', engine: 'VIEW', rows: '—', data: '—', index: '—', autoInc: '—' }),
  ]

  const mongo = [
    mockRow('products', $t('商品'), { estDocs: '8,642', dataSize: '8.4 MB', indexSize: '2.1 MB', sampleFields: '_id, name, price, stock, status', indexCount: '4' }),
    mockRow('orders', $t('订单'), { estDocs: '982,310', dataSize: '386 MB', indexSize: '96 MB', sampleFields: '_id, order_no, user_id, amount, status', indexCount: '5' }),
    mockRow('users', $t('用户'), { sampleFields: '_id, nickname, phone, level, city' }),
    mockRow('reviews', $t('评价'), { estDocs: '56,204', dataSize: '22.7 MB', indexSize: '6.3 MB', sampleFields: '_id, product_id, score, content', indexCount: '2' }),
    mockRow('carts', $t('购物车'), { estDocs: '42,180', dataSize: '6.8 MB', indexSize: '1.9 MB', sampleFields: '_id, user_id, items, updated_at', indexCount: '2' }),
    mockRow('coupons', $t('优惠券'), { estDocs: '1,280', dataSize: '420 KB', indexSize: '96 KB', sampleFields: '_id, code, discount, expire_at', indexCount: '3' }),
    mockRow('inventory', $t('库存'), { estDocs: '8,642', dataSize: '3.2 MB', indexSize: '1.1 MB', sampleFields: '_id, sku, qty, warehouse', indexCount: '3' }),
    mockRow('sessions', $t('会话'), { estDocs: '210,450', dataSize: '48 MB', indexSize: '12 MB', sampleFields: '_id, user_id, token, expire_at', indexCount: '2' }),
    mockRow('audit_logs', $t('审计日志'), { estDocs: '1,204,556', dataSize: '286 MB', indexSize: '72 MB', sampleFields: '_id, actor, action, payload, ts', indexCount: '3' }),
    mockRow('v_hot_products', $t('热销视图'), { type: $t('视图'), _kind: 'view', estDocs: '—', dataSize: '—', indexSize: '—', indexCount: '0' }),
  ]

  const es = [
    mockRow('products-2026.12', '', { docCount: '8,642', storeSize: '24.6 MB', priSize: '12.3 MB', fieldCount: '8' }),
    mockRow('products-2026.11', '', { docCount: '7,980', storeSize: '21.2 MB', priSize: '21.2 MB', fieldCount: '8' }),
    mockRow('products-2026.10', '', { docCount: '7,540', storeSize: '19.8 MB', priSize: '19.8 MB', fieldCount: '8' }),
    mockRow('orders-2026.12', '', { docCount: '982,310', storeSize: '612 MB', priSize: '306 MB', fieldCount: '12' }),
    mockRow('orders-2026.11', '', { docCount: '901,220', storeSize: '548 MB', priSize: '274 MB', fieldCount: '12' }),
    mockRow('logs-app-2026.12.20', '', { docCount: '1,204,556', storeSize: '486 MB', priSize: '243 MB', fieldCount: '9' }),
    mockRow('logs-app-2026.12.19', '', { docCount: '1,102,440', storeSize: '452 MB', priSize: '226 MB', fieldCount: '9' }),
    mockRow('logs-nginx-2026.12.20', '', { docCount: '3,420,880', storeSize: '890 MB', priSize: '445 MB', fieldCount: '11' }),
    mockRow('users-2026.11', '', { storeSize: '96.3 MB', priSize: '48.1 MB', docCount: '128,450', fieldCount: '10' }),
    mockRow('reviews-2026.12', '', { docCount: '156,204', storeSize: '84 MB', priSize: '42 MB', fieldCount: '7' }),
    mockRow('metrics-2026.12.20', '', { docCount: '8,420,100', storeSize: '1.2 GB', priSize: '620 MB', fieldCount: '6' }),
  ]

  const clickhouse = [
    mockRow('ods_orders', $t('订单明细 ODS'), { rows: '12,840,220', data: '4.2 GB', engine: 'MergeTree', partitionKey: 'toYYYYMM(created_at)', sortKey: '(user_id, created_at)' }),
    mockRow('ods_events', $t('埋点事件'), { rows: '128,450,000', data: '38 GB', engine: 'MergeTree', partitionKey: 'toYYYYMMDD(event_time)', sortKey: '(user_id, event_time)' }),
    mockRow('dws_daily_sales', $t('日销售汇总'), { rows: '1,460', data: '12 MB', engine: 'SummingMergeTree', partitionKey: 'toYYYYMM(stat_date)', sortKey: 'stat_date' }),
    mockRow('dws_user_funnel', $t('用户漏斗'), { rows: '90', data: '2.4 MB', engine: 'AggregatingMergeTree', sortKey: 'stat_date' }),
    mockRow('dim_products', $t('商品维表'), { rows: '8,642', data: '8.4 MB', engine: 'ReplacingMergeTree', sortKey: 'product_id' }),
    mockRow('dim_users', $t('用户维表'), { rows: '128,450', data: '48 MB', engine: 'ReplacingMergeTree', sortKey: 'user_id' }),
    mockRow('ads_gmv_city', $t('城市 GMV'), { rows: '12,600', data: '6.2 MB', engine: 'MergeTree', sortKey: '(stat_date, city)' }),
    mockRow('ads_top_sku', $t('热销 SKU'), { rows: '30', data: '420 KB', engine: 'MergeTree', sortKey: 'rank' }),
  ]

  const tdengine = [
    mockRow('meters', $t('电表超级表'), { rows: '86,400,000', data: '12 GB', engine: $t('超级表'), fields: '6', indexes: '1' }),
    mockRow('d1001', $t('电表 d1001'), { rows: '2,592,000', data: '360 MB', engine: $t('子表') }),
    mockRow('d1002', $t('电表 d1002'), { rows: '2,580,120', data: '358 MB', engine: $t('子表') }),
    mockRow('d1003', $t('电表 d1003'), { rows: '2,401,880', data: '334 MB', engine: $t('子表') }),
    mockRow('sensors', $t('传感器超级表'), { rows: '42,000,000', data: '6.8 GB', engine: $t('超级表') }),
    mockRow('s_temp_01', $t('温度传感器'), { rows: '1,200,000', data: '180 MB', engine: $t('子表') }),
    mockRow('s_hum_01', $t('湿度传感器'), { rows: '1,180,000', data: '176 MB', engine: $t('子表') }),
  ]

  const cassandra = [
    mockRow('users_by_id', $t('用户主键表'), { rows: '128,450', data: '48 MB', fields: '8', indexes: '0', pk: 'user_id' }),
    mockRow('orders_by_user', $t('用户订单'), { rows: '982,310', data: '386 MB', fields: '10', pk: 'user_id, order_id' }),
    mockRow('sessions', $t('会话'), { rows: '210,450', data: '42 MB', fields: '6', pk: 'session_id' }),
    mockRow('events_by_day', $t('按日事件'), { rows: '12,840,220', data: '2.1 GB', fields: '7', pk: 'day, event_id' }),
    mockRow('product_views', $t('商品浏览'), { rows: '5,420,880', data: '860 MB', fields: '5', pk: 'product_id, ts' }),
  ]

  const dorisLike = [
    mockRow('ods_orders', $t('订单明细'), { rows: '12,840,220', data: '4.2 GB', engine: 'OLAP', fields: '18' }),
    mockRow('dws_gmv_daily', $t('日 GMV'), { rows: '1,460', data: '8 MB', engine: 'OLAP' }),
    mockRow('dim_sku', $t('SKU 维表'), { rows: '8,642', data: '12 MB', engine: 'OLAP' }),
    mockRow('ads_city_rank', $t('城市排行'), { rows: '420', data: '1.2 MB', engine: 'OLAP' }),
    mockRow('ads_channel_roi', $t('渠道 ROI'), { rows: '86', data: '640 KB', engine: 'OLAP' }),
    mockRow('ods_pageviews', $t('页面浏览'), { rows: '86,400,000', data: '28 GB', engine: 'OLAP' }),
  ]

  let rowsData
  if (type === 'MongoDB') rowsData = mongo
  else if (type === 'Elasticsearch') rowsData = es
  else if (type === 'ClickHouse') rowsData = clickhouse
  else if (type === 'TDengine') rowsData = tdengine
  else if (type === 'Cassandra') rowsData = cassandra
  else if (type === 'Doris' || type === 'StarRocks') rowsData = dorisLike
  else rowsData = sqlish

  return { mockRow, rowsData }
}
