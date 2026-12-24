<template>
  <div class="code-editor-wrap">
    <div v-if="toolbar" class="ce-toolbar">
      <select v-model="lang" class="lm-input lang-sel" @change="rebuild">
        <option v-for="o in LANGUAGE_OPTIONS" :key="o.v" :value="o.v">{{ $t(o.label || '') }}</option>
      </select>
      <button class="lm-btn ghost" :title="$t('格式化')" @click="format"><v-icon size="15">mdi-format-align-left</v-icon>{{ $t('格式化') }}</button>
      <button class="lm-btn ghost" :title="$t('查找')" @click="find"><v-icon size="15">mdi-magnify</v-icon>{{ $t('查找') }}</button>
      <button class="lm-btn ghost" :title="wrap?$t('关闭自动换行'):$t('自动换行')" @click="toggleWrap">
        <v-icon size="15">mdi-wrap</v-icon>{{ wrap?$t('换行开'):$t('换行关') }}</button>
      <span class="spacer"></span>
      <span class="muted mono pos">Ln {{ cursor.line }}, Col {{ cursor.col }}</span>
      <span class="muted">{{ $t('{0} 行', [lineCount]) }}</span>
    </div>
    <div v-if="panel" class="ce-panel">
      <template v-if="panel==='goto'">
        <span class="muted">{{ $t('跳转到行') }}</span>
        <input ref="gotoRef" v-model.number="gotoLine" type="number" min="1" class="lm-input ce-panel-input" @keyup.enter="doGoto" @keyup.esc="panel=''">
        <button class="lm-btn sm-btn" @click="doGoto">{{ $t('跳转') }}</button>
      </template>
      <template v-else>
        <input ref="findRef" v-model="findText" class="lm-input ce-panel-input wide" :placeholder="$t('查找')" @keyup.enter="findNext" @keyup.esc="panel=''">
        <span class="muted">{{ findText ? (matchCount ? (matchIdx+1)+' / '+matchCount : $t('无匹配')) : '' }}</span>
        <button class="lm-icon-btn" :title="$t('上一个')" @click="findPrev"><v-icon size="15">mdi-chevron-up</v-icon></button>
        <button class="lm-icon-btn" :title="$t('下一个')" @click="findNext"><v-icon size="15">mdi-chevron-down</v-icon></button>
        <template v-if="panel==='replace' && !readonly">
          <input v-model="replaceText" class="lm-input ce-panel-input wide" :placeholder="$t('替换为')" @keyup.enter="replaceOne">
          <button class="lm-btn sm-btn" @click="replaceOne">{{ $t('替换') }}</button>
          <button class="lm-btn sm-btn" @click="replaceAll">{{ $t('全部替换') }}</button>
        </template>
      </template>
      <span class="spacer"></span>
      <button class="lm-icon-btn" :title="$t('关闭')" @click="panel=''"><v-icon size="15">mdi-close</v-icon></button>
    </div>
    <div class="code-editor-container" :class="{loading}">
      <span v-if="readonly" class="lm-tag readonly-badge">{{ $t('只读') }}</span>
      <div ref="host" class="ce-host"></div>
    </div>
  </div>
</template>
<script setup>
import { ref, onMounted, onBeforeUnmount, watch, nextTick } from 'vue'
import { EditorView, lineNumbers, highlightActiveLine, highlightActiveLineGutter, keymap, drawSelection } from '@codemirror/view'
import { EditorState } from '@codemirror/state'
import { defaultKeymap, history, historyKeymap, indentWithTab } from '@codemirror/commands'
import { syntaxHighlighting, HighlightStyle, StreamLanguage, bracketMatching, indentOnInput } from '@codemirror/language'
import { tags } from '@lezer/highlight'
import { LANGUAGE_OPTIONS, STREAM_LANGS, COMMENT_TOKENS, tokenizeLine } from '../../utils/editor-languages.js'
import { sql } from '@codemirror/lang-sql'
import { autocompletion } from '@codemirror/autocomplete'
import { indentUnit } from '@codemirror/language'
import { appSettings, settingBool, fontStack, onSettingsChange, loadAppSettings } from '../../api/app-settings.js'
import { javascript } from '@codemirror/lang-javascript'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  asset:{type:Object,default:null}, preview:Boolean,
  modelValue:{type:String,default:''}, language:{type:String,default:'sql'},
  readonly:Boolean, toolbar:{type:Boolean,default:true},
})
const emit = defineEmits(['update:modelValue','change','save'])
const SAMPLE = `-- 订单汇总查询
SELECT o.id, o.order_no, u.nickname,
       o.amount, o.status, o.created_at
FROM orders o
JOIN users u ON u.id = o.user_id
WHERE o.created_at >= '2026-12-01'
  AND o.status IN (1, 2, 3)
ORDER BY o.created_at DESC
LIMIT 100;`
const host = ref(null)
const lang = ref(props.language)
const wrap = ref(settingBool('general/编辑器/自动换行'))
const loading = ref(true)
const cursor = ref({line:1,col:1})
const lineCount = ref(1)
let view = null

