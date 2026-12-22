// DbGenericView 实时信息/账号/索引、Mongo 校验器、设计器/传输入口、DDL/Mapping
// （原 DbGenericView.vue 内联拆出，逻辑逐字保留）。
import { ref, reactive, computed } from 'vue'
import { errText } from '../../utils/errors.js'
import { dbExecute, dbRealtimeInfo, dbUsers, dbIndexes, assetUpdate,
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
  // ---- 账号档案（SQLite/DuckDB 应用层）/ ES 索引管理 / REST 模板 ----
  async function manageAccountProfiles(){
    const asset=rawOf(props.asset); if(!asset?.id){ toast($t('模拟连接不能保存账号档案')); return }
    const extra=typeof asset.extra==='string'?JSON.parse(asset.extra||'{}'):(asset.extra||{})
    const current=extra.config?.accounts||[]
    const text=prompt($t('账号档案 JSON（[{name,role:readonly|admin,tables:{表:read|write|none}}]，空数组清空）'),JSON.stringify(current,null,2))
    if(text===null) return
    let accounts; try{ accounts=JSON.parse(text) }catch(e){ toast($t('JSON 解析失败：')+e.message); return }
    if(!Array.isArray(accounts)){ toast($t('账号档案必须是数组')); return }
    extra.config={...(extra.config||{}),accounts}
    try{ await assetUpdate({...asset,extra}); toast($t('账号档案已保存')); loadInfo('users') }
    catch(e){ toast($t('保存失败：')+errText(e)) }
  }
  async function esIndexAction(){
    const name=sel.value?.name; if(!name){ toast($t('请先选择索引')); return }
    const action=prompt($t('ES 索引操作：refresh / forcemerge / close / open / delete'), 'refresh')
    if(!action) return
    const map={refresh:`POST /${name}/_refresh`,forcemerge:`POST /${name}/_forcemerge?max_num_segments=1`,
      close:`POST /${name}/_close`,open:`POST /${name}/_open`,delete:`DELETE /${name}`}
    const stmt=map[action.trim().toLowerCase()]
    if(!stmt){ toast($t('未知操作：')+action); return }
    if(action.trim().toLowerCase()==='delete'&&!confirm($t('确定删除索引 {0}？不可恢复。',[name]))) return
    try{ await dbExecute(rawOf(props.asset),stmt); toast($t('索引操作完成：')+action); loadInfo(infoKey.value); connectReal() }
    catch(e){ toast($t('索引操作失败：')+errText(e)) }
  }
  const REST_TEMPLATES=[
    ['集群健康','GET /_cluster/health'],['节点列表','GET /_cat/nodes?v'],['索引列表','GET /_cat/indices?v'],
    ['查看映射','GET /{index}/_mapping'],['全文搜索','POST /{index}/_search\n{\n  "query": { "match_all": {} },\n  "size": 20\n}'],
    ['聚合统计','POST /{index}/_search\n{\n  "size": 0,\n  "aggs": { "by_field": { "terms": { "field": "field.keyword" } } }\n}'],
    ['批量写入','POST /_bulk\n{ "index": { "_index": "{index}" } }\n{ "title": "示例" }'],
    ['按查询更新','POST /{index}/_update_by_query\n{\n  "script": { "source": "ctx._source.field = params.v", "params": { "v": 1 } },\n  "query": { "match_all": {} }\n}'],
    ['重建索引','POST /_reindex\n{\n  "source": { "index": "{index}" },\n  "dest": { "index": "{index}_v2" }\n}'],
    ['任务列表','GET /_tasks?detailed=true'],
  ]
  async function copyRestTemplate(){
    const list=REST_TEMPLATES.map((t,i)=>(i+1)+'. '+t[0]).join('\n')
    const pick=prompt($t('选择 REST 模板编号，复制到剪贴板后粘贴到查询页执行：')+'\n'+list,'1')
    const tpl=REST_TEMPLATES[Number(pick)-1]; if(!tpl) return
    const text=tpl[1].replaceAll('{index}',sel.value?.name||'index_name')
    try{ await navigator.clipboard.writeText(text); toast($t('已复制模板：')+tpl[0]) }
    catch{ toast($t('复制失败，模板内容：')+text) }
  }
  return { manageAccountProfiles, esIndexAction, copyRestTemplate, infoSets, infoKey, infoTitle, openInfo, validator, validatorErr, validatorLoadErr, validatorSaving, saveValidator, openValidator, designer, designerMsg, transfer, showSync, transferSchema, openDesigner, openDesignerSel, onDesignerDone, openTransfer, onTransferDone, ddlOpen, ddlText, fetchDdl, toggleDdl }
}
