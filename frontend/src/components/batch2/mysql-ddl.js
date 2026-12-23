// MysqlView DDL 查看与存储过程/函数列表（原 MysqlView.vue 内联拆出，逻辑逐字保留）。
import { ref } from 'vue'
import { dbExecute } from '../../api/tauri.js'
import { rawOf, quoteIdent } from '../../api/real.js'
import { errText } from '../../utils/errors.js'
import { tableColumns } from '../../mock/data.js'
import { t as $t } from '../../locales/index.js'
import { fmtMetaTime } from '../../utils/table-meta.js'

function colLine(c) {
  const nullSql = c.nullable === 'NO' ? ' NOT NULL' : ''
  let def = ''
  if (c.default !== undefined && c.default !== '') {
    def = /^CURRENT_TIMESTAMP$/i.test(c.default)
      ? ` DEFAULT ${c.default}`
      : ` DEFAULT '${String(c.default).replace(/'/g, "''")}'`
  }
  const auto = c.key === 'PRI' && /int/i.test(c.type) ? ' AUTO_INCREMENT' : ''
  const comment = c.comment ? ` COMMENT '${String(c.comment).replace(/'/g, "''")}'` : ''
  return `  \`${c.name}\` ${c.type}${nullSql}${auto}${def}${comment}`
}

function mockCreateTable(name, cols, extra = '') {
  const lines = cols.map(colLine)
  const pri = cols.filter(c => c.key === 'PRI').map(c => c.name)
  const uni = cols.filter(c => c.key === 'UNI').map(c => c.name)
  const mul = cols.filter(c => c.key === 'MUL').map(c => c.name)
  if (pri.length) lines.push(`  PRIMARY KEY (\`${pri.join('`,`')}\`)`)
  for (const u of uni) lines.push(`  UNIQUE KEY \`uk_${u}\` (\`${u}\`)`)
  for (const m of mul) lines.push(`  KEY \`idx_${m}\` (\`${m}\`)`)
  return `CREATE TABLE \`${name}\` (\n${lines.join(',\n')}\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4${extra ? ' ' + extra : ''};`
}

const MOCK_DDL = {
  users: () => mockCreateTable('users', [
    { name: 'id', type: 'bigint', nullable: 'NO', key: 'PRI', default: '', comment: '主键' },
    { name: 'name', type: 'varchar(64)', nullable: 'YES', key: '', default: '', comment: '昵称' },
    { name: 'email', type: 'varchar(128)', nullable: 'YES', key: 'UNI', default: '', comment: '邮箱' },
    { name: 'age', type: 'int', nullable: 'YES', key: '', default: '', comment: '年龄' },
    { name: 'level', type: 'varchar(16)', nullable: 'YES', key: '', default: '普通', comment: '会员等级' },
    { name: 'city', type: 'varchar(32)', nullable: 'YES', key: 'MUL', default: '', comment: '城市' },
    { name: 'created_at', type: 'datetime', nullable: 'YES', key: '', default: 'CURRENT_TIMESTAMP', comment: '创建时间' },
  ], "COMMENT='用户表'"),
  orders: () => mockCreateTable('orders', tableColumns.length ? tableColumns : [
    { name: 'id', type: 'bigint unsigned', nullable: 'NO', key: 'PRI', default: '', comment: '主键' },
    { name: 'order_no', type: 'varchar(32)', nullable: 'NO', key: 'UNI', default: '', comment: '订单号' },
    { name: 'user_id', type: 'bigint', nullable: 'NO', key: 'MUL', default: '0', comment: '用户ID' },
    { name: 'amount', type: 'decimal(12,2)', nullable: 'NO', key: '', default: '0.00', comment: '金额' },
    { name: 'status', type: 'tinyint', nullable: 'NO', key: 'MUL', default: '0', comment: '状态' },
    { name: 'created_at', type: 'datetime', nullable: 'NO', key: '', default: 'CURRENT_TIMESTAMP', comment: '创建时间' },
  ], "COMMENT='订单表'"),
  products: () => mockCreateTable('products', [
    { name: 'id', type: 'bigint', nullable: 'NO', key: 'PRI', default: '', comment: '主键' },
    { name: 'name', type: 'varchar(128)', nullable: 'NO', key: '', default: '', comment: '商品名' },
    { name: 'price', type: 'decimal(12,2)', nullable: 'NO', key: '', default: '0.00', comment: '售价' },
    { name: 'stock', type: 'int', nullable: 'NO', key: '', default: '0', comment: '库存' },
    { name: 'category_id', type: 'bigint', nullable: 'YES', key: 'MUL', default: '', comment: '类目' },
    { name: 'created_at', type: 'datetime', nullable: 'YES', key: '', default: 'CURRENT_TIMESTAMP', comment: '创建时间' },
  ], "COMMENT='商品表'"),
  payments: () => mockCreateTable('payments', [
    { name: 'id', type: 'bigint', nullable: 'NO', key: 'PRI', default: '', comment: '主键' },
    { name: 'order_id', type: 'bigint', nullable: 'NO', key: 'MUL', default: '', comment: '订单ID' },
    { name: 'amount', type: 'decimal(12,2)', nullable: 'NO', key: '', default: '0.00', comment: '金额' },
    { name: 'channel', type: 'varchar(16)', nullable: 'YES', key: '', default: '', comment: '渠道' },
    { name: 'status', type: 'tinyint', nullable: 'NO', key: 'MUL', default: '0', comment: '状态' },
    { name: 'created_at', type: 'datetime', nullable: 'YES', key: '', default: 'CURRENT_TIMESTAMP', comment: '创建时间' },
  ], "COMMENT='支付流水'"),
}

