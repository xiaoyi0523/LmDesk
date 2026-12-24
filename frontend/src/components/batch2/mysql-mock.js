// MysqlView 模拟数据定义（原 MysqlView.vue 内联拆出）。
// 工厂在 setup 时调用，$t 求值时机不变；rows/cats 由组件 ref() 包裹。
import { t as $t } from '../../locales/index.js'
import { tableColumns } from '../../mock/data.js'

function tbl(name, comment, rows, data, index, autoInc, updated, created, extra = {}) {
  return {
    name, comment, rows, data, index, autoInc,
    engine: extra.engine || 'InnoDB', charset: 'utf8mb4',
    updated, created, ...extra,
  }
}

export function buildMysqlMock() {
  const columns = [
    {key:'name',title:$t('名称')},{key:'comment',title:$t('注释')},{key:'rows',title:$t('预估行数')},
    {key:'data',title:$t('数据长度')},{key:'index',title:$t('索引长度')},{key:'autoInc',title:$t('自增')},
    {key:'engine',title:$t('引擎')},{key:'charset',title:$t('编码')},{key:'updated',title:$t('更新时间')},
  ]
  const rowsData = [
    tbl('users',$t('用户表'),'128,450','48.2 MB','12.6 MB','128451','2026-12-20 09:12','2025-08-14 10:20'),
    tbl('orders',$t('订单表'),'982,310','386 MB','96 MB','982311','2026-12-20 11:40','2025-08-14 10:21'),
    tbl('order_items',$t('订单明细'),'2,410,880','512 MB','128 MB','2410881','2026-12-20 11:41','2025-08-14 10:22'),
    tbl('products',$t('商品表'),'8,642','8.4 MB','2.1 MB','8643','2026-12-19 22:03','2025-09-02 15:40'),
    tbl('payments',$t('支付流水'),'763,204','210 MB','64 MB','763205','2026-12-20 10:26','2025-09-10 09:12'),
    tbl('sys_config',$t('系统配置'),'128','64 KB','16 KB','129','2026-12-18 15:30','2025-08-14 10:18'),
    tbl('operation_log',$t('操作日志'),'5,210,330','1.2 GB','340 MB','5210331','2026-12-20 12:01','2025-08-20 11:00'),
    tbl('addresses',$t('收货地址'),'95,620','18.4 MB','4.2 MB','95621','2026-12-20 08:55','2025-09-01 10:00'),
    tbl('cart_items',$t('购物车'),'42,180','6.8 MB','1.9 MB','42181','2026-12-20 11:02','2025-09-05 11:00'),
    tbl('coupons',$t('优惠券'),'1,280','420 KB','96 KB','1281','2026-12-19 16:40','2025-10-01 09:00'),
    tbl('coupon_claims',$t('领券记录'),'286,450','42 MB','18 MB','286451','2026-12-20 11:50','2025-10-01 09:10'),
    tbl('inventory',$t('库存'),'8,642','3.2 MB','1.1 MB','8643','2026-12-20 11:55','2025-09-02 15:45'),
    tbl('inventory_log',$t('库存变动'),'1,902,840','286 MB','72 MB','1902841','2026-12-20 11:56','2025-09-02 16:00'),
    tbl('shipments',$t('发货单'),'612,440','128 MB','36 MB','612441','2026-12-20 10:18','2025-09-12 10:00'),
    tbl('refunds',$t('退款单'),'28,420','12.6 MB','3.4 MB','28421','2026-12-20 09:44','2025-09-15 11:00'),
    tbl('reviews',$t('商品评价'),'156,204','64 MB','18 MB','156205','2026-12-19 21:10','2025-10-08 14:00'),
    tbl('categories',$t('类目'),'186','96 KB','24 KB','187','2026-12-15 14:00','2025-08-14 10:30'),
    tbl('brands',$t('品牌'),'420','180 KB','48 KB','421','2026-12-12 11:20','2025-08-14 10:31'),
    tbl('user_login_log',$t('登录日志'),'4,201,880','980 MB','210 MB','4201881','2026-12-20 12:05','2025-08-20 12:00'),
    tbl('notifications',$t('站内信'),'890,120','156 MB','42 MB','890121','2026-12-20 11:30','2025-11-01 09:00'),
    tbl('roles',$t('角色'),'24','16 KB','8 KB','25','2026-12-01 10:00','2025-08-14 10:25'),
    tbl('role_permissions',$t('角色权限'),'186','48 KB','16 KB','187','2026-12-01 10:01','2025-08-14 10:26'),
    tbl('v_daily_sales',$t('日销售额视图'),'—','—','—','—','2026-12-01 08:00','2025-11-01 08:00',{engine:'VIEW'}),
    tbl('v_user_order_stat',$t('用户订单统计视图'),'—','—','—','—','2026-12-10 09:00','2025-11-10 09:00',{engine:'VIEW'}),
    tbl('v_hot_products',$t('热销商品视图'),'—','—','—','—','2026-12-12 08:00','2025-11-12 08:00',{engine:'VIEW'}),
  ]
  const cats=[
    {label:$t('表'),icon:'mdi-table',color:'#3E9B8F',count:0,tab:$t('表')},
    {label:$t('视图'),icon:'mdi-view-dashboard-outline',color:'#7C5CD6',count:0,tab:$t('视图')},
    {label:$t('序列'),icon:'mdi-pound',color:'#2E9E5B',count:0,tab:$t('序列')},
    {label:$t('查询'),icon:'mdi-console-line',color:'#3671E8',count:0,tab:$t('查询')},
    {label:$t('ER 图'),icon:'mdi-relation-many-to-many',color:'#3671E8',count:0,tab:$t('ER 图')},
    {label:$t('存储过程/函数'),icon:'mdi-function-variant',color:'#D9930D',count:0,tab:$t('存储过程/函数')},
  ]
  const metrics=[
    {label:$t('内存使用'),icon:'mdi-memory',value:'3.8',unit:'GB / 8 GB',percent:47,sub:$t('InnoDB Buffer Pool 命中率 99.2%')},
    {label:$t('磁盘读取'),icon:'mdi-harddisk',value:'12.4',unit:'MB/s',percent:24,sub:'IOPS 1,240'},
    {label:$t('磁盘写入'),icon:'mdi-harddisk-plus',value:'8.1',unit:'MB/s',percent:16,sub:'IOPS 860'},
    {label:$t('当前连接'),icon:'mdi-connection',value:'86',unit:$t('/ 151 最大'),percent:57,sub:$t('活跃 12 · 休眠 74')},
    {label:$t('网络上传'),icon:'mdi-upload-network-outline',value:'4.6',unit:'MB/s',percent:31,sub:$t('累计发送 1.82 TB')},
    {label:$t('网络下载'),icon:'mdi-download-network-outline',value:'2.9',unit:'MB/s',percent:19,sub:$t('累计接收 964 GB')},
    {label:$t('查询缓存命中'),icon:'mdi-cached',value:'96.8',unit:'%',percent:97,sub:'QPS 2,431'},
    {label:$t('慢查询'),icon:'mdi-timer-alert-outline',value:'17',unit:$t('次/小时'),percent:12,sub:$t('阈值 long_query_time=1s')},
  ]
  const procs=[
    {id:10241,user:'root',host:'192.168.1.20:53122',db:'order_db',cmd:'Query',time:0,state:'executing',sql:'SELECT * FROM orders WHERE status=1'},
    {id:10238,user:'app',host:'192.168.1.21:41002',db:'order_db',cmd:'Sleep',time:142,state:'',sql:'—'},
    {id:10235,user:'app',host:'192.168.1.21:41019',db:'user_db',cmd:'Query',time:1,state:'Sending data',sql:'SELECT COUNT(*) FROM users'},
    {id:10190,user:'repl',host:'192.168.1.15:3306',db:'—',cmd:'Binlog Dump',time:86400,state:'Master has sent all binlog',sql:'—'},
    {id:10250,user:'pay',host:'192.168.1.22:40011',db:'payment_db',cmd:'Query',time:0,state:'updating',sql:'UPDATE payments SET status=1 WHERE id=90021'},
    {id:10251,user:'readonly',host:'10.0.0.55:51200',db:'report_db',cmd:'Query',time:3,state:'Sending data',sql:'SELECT date, SUM(amount) FROM v_daily_sales GROUP BY date'},
    {id:10252,user:'app',host:'192.168.1.21:41033',db:'order_db',cmd:'Sleep',time:8,state:'',sql:'—'},
    {id:10253,user:'backup',host:'192.168.1.30:3306',db:'—',cmd:'Sleep',time:1200,state:'',sql:'—'},
  ]
  const accounts=[
    {name:'root',host:'localhost',plugin:'caching_sha2_password',priv:'ALL PRIVILEGES',locked:$t('否')},
    {name:'app',host:'192.168.1.%',plugin:'caching_sha2_password',priv:'SELECT, INSERT, UPDATE, DELETE',locked:$t('否')},
    {name:'readonly',host:'%',plugin:'mysql_native_password',priv:'SELECT',locked:$t('否')},
    {name:'backup',host:'192.168.1.30',plugin:'caching_sha2_password',priv:'SELECT, LOCK TABLES, RELOAD',locked:$t('否')},
    {name:'pay',host:'192.168.1.%',plugin:'caching_sha2_password',priv:'SELECT, INSERT, UPDATE',locked:$t('否')},
    {name:'repl',host:'192.168.1.15',plugin:'caching_sha2_password',priv:'REPLICATION SLAVE',locked:$t('否')},
    {name:'monitor',host:'%',plugin:'caching_sha2_password',priv:'PROCESS, REPLICATION CLIENT',locked:$t('否')},
    {name:'legacy',host:'10.0.0.%',plugin:'mysql_native_password',priv:'SELECT',locked:$t('是')},
  ]
  const names=[$t('张三'),$t('李四'),$t('王五'),$t('赵六'),$t('钱七'),$t('孙八'),$t('周九'),$t('吴十'),
    $t('郑一'),$t('冯二'),$t('陈三'),$t('褚四'),$t('卫五'),$t('蒋六'),$t('沈七'),$t('韩八')]
  const MOCK_USERS={
    cols:['id','name','email','age','level','city','created_at'],
    types:['bigint','varchar(64)','varchar(128)','int','varchar(16)','varchar(32)','datetime'],
    rows:names.map((n,i)=>[
      i+1, n, `user${i+1}@example.com`, 22+(i*3)%28,
      ['普通','银牌','金牌','钻石'][i%4],
      ['上海','北京','广州','深圳','杭州','成都'][i%6],
      `2026-12-${String(1+(i%20)).padStart(2,'0')} ${10+(i%8)}:${String(i*3%60).padStart(2,'0')}:00`,
    ]),
  }
  // 按库模拟表：左侧树展开不同库显示各自的表（与真模式 catsByDb 同形）
  const tablesByDb = {
    order_db: rowsData,
    user_db: [
      tbl('users',$t('用户表'),'128,450','48.2 MB','12.6 MB','128451','2026-12-20 09:12','2025-08-14 10:20'),
      tbl('user_profiles',$t('用户资料'),'126,980','92 MB','8.4 MB','126981','2026-12-20 09:13','2025-08-14 10:21'),
      tbl('user_addresses',$t('收货地址'),'95,620','18.4 MB','4.2 MB','95621','2026-12-20 08:55','2025-09-01 10:00'),
      tbl('login_log',$t('登录日志'),'4,201,880','980 MB','210 MB','4201881','2026-12-20 12:05','2025-08-20 12:00'),
      tbl('v_active_users',$t('活跃用户视图'),'—','—','—','—','2026-12-01 08:00','2025-11-01 08:00',{engine:'VIEW'}),
    ],
    report_db: [
      tbl('daily_sales',$t('日销售额汇总'),'36,500','12 MB','2.1 MB','36501','2026-12-20 02:00','2025-09-01 08:00'),
      tbl('monthly_report',$t('月度报表'),'1,200','640 KB','96 KB','1201','2026-12-01 02:00','2025-09-01 08:05'),
      tbl('v_daily_sales',$t('日销售额视图'),'—','—','—','—','2026-12-01 08:00','2025-11-01 08:00',{engine:'VIEW'}),
    ],
    information_schema: [
      tbl('TABLES',$t('表目录'),'—','—','—','—','—','—'),
      tbl('COLUMNS',$t('列目录'),'—','—','—','—','—','—'),
      tbl('SCHEMATA',$t('库目录'),'—','—','—','—','—','—'),
    ],
    mysql: [
      tbl('user',$t('账号表'),'8','64 KB','16 KB','—','2026-12-18 15:30','2025-08-14 10:18'),
      tbl('db',$t('库权限表'),'12','64 KB','16 KB','—','2026-12-18 15:30','2025-08-14 10:18'),
    ],
    performance_schema: [
      tbl('events_statements_summary_by_digest',$t('语句摘要'),'—','—','—','—','—','—'),
      tbl('threads',$t('线程表'),'—','—','—','—','—','—'),
    ],
    sys: [
      tbl('host_summary',$t('主机汇总视图'),'—','—','—','—','—','—',{engine:'VIEW'}),
      tbl('statement_analysis',$t('语句分析视图'),'—','—','—','—','—','—',{engine:'VIEW'}),
    ],
  }
  return { columns, rowsData, tablesByDb, cats, metrics, procs, accounts, MOCK_USERS }
}

// 模拟列类型/注释（原 MysqlView.vue 内联拆出，工厂在 setup 时调用）
export function createMockColMeta() {
  return {
    users: Object.fromEntries([
      ['id', ['bigint', $t('主键')]], ['name', ['varchar(64)', $t('昵称')]], ['email', ['varchar(128)', $t('邮箱')]],
      ['age', ['int', $t('年龄')]], ['level', ['varchar(16)', $t('会员等级')]], ['city', ['varchar(32)', $t('城市')]],
      ['created_at', ['datetime', $t('创建时间')]],
    ]),
    orders: Object.fromEntries((tableColumns || []).map(c => [c.name, [c.type, c.comment || '']])),
  }
}

export function applyMockColMeta(meta, names, table, dataColTypes, dataColComments) {
  const map = meta[table] || meta.orders || {}
  dataColTypes.value = names.map(n => map[n]?.[0] || '')
  dataColComments.value = names.map(n => map[n]?.[1] || '')
}