// 高亮 token 对齐规范配色（前端UI规范自写高亮先例），浅/深走 --tok-* 变量
const lmHighlight = HighlightStyle.define([
  { tag: tags.keyword, color: 'var(--tok-keyword)' },
  { tag: [tags.string, tags.special(tags.string)], color: 'var(--tok-string)' },
  { tag: [tags.number, tags.bool, tags.null, tags.atom], color: 'var(--tok-number)' },
  { tag: tags.comment, color: 'var(--muted)', fontStyle: 'italic' },
  { tag: [tags.propertyName, tags.attributeName], color: 'var(--tok-property)' },
  { tag: [tags.typeName, tags.className, tags.namespace], color: 'var(--tok-type)' },
  { tag: [tags.definition(tags.variableName), tags.definition(tags.propertyName)], color: 'var(--tok-def)' },
  { tag: tags.function(tags.variableName), color: 'var(--tok-function)' },
  { tag: tags.standard(tags.variableName), color: 'var(--tok-type)' },
  { tag: tags.tagName, color: 'var(--tok-tag)' },
  { tag: [tags.operator, tags.punctuation, tags.bracket], color: 'var(--tok-operator)' },
  { tag: tags.heading, color: 'var(--tok-keyword)', fontWeight: '700' },
  { tag: tags.link, color: 'var(--primary)', textDecoration: 'underline' },
  { tag: tags.emphasis, fontStyle: 'italic' },
  { tag: tags.strong, fontWeight: '700' },
  { tag: tags.meta, color: 'var(--tok-meta)' },
  { tag: tags.invalid, color: 'var(--danger)', textDecoration: 'underline wavy' },
])
function streamLang(name){
  return StreamLanguage.define({
    name,
    startState: () => ({ inner: {}, queue: [] }),
    copyState: s => ({ inner: { ...s.inner }, queue: [...s.queue] }),
    token(stream, state){
      if (!state.queue.length){
        const line = stream.sol() ? stream.string : stream.string.slice(stream.pos)
        const r = tokenizeLine(name, line, state.inner)
        state.inner = r.state; state.queue = r.tokens.filter(t => t.text)
        if (!state.queue.length){ stream.skipToEnd(); return null }
      }
      const t = state.queue.shift()
      for (let i = 0; i < t.text.length && !stream.eol(); i++) stream.next()
      return t.type
    },
  })
}
function langExt(){
  if (lang.value==='sql') return sql()
  if (lang.value==='typescript') return javascript({ typescript: true, jsx: true })
  if (lang.value==='javascript') return javascript({ jsx: true })
  if (lang.value==='json') return javascript()
  if (STREAM_LANGS.includes(lang.value)) return streamLang(lang.value)
  return []
}
function tabExt(){
  const t=appSettings['general/编辑器/Tab 键']
  if(t==='2-spaces') return [indentUnit.of('  '),EditorState.tabSize.of(2)]
  if(t==='4-spaces') return [indentUnit.of('    '),EditorState.tabSize.of(4)]
  return [indentUnit.of('\t'),EditorState.tabSize.of(4)]
}
function makeState(doc){
  return EditorState.create({ doc, extensions:[
    lineNumbers(), highlightActiveLineGutter(), highlightActiveLine(), drawSelection(),
    history(), bracketMatching(), indentOnInput(),
    keymap.of([...defaultKeymap, ...historyKeymap, indentWithTab]),
    syntaxHighlighting(lmHighlight),
    langExt(),
    ...(lang.value==='sql' && settingBool('database/查询/自动补全') ? [autocompletion()] : []),
    ...tabExt(),
    EditorState.readOnly.of(props.readonly),
    ...(wrap.value?[EditorView.lineWrapping]:[]),
    EditorView.updateListener.of(u=>{
      if (u.docChanged){ emit('update:modelValue', u.state.doc.toString()); emit('change', u.state.doc.toString()) }
      const head = u.state.selection.main.head
      const line = u.state.doc.lineAt(head)
      cursor.value = { line:line.number, col:head-line.from+1 }
      lineCount.value = u.state.doc.lines
    }),
    EditorView.theme({
      '&':{height:'100%',fontSize:appSettings['general/编辑器/编辑器字号']||'14px',backgroundColor:'var(--editor)',color:'var(--text)'},
      '.cm-content':{fontFamily:fontStack(appSettings['general/编辑器/编辑器字体']),caretColor:'var(--primary)',padding:'8px 0'},
      '.cm-gutters':{backgroundColor:'var(--editor)',color:'var(--muted)',borderRight:'1px solid var(--border-soft)'},
      '.cm-activeLine':{backgroundColor:'var(--hover)'},
      '.cm-activeLineGutter':{backgroundColor:'var(--hover)'},
      '&.cm-focused':{outline:'none'},
      '.cm-selectionBackground':{backgroundColor:'rgba(98,151,224,.35) !important'},
    }),
  ]})
}
function rebuild(){ if(view) view.setState(makeState(view.state.doc.toString())) }
function toggleWrap(){ wrap.value=!wrap.value; rebuild() }
function format(){
  if(!view) return
  let text = view.state.doc.toString()
  if (lang.value==='json'){ try{ text = JSON.stringify(JSON.parse(text),null,2) }catch{} }
  else if (lang.value==='css'){
    let depth = 0
    text = text.split('\n').map(l => l.trim()).filter(Boolean).map(l => {
      if (l.startsWith('}')) depth = Math.max(0, depth - 1)
      const out = '  '.repeat(depth) + l
      if (l.endsWith('{')) depth++
      return out
    }).join('\n')
  }
  else if (lang.value==='sql'){
    text = text.replace(/\b(select|from|where|join|left join|right join|inner join|group by|order by|limit|having|union all|insert into|values|update|set|delete from)\b/gi,
      (m)=>'\n'+m.toUpperCase()).replace(/^\n+/,'').replace(/\n{2,}/g,'\n')
  }
  view.dispatch({ changes:{from:0,to:view.state.doc.length,insert:text} })
}
const panel = ref(''); const findText = ref(''); const replaceText = ref('')
const findRef = ref(null); const gotoRef = ref(null); const gotoLine = ref(1)
const matchCount = ref(0); const matchIdx = ref(0)
function matches(){
  if(!view || !findText.value) return []
  const text = view.state.doc.toString(); const out = []; let i = 0
  while((i = text.indexOf(findText.value, i)) >= 0){ out.push(i); i += Math.max(1, findText.value.length) }
  return out
}
function selectMatch(list, idx){
  if(!list.length){ matchCount.value = 0; return }
  matchCount.value = list.length; matchIdx.value = ((idx % list.length) + list.length) % list.length
  const from = list[matchIdx.value]
  view.dispatch({ selection:{anchor:from, head:from+findText.value.length}, scrollIntoView:true })
}
function openPanel(kind){
  panel.value = kind
  if(kind !== 'goto' && view){
    const sel = view.state.sliceDoc(view.state.selection.main.from, view.state.selection.main.to)
    if(sel && !sel.includes('\n')) findText.value = sel
    matchCount.value = matches().length
  }
  nextTick(()=>{ (kind==='goto' ? gotoRef.value : findRef.value)?.focus(); findRef.value?.select?.() })
}
function find(){ openPanel('find') }
function findNext(){ const l = matches(); const cur = view?.state.selection.main.from ?? -1
  const nxt = l.findIndex(m => m > cur); selectMatch(l, nxt >= 0 ? nxt : 0) }
