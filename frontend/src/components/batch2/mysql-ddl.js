// MysqlView DDL 查看与存储过程/函数列表（原 MysqlView.vue 内联拆出，逻辑逐字保留）。
import { ref } from 'vue'
import { dbExecute } from '../../api/tauri.js'
import { rawOf, quoteIdent } from '../../api/real.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'

export function useMysqlDdl({ props, real, db, sel, routineRows, cats, toast }) {
  const ddlOpen=ref(false), ddlText=ref('')
  async function fetchDdl(row){
    const name=row?.name||sel.value?.name; if(!name) return $t('-- 请先选择一张表')
    if(real){ try{ const res=await dbExecute(rawOf(props.asset),'SHOW CREATE TABLE '+quoteIdent(db.value)+'.'+quoteIdent(name))
      return res?.[0]?.rows?.[0]?.[1]||JSON.stringify(res) }catch(e){ return '-- 获取 DDL 失败：'+errText(e) } }
    if(name==='users') return 'CREATE TABLE `users` (\n  `id` bigint NOT NULL AUTO_INCREMENT,\n  `name` varchar(64) DEFAULT NULL,\n  `email` varchar(128) DEFAULT NULL,\n  `age` int DEFAULT NULL,\n  `created_at` datetime DEFAULT NULL,\n  PRIMARY KEY (`id`)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4'
    return 'CREATE TABLE `'+name+'` (\n  `id` bigint NOT NULL AUTO_INCREMENT,\n  PRIMARY KEY (`id`)\n) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4'
  }
  async function toggleDdl(){ if(ddlOpen.value){ ddlOpen.value=false; return } ddlText.value=await fetchDdl(sel.value); ddlOpen.value=true }
  async function loadRoutines(t){
    if(t===$t('序列')){ routineRows.value=[]; const c=cats.value.find(x=>x.label===$t('序列')); if(c) c.count=0; return }
    if(t!==$t('存储过程/函数')) return
    if(!real){ routineRows.value=[{name:'sp_recalc_order',comment:$t('存储过程'),rows:'—',data:'—',index:'—',autoInc:'—',engine:'PROCEDURE',charset:'utf8mb4',updated:'2026-12-01 08:00'},
      {name:'fn_user_level',comment:$t('函数'),rows:'—',data:'—',index:'—',autoInc:'—',engine:'FUNCTION',charset:'utf8mb4',updated:'2026-12-01 08:00'}]
      const c=cats.value.find(x=>x.label===$t('存储过程/函数')); if(c) c.count=routineRows.value.length; return }
    try{ const res=await dbExecute(rawOf(props.asset),
      "SELECT ROUTINE_NAME, ROUTINE_TYPE FROM information_schema.ROUTINES WHERE ROUTINE_SCHEMA = '"+String(db.value).replace(/'/g,"''")+"'")
      routineRows.value=(res?.[0]?.rows||[]).map(r=>({name:r[0],comment:r[1]==='PROCEDURE'?$t('存储过程'):$t('函数'),rows:'—',data:'—',index:'—',autoInc:'—',engine:r[1],charset:'—',updated:'—'}))
      const c=cats.value.find(x=>x.label===$t('存储过程/函数')); if(c) c.count=routineRows.value.length
    }catch(e){ routineRows.value=[]; toast($t('加载存储过程/函数失败：')+errText(e)) }
  }
  return { ddlOpen, ddlText, fetchDdl, toggleDdl, loadRoutines }
}
