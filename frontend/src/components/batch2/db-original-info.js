// DbOriginalView 实时信息/账号/索引、Mongo 校验器、设计器/传输入口、DDL/Mapping
// （原 DbOriginalView.vue 内联拆出，逻辑逐字保留）。
import { ref, reactive, computed } from 'vue'
import { errText } from '../../utils/errors.js'
import { dbExecute, dbRealtimeInfo, dbUsers, dbIndexes,
  mongoGetValidator, mongoSetValidator } from '../../api/tauri.js'
import { rawOf, quoteIdent } from '../../api/real.js'
import { t as $t } from '../../locales/index.js'

export function useDbInfo({ props, cfg, type, real, db, schema, sel, mode, toast, loadColumnsFor, refresh, qualName, connectReal }) {
  const infoSets=ref({}), infoKey=ref('realtime'), infoTitle=ref($t('实时信息'))
  async function loadInfo(key){
    if(!real) return
    if(key==='indexes'&&!sel.value){ infoSets.value={...infoSets.value,indexes:{loading:false,err:$t('请先选择')+cfg.objLabel,sets:[]}}; return }
    infoSets.value={...infoSets.value,[key]:{...(infoSets.value[key]||{}),loading:true,err:''}}
    try{
      const res=key==='realtime'?await dbRealtimeInfo(rawOf(props.asset))
        :key==='users'?await dbUsers(rawOf(props.asset))
        :await dbIndexes(rawOf(props.asset),cfg.queryKind?db.value:(schema.value||db.value||null),sel.value?.name||null)
      infoSets.value={...infoSets.value,[key]:{loading:false,err:'',sets:Array.isArray(res)?res:[res]}}
    }catch(e){ infoSets.value={...infoSets.value,[key]:{loading:false,err:errText(e),sets:[]}} }
  }
  function openInfo(key,title){ infoKey.value=key; infoTitle.value=title; mode.value='info'; loadInfo(key) }
  const validator=reactive({level:'strict',action:'error',
    json:JSON.stringify({$jsonSchema:{bsonType:'object',required:['name','price']}},null,2)})
  const validatorErr=computed(()=>{ try{ JSON.parse(validator.json); return '' }catch(e){ return $t('JSON 解析失败：')+e.message } })
  const validatorLoadErr=ref(''), validatorSaving=ref(false)
  async function loadValidator(){
    if(!real||!sel.value) return
    validatorLoadErr.value=''
    try{ const r=await mongoGetValidator(rawOf(props.asset),db.value,sel.value.name)
      validator.level=r?.validation_level||'strict'; validator.action=r?.validation_action||'error'
      validator.json=JSON.stringify(r?.validator??{},null,2)
    }catch(e){ validatorLoadErr.value=errText(e) }
  }
  async function saveValidator(){
    if(validatorErr.value) return
    if(!real){ toast($t('校验器已保存（模拟）')); return }
    validatorSaving.value=true
    try{ await mongoSetValidator(rawOf(props.asset),db.value,sel.value.name,JSON.parse(validator.json),validator.level,validator.action)
      toast($t('校验器已保存（collMod）'))
    }catch(e){ toast($t('保存失败：')+errText(e)) }finally{ validatorSaving.value=false }
  }
  function openValidator(){ mode.value='validator'; loadValidator() }
  // ---- 设计器 / 传输 / 同步 ----
  const designer=ref(null), designerMsg=ref(''), transfer=ref(null), showSync=ref(false)
  const transferSchema=computed(()=>cfg.queryKind?db.value:(schema.value||db.value||''))
  function openDesigner(row){
    if(cfg.queryKind){ toast(cfg.objLabel+$t('结构请在查询页用创建语句调整')); return }
    designerMsg.value=''
    designer.value={table:row?row.name:'',schema:row?.schema&&row.schema!=='—'?row.schema:(schema.value||db.value||'')}
  }
  function openDesignerSel(){ if(!sel.value){ designerMsg.value=$t('请先选择')+cfg.objLabel+$t('再设计'); return } loadColumnsFor(sel.value); openDesigner(sel.value) }
  function onDesignerDone(){ designer.value=null; refresh() }
  function openTransfer(mode2,kind){ transfer.value={mode:mode2,kind} }
  function onTransferDone(){ if(real) connectReal() }
  // ---- DDL / Mapping ----
  const ddlOpen=ref(false), ddlText=ref('')
  async function fetchDdl(row){
    const name=row?.name||sel.value?.name; if(!name) return $t('-- 请先选择')+cfg.objLabel
    if(real){
      try{
        if(cfg.queryKind==='es'){ const res=await dbIndexes(rawOf(props.asset),null,name); return JSON.stringify(res,null,2) }
        if(cfg.queryKind==='mongo'){ const v=await mongoGetValidator(rawOf(props.asset),db.value,name)
          return JSON.stringify({collection:name,validator:v},null,2) }
        if(['Doris','StarRocks','ClickHouse','TDengine'].includes(type)){
          const res=await dbExecute(rawOf(props.asset),'SHOW CREATE TABLE '+quoteIdent(db.value)+'.'+quoteIdent(name))
          return res?.[0]?.rows?.[0]?.[1]||JSON.stringify(res,null,2) }
        const res=await dbExecute(rawOf(props.asset),
          "SELECT column_name, data_type FROM information_schema.columns WHERE table_name='"+String(name).replace(/'/g,"''")+"' ORDER BY ordinal_position")
        const cols=(res?.[0]?.rows||[]).map(r=>'  '+quoteIdent(r[0])+' '+r[1]).join(',\n')
        return 'CREATE TABLE '+qualName()+' (\n'+cols+'\n)'
      }catch(e){ return $t('-- 获取 ')+cfg.ddlLabel+$t(' 失败：')+errText(e) }
    }
    if(cfg.queryKind==='es') return JSON.stringify({[name]:{mappings:{properties:{title:{type:'text'},price:{type:'scaled_float'},created_at:{type:'date'}}}}},null,2)
    if(cfg.queryKind==='mongo') return JSON.stringify({collection:name,validator:JSON.parse(validator.json)},null,2)
    return 'CREATE TABLE '+quoteIdent(name)+' (\n  "id" bigint NOT NULL,\n  "name" varchar(64),\n  PRIMARY KEY ("id")\n)'
  }
  async function toggleDdl(){ if(ddlOpen.value){ ddlOpen.value=false; return } ddlText.value=await fetchDdl(sel.value); ddlOpen.value=true }
  return { infoSets, infoKey, infoTitle, openInfo, validator, validatorErr, validatorLoadErr, validatorSaving, saveValidator, openValidator, designer, designerMsg, transfer, showSync, transferSchema, openDesigner, openDesignerSel, onDesignerDone, openTransfer, onTransferDone, ddlOpen, ddlText, fetchDdl, toggleDdl }
}