function findPrev(){ const l = matches(); const cur = view?.state.selection.main.from ?? 0
  const prev = [...l].reverse().find(m => m < cur); selectMatch(l, prev !== undefined ? l.indexOf(prev) : l.length - 1) }
function replaceOne(){
  if(!view || props.readonly || !findText.value) return
  const { from, to } = view.state.selection.main
  if(view.state.sliceDoc(from, to) !== findText.value){ findNext(); return }
  view.dispatch({ changes:{from, to, insert:replaceText.value}, selection:{anchor:from+replaceText.value.length} })
  matchCount.value = matches().length
}
function replaceAll(){
  if(!view || props.readonly || !findText.value) return
  const text = view.state.doc.toString()
  const next = text.split(findText.value).join(replaceText.value)
  if(next !== text) view.dispatch({ changes:{from:0, to:view.state.doc.length, insert:next} })
  matchCount.value = 0
}
function doGoto(){
  if(!view) return
  const n = Math.max(1, Math.min(view.state.doc.lines, Math.floor(gotoLine.value) || 1))
  const line = view.state.doc.line(n)
  view.dispatch({ selection:{anchor:line.from}, scrollIntoView:true })
  panel.value = ''; view.focus()
}
function commentLine(){
  if(!view || props.readonly) return
  const token = COMMENT_TOKENS[lang.value] || '// '
  const { from, to } = view.state.selection.main
  const startLine = view.state.doc.lineAt(from).number
  const endLine = view.state.doc.lineAt(Math.max(from, to - 1)).number
  const lines = []
  for(let n = startLine; n <= endLine; n++) lines.push(view.state.doc.line(n))
  const allCommented = lines.every(l => l.text.trimStart().startsWith(token.trim()))
  const changes = lines.map(l => {
    if(allCommented){
      const idx = l.text.indexOf(token.trim())
      const len = l.text.startsWith(token, idx) ? token.length : token.trim().length
      return { from: l.from + idx, to: l.from + idx + len, insert: '' }
    }
    const indent = l.text.match(/^\s*/)[0].length
    return { from: l.from + indent, insert: token }
  })
  view.dispatch({ changes })
}
function onEditorHotkey(e){
  if(!view || props.readonly) return
  if(!host.value?.contains(document.activeElement) && panel.value === '') return
  switch(e.detail){
    case 'save': emit('save'); break
    case 'find': openPanel('find'); break
    case 'replace': openPanel('replace'); break
    case 'formatDoc': format(); break
    case 'commentLine': commentLine(); break
    case 'gotoLine': gotoLine.value = cursor.value.line; openPanel('goto'); break
  }
}
watch(()=>props.modelValue, v=>{
  if(!view) return
  const cur = view.state.doc.toString(), next = v || ''
  if (cur === next) return
  let from = 0
  while (from < cur.length && from < next.length && cur[from] === next[from]) from++
  let toCur = cur.length, toNext = next.length
  while (toCur > from && toNext > from && cur[toCur - 1] === next[toNext - 1]){ toCur--; toNext-- }
  view.dispatch({ changes:{ from, to: toCur, insert: next.slice(from, toNext) } })
})
watch(()=>props.language, v=>{ if (v && v !== lang.value){ lang.value = v; rebuild() } })
let offSettings=null
onMounted(async ()=>{
  await loadAppSettings(); wrap.value=settingBool('general/编辑器/自动换行')
  offSettings=onSettingsChange(()=>{ wrap.value=settingBool('general/编辑器/自动换行'); rebuild() })
  addEventListener('lmdesk:hotkey', onEditorHotkey)
  view = new EditorView({ state:makeState(props.modelValue || (props.preview?SAMPLE:'')), parent:host.value })
  lineCount.value = view.state.doc.lines
  setTimeout(()=>loading.value=false, 450)
})
onBeforeUnmount(()=>{ offSettings?.(); removeEventListener('lmdesk:hotkey', onEditorHotkey); view?.destroy() })
defineExpose({ getSelection:()=>view?view.state.sliceDoc(view.state.selection.main.from,view.state.selection.main.to):'', getCursor:()=>view?view.state.selection.main.head:0, getValue:()=>view?.state.doc.toString()||'', focus:()=>view?.focus(), openFind:()=>openPanel('find'), openReplace:()=>openPanel('replace'), format })
</script>
<style scoped>
.code-editor-wrap{display:flex;flex-direction:column;height:100%;min-height:220px}
.ce-panel{display:flex;align-items:center;gap:6px;height:35px;padding:0 8px;border:1px solid var(--border-soft);border-bottom:none;background:var(--surface);font-size:12px}
.ce-panel-input{width:90px;height:26px}.ce-panel-input.wide{width:170px}
.ce-toolbar{display:flex;align-items:center;gap:6px;height:35px;padding:0 8px;border:1px solid var(--border-soft);border-bottom:none;border-radius:4px 4px 0 0;background:var(--surface)}
.lang-sel{width:118px;height:27px}
.spacer{flex:1}
.pos{font-size:12px}
.code-editor-container{flex:1;min-height:0;border:1px solid var(--border-soft);border-radius:0;background:var(--editor);position:relative;overflow:hidden}
.ce-host{height:100%}
.ce-host :deep(.cm-editor){height:100%}
.ce-host :deep(.cm-scroller){overflow:auto;font-family:var(--mono)}
.ce-host :deep(.cm-editor)::after{content:"";position:absolute;left:0;bottom:0;width:100%;height:2px;background:var(--input-focus);transform:translateX(-100%);transition:transform .2s linear;pointer-events:none;z-index:3}
.ce-host :deep(.cm-editor.cm-focused)::after{transform:translateX(0)}
.readonly-badge{position:absolute;z-index:2;right:10px;top:10px;opacity:.9}
.code-editor-container.loading .ce-host :deep(.cm-editor)::after{
  content:"";position:absolute;top:0;left:0;width:100%;height:2px;background:var(--primary);
  animation:ce-loading 1s ease-out infinite;background:var(--input-focus)}
@keyframes ce-loading{0%{transform:scaleX(.25) translateX(-400%)}15%{transform:scaleX(.25) translateX(-400%)}to{transform:scaleX(.5) translateX(150%)}}
</style>