export function useMysqlDdl({ props, real, db, sel, routineRows, cats, toast }) {
  const ddlOpen=ref(false), ddlText=ref('')
  async function fetchDdl(row){
    const name=row?.name||sel.value?.name; if(!name) return $t('-- 请先选择一张表')
    if(real){ try{ const res=await dbExecute(rawOf(props.asset),'SHOW CREATE TABLE '+quoteIdent(db.value)+'.'+quoteIdent(name))
      return res?.[0]?.rows?.[0]?.[1]||JSON.stringify(res) }catch(e){ return '-- 获取 DDL 失败：'+errText(e) } }
    if (MOCK_DDL[name]) return MOCK_DDL[name]()
    if (String(name).startsWith('v_')) {
      return `CREATE VIEW \`${name}\` AS\nSELECT 1 AS id, NOW() AS created_at;`
    }
    return mockCreateTable(name, [
      { name: 'id', type: 'bigint', nullable: 'NO', key: 'PRI', default: '', comment: '主键' },
      { name: 'created_at', type: 'datetime', nullable: 'YES', key: '', default: 'CURRENT_TIMESTAMP', comment: '创建时间' },
    ])
  }
  async function toggleDdl(){ if(ddlOpen.value){ ddlOpen.value=false; return } ddlText.value=await fetchDdl(sel.value); ddlOpen.value=true }
  async function loadRoutines(t){
    if(t===$t('序列')){ routineRows.value=[]; const c=cats.value.find(x=>x.label===$t('序列')); if(c) c.count=0; return }
    if(t!==$t('存储过程/函数')) return
    if(!real){ routineRows.value=[{name:'sp_recalc_order',comment:$t('存储过程'),rows:'—',data:'—',index:'—',autoInc:'—',engine:'PROCEDURE',charset:'utf8mb4',updated:'2026-12-01 08:00'},
      {name:'fn_user_level',comment:$t('函数'),rows:'—',data:'—',index:'—',autoInc:'—',engine:'FUNCTION',charset:'utf8mb4',updated:'2026-12-01 08:00'}]
      const c=cats.value.find(x=>x.label===$t('存储过程/函数')); if(c) c.count=routineRows.value.length; return }
    try{ const res=await dbExecute(rawOf(props.asset),
      "SELECT ROUTINE_NAME, ROUTINE_TYPE, DEFINER, CHARACTER_SET_CLIENT, CREATED, LAST_ALTERED, ROUTINE_COMMENT " +
      "FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = '"+String(db.value).replace(/'/g,"''")+"'")
      routineRows.value=(res?.[0]?.rows||[]).map(r=>({name:r[0],
        comment:r[6]||(r[1]==='PROCEDURE'?$t('存储过程'):$t('函数')),rows:'—',data:'—',index:'—',autoInc:'—',
        engine:r[1],charset:r[3]||'—',owner:r[2]||'—',
        created:fmtMetaTime(r[4]),updated:fmtMetaTime(r[5])}))
      const c=cats.value.find(x=>x.label===$t('存储过程/函数')); if(c) c.count=routineRows.value.length
    }catch(e){ routineRows.value=[]; toast($t('加载存储过程/函数失败：')+errText(e)) }
  }
  return { ddlOpen, ddlText, fetchDdl, toggleDdl, loadRoutines }
}
