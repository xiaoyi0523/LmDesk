#!/usr/bin/env node
// LmDesk 前端 i18n 抽取：把硬编码中文文案改成 vue-i18n $t('中文源串') 调用，
// 中文源串即 key（zh-CN 包恒等、en-US 包翻译）。逻辑比较与标签定义一致包裹；
// 持久化枚举值/设置键/后端协议串/提示词/用户数据不包裹（见 EXCLUDE 规则），
// 但其中会在界面显示的仍收集进语言包，供显示处 $t(变量) 翻译。
// 用法: node scripts/i18n-extract.mjs [--apply]   默认 dry-run 只出报告
import fs from 'node:fs'
import path from 'node:path'
import { parse as babelParse } from '@babel/parser'
import { parse as sfcParse } from '@vue/compiler-sfc'

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..')
const APPLY = process.argv.includes('--apply')
const HAN = /[\u4e00-\u9fff]/
const SETTING_KEY = /^[a-z][a-z0-9-]*(\/[^/]+)+$/
const NEVER_WRAP = new Set(['未分组', '未命名会话', '新对话', '简体中文', '繁體中文', '日本語',
  '[会话已结束]', '[进程已完成]', '无限制', '简体中文 (当前)'])
// 仅在比较/匹配上下文不包裹（对方是持久化原始值）；作标签定义时照常包裹
const COMPARE_ONLY = new Set(['询问', '逐行发送', '直接粘贴', '2 个空格', '4 个空格', 'Tab 字符',
  '锁屏密码', 'UI 字体', '全部', '名称', '大小', '修改时间', '权限', '类型', '用户组', '关闭',
  '密码', '无认证', '不校验', '内存', '指定 Socket 路径', '稳定通道', '测试通道'])
const RAW_OTHER = /(appSettings|getAppSetting|localStorage|findRow|row\.name|form\.|\bpolicy\b|\bcharset\b)/
const KEY_ARG_CALLS = new Set(['settingBool', 'getAppSetting', 'settingGet', 'settingSet', 'invoke',
  'readSetting', 'getSetting', 'addEventListener', 'querySelector', 'querySelectorAll', 'closest', 'matches'])
const NO_WRAP_PROPS = new Set(['value', 'v', 'key', 'id', 'system_prompt', 'command', 'cmd', 'sql',
  'stmt', 'path', 'url', 'template', 'env', 'scene', 'status', 'state', 'kind', 'action'])
const SQL_CODE = /^\s*(--|SELECT\b|INSERT INTO|CREATE TABLE|CREATE USER|CREATE LOGIN|UPDATE\s+\w+\s+SET|DELETE FROM|DROP TABLE|ALTER TABLE|GRANT\b|PRAGMA|ATTACH|VACUUM\b)/i

const keys = new Map() // key -> {count, files:Set}
const excluded = []    // {file,line,str,reason,collect}
const reports = []     // 需人工看的
let wrappedCount = 0

function collect(key, file) {
  if (!HAN.test(key)) return
  if (!keys.has(key)) keys.set(key, { count: 0, files: new Set() })
  const e = keys.get(key); e.count++; e.files.add(file)
}
const quote = (s) => "'" + s.replace(/\\/g, '\\\\').replace(/'/g, "\\'").replace(/\n/g, '\\n').replace(/\r/g, '\\r') + "'"
const lineOf = (src, off) => src.slice(0, off).split('\n').length

// ---------- JS 表达式/脚本变换 ----------
// 返回 edits（相对 code 起点）并登记 keys/excluded。ctx: {file, baseLineSrc, baseOff, enumSet, isSetting, isAce}
function transformJs(code, ctx) {
  let ast
  try {
    ast = babelParse(code, { sourceType: 'module', plugins: ['jsx'], ranges: false })
  } catch {
    try { ast = babelParse('(' + code + ')', { sourceType: 'module' }); ast.__wrapped = true }
    catch (e) { reports.push({ file: ctx.file, kind: 'parse-fail', detail: code.slice(0, 120) }); return [] }
  }
  const off = ast.__wrapped ? -1 : 0
  const edits = []
  const push = (start, end, text) => edits.push({ start: start + off, end: end + off, text })

  // 预扫描：options 子树里的枚举值（本文件）
  const enumSet = new Set(ctx.enumSet || [])
  ;(function prescan(node, inOptions) {
    if (!node || typeof node !== 'object') return
    if (Array.isArray(node)) return node.forEach(n => prescan(n, inOptions))
    const now = inOptions || (node.type === 'ObjectProperty' && !node.computed &&
      (node.key.name === 'options' || node.key.value === 'options'))
    if (now && node.type === 'StringLiteral' && HAN.test(node.value)) enumSet.add(node.value)
    for (const k in node) if (k !== 'loc') prescan(node[k], now)
  })(ast.program, false)

  function decide(node, str, parents) {
    // 返回 {wrap:boolean, collect:boolean, reason}
    const p = parents[parents.length - 1]
    const gp = parents[parents.length - 2]
    const no = (reason, collect = true) => ({ wrap: false, collect, reason })
    if (NEVER_WRAP.has(str)) return no('never-wrap(协议/语言名/持久化标题)')
    if (ctx.file.endsWith('src/App.vue') && ['舒适', '宽松', '紧凑'].includes(str) &&
        parents.some(a => a.type === 'VariableDeclarator')) return no('density-persisted-value')
    if (p && p.type === 'ObjectProperty' && (p.key.name === 'serial')) return no('kind-type-label')
    if (ctx.file.endsWith('api/ai.js') && p && p.type === 'ArrayExpression' &&
        p.elements[0] && p.elements[0].type === 'RegExpLiteral') return no('danger-rule-key')
    if (ctx.file.endsWith('api/ai.js') && str === '图片消息') return no('session-title-default')
    if (SETTING_KEY.test(str) || str.startsWith('setting:')) return no('setting-key', false)
    if (SQL_CODE.test(str) && str.length > 12) return no('sql/code-string', false)
    if (!p) return { wrap: true, collect: true }
    // import/export 源、对象键、成员键
    if (p.type === 'ImportDeclaration' || p.type === 'ExportAllDeclaration' || p.type === 'ExportNamedDeclaration')
      return no('module-source', false)
    if ((p.type === 'ObjectProperty' || p.type === 'ObjectMethod' || p.type === 'ClassProperty') && p.key === node && !p.computed)
      return no('object-key')
    if (p.type === 'MemberExpression' && p.property === node && p.computed) return no('member-key', false)
    if (p.type === 'ImportSpecifier' || p.type === 'ExportSpecifier') return no('specifier', false)
    // 已在 t()/$t() 内
    if (p.type === 'CallExpression' && p.arguments[0] === node &&
        p.callee.type === 'Identifier' && (p.callee.name === 't' || p.callee.name === '$t'))
      return no('already-i18n')
    // 调用上下文
    if (p.type === 'CallExpression' || p.type === 'NewExpression') {
      const callee = p.callee
      const cname = callee.type === 'Identifier' ? callee.name
        : callee.type === 'MemberExpression' ? (callee.property.name || callee.property.value) : ''
      const idx = p.arguments.indexOf(node)
      if (callee.type === 'MemberExpression' && callee.object.name === 'console') return no('console', false)
      if (callee.type === 'MemberExpression' && /^(localStorage|sessionStorage)$/.test(callee.object.name || '') && idx === 0)
        return no('storage-key', false)
      if (KEY_ARG_CALLS.has(cname) && idx === 0) return no('key-arg:' + cname, false)
      if (cname === 'setAppSetting' && idx <= 1) return no('setAppSetting-' + (idx ? 'value' : 'key'), idx === 1)
      if (cname === 'setSetting' && idx === 0) return no('key-arg:setSetting', false)
      if (cname === 'findRow' && idx === 1) return no('findRow-name')
      if (['includes', 'startsWith', 'endsWith', 'indexOf'].includes(cname)) return no('match-arg:' + cname)
      if (['replace', 'replaceAll'].includes(cname) && idx === 0) return no('replace-pattern', false)
      if (cname === 'RegExp') return no('regexp', false)
      if (ctx.isSetting && ['SEL', 'S', 'BTN', 'INP', 'NUM'].includes(cname)) {
        const tipIdx = cname === 'SEL' ? 3 : 2
        if (idx !== tipIdx) return no('setting-row-def')
      }
      if (ctx.isAce && cname === 'F' && idx === 0) return no('field-key', false)
      if (cname === 'emit' && idx === 0) return no('emit-name', false)
    }
    // options 子树 / 枚举值（标签位置除外）
    // Setting.vue SEL(name, value, options, tip)：options 数组是持久化枚举值，显示层 $t 翻译，不能包裹
    const inSelOptions = ctx.isSetting && parents.some(a => a.type === 'CallExpression' &&
      a.callee.type === 'Identifier' && a.callee.name === 'SEL' &&
      a.arguments[2] && node.start >= a.arguments[2].start && node.end <= a.arguments[2].end)
    if (inSelOptions) return no('setting-sel-options')
    const inOptions = parents.some(a => a.type === 'ObjectProperty' && !a.computed &&
      (a.key.name === 'options' || a.key.value === 'options'))
    const labelPos = p.type === 'ObjectProperty' && !p.computed &&
      ['label', 'title', 'name', 'hint', 'tip', 'placeholder', 'ph', 'desc', 'text', 'btn'].includes(p.key.name || p.key.value)
    if (inOptions && !labelPos) return no('options-enum')
    if (enumSet.has(str) && !labelPos && !(ctx.isAce && p.type === 'CallExpression' && p.callee.name === 'F'))
      return no('file-enum-value')
    // 对象属性值
    if (p.type === 'ObjectProperty' && p.value === node && !p.computed) {
      const k = p.key.name || p.key.value
      if (NO_WRAP_PROPS.has(k)) return no('prop:' + k, k === 'value' || k === 'v')
      if (ctx.isSetting && ['name', 'title', 'btn'].includes(k)) return no('setting-def-prop')
      if (ctx.file.endsWith('api/ai.js') && k === 'name') return no('preset-name')
    }
    // 比较
    if (p.type === 'BinaryExpression' && ['===', '!==', '==', '!='].includes(p.operator)) {
      const other = p.left === node ? p.right : p.left
      const otherSrc = code.slice(other.start, other.end)
      if (COMPARE_ONLY.has(str)) return no('compare-enum')
      if (RAW_OTHER.test(otherSrc)) return no('compare-raw-other:' + otherSrc.slice(0, 40))
    }
    if (p.type === 'SwitchCase' && p.test === node) return no('switch-case')
    // 赋值
    if (p.type === 'AssignmentExpression' && p.right === node && p.left.type === 'MemberExpression') {
      const prop = p.left.property.name || p.left.property.value
      if (ctx.isSetting && prop === 'value' && /^(row|a|s)$/.test(p.left.object.name || '')) return no('setting-value-assign')
      if (['group', 'env'].includes(prop)) return no('assign:' + prop)
    }
    return { wrap: true, collect: true }
  }

  function visit(node, parents) {
    if (!node || typeof node !== 'object') return
    if (Array.isArray(node)) return node.forEach(n => visit(n, parents))
    if (node.type === 'StringLiteral' && HAN.test(node.value)) {
      const d = decide(node, node.value, parents)
      if (d.collect) collect(node.value, ctx.file)
      if (d.wrap) { push(node.start, node.end, `$t(${quote(node.value)})`); wrappedCount++
        const p = parents[parents.length - 1]
        if (p && p.type === 'BinaryExpression') reports.push({ file: ctx.file, kind: 'wrapped-compare', detail: code.slice(p.start, p.end).slice(0, 100) })
        if (p && p.type === 'ObjectProperty' && ['status','state','kind','mode','level','format','category','role','env','group'].includes(p.key.name || p.key.value))
          reports.push({ file: ctx.file, kind: 'wrapped-prop:' + (p.key.name || p.key.value), detail: node.value }) }
      else excluded.push({ file: ctx.file, line: lineOf(ctx.src, ctx.baseOff + node.start + off), str: node.value, reason: d.reason, collect: d.collect })
      return
    }
    if (node.type === 'TemplateLiteral' && node.quasis.some(q => HAN.test(q.value.cooked))) {
      const joined = node.quasis.map(q => q.value.cooked).join('')
      const p = parents[parents.length - 1]
      const d = decide(node, joined, parents)
      // 模板字面量额外排除：设置键拼接、SQL
      if (d.wrap && (joined.includes('setting:') || SETTING_KEY.test(joined.trim()))) d.wrap = false, d.reason = 'setting-key-template', d.collect = false
      if (p && p.type === 'TaggedTemplateExpression') { d.wrap = false; d.reason = 'tagged-template'; d.collect = false }
      if (!d.wrap) {
        if (d.collect) collect(joined, ctx.file)
        excluded.push({ file: ctx.file, line: lineOf(ctx.src, ctx.baseOff + node.start + off), str: joined.slice(0, 80), reason: d.reason, collect: d.collect })
        // 仍处理插值内部
        node.expressions.forEach(e => visit(e, [...parents, node]))
        return
      }
      // 先收集插值内部 edits，再拼替换文本
      const before = edits.length
      node.expressions.forEach(e => visit(e, [...parents, node]))
      const inner = edits.splice(before)
      const applyInner = (s, e) => {
        let txt = code.slice(s, e)
        inner.filter(x => x.start - off >= s && x.end - off <= e)
          .sort((a, b) => b.start - a.start)
          .forEach(x => { txt = txt.slice(0, x.start - off - s) + x.text + txt.slice(x.end - off - s) })
        return txt
      }
      let key = ''
      node.quasis.forEach((q, i) => { key += q.value.cooked; if (i < node.expressions.length) key += `{${i}}` })
      collect(key, ctx.file); wrappedCount++
      const args = node.expressions.map(e => applyInner(e.start, e.end)).join(', ')
      push(node.start, node.end, args ? `$t(${quote(key)}, [${args}])` : `$t(${quote(key)})`)
      return
    }
    // 现有 t( 改名为 $t(
    if (node.type === 'CallExpression' && node.callee.type === 'Identifier' && node.callee.name === 't' &&
        node.arguments[0] && (node.arguments[0].type === 'StringLiteral' || node.arguments[0].type === 'Identifier' ||
        node.arguments[0].type === 'MemberExpression' || node.arguments[0].type === 'ConditionalExpression')) {
      // 仅当该文件原本从 i18n 导入 t（ctx.hasOldT）时改名，避免误伤局部 t 函数
      if (ctx.hasOldT) push(node.callee.start, node.callee.end, '$t')
    }
    for (const k in node) {
      if (k === 'loc' || k === 'start' || k === 'end') continue
      visit(node[k], [...parents, node])
    }
  }
  visit(ast.program, [])
  return edits
}

function applyEdits(src, edits) {
  const sorted = [...edits].sort((a, b) => b.start - a.start)
  let out = src, lastStart = Infinity
  for (const e of sorted) {
    if (e.end > lastStart) { reports.push({ kind: 'edit-overlap', detail: JSON.stringify(e).slice(0, 120) }); continue }
    out = out.slice(0, e.start) + e.text + out.slice(e.end)
    lastStart = e.start
  }
  return out
}

// ---------- Vue 模板变换 ----------
const ATTR_WRAP = new Set(['title', 'placeholder', 'aria-label', 'alt', 'label', 'hint', 'empty-text', 'text', 'desc', 'tip'])
function transformTemplate(ast, src, ctx, edits) {
  const norm = (s) => s.replace(/\s+/g, ' ')
  function exprEdits(exp, isAttr) {
    if (!exp || !HAN.test(exp.content)) return
    let code = exp.content, base = exp.loc.start.offset
    // v-for: 只处理 in/of 右侧
    const m = code.match(/^([\s\S]*?)\s+(?:in|of)\s+([\s\S]+)$/)
    let prefix = ''
    if (ctx.__vfor && m) { prefix = code.slice(0, code.length - m[2].length); code = m[2] }
    const sub = transformJs(code, { ...ctx, src, baseOff: base })
    if (!sub.length) return
    let next = applyEdits(code, sub)
    if (isAttr) next = next.replace(/"/g, '&quot;')
    edits.push({ start: base, end: exp.loc.end.offset, text: prefix + next })
  }
  function walkChildren(children, parentTag) {
    let i = 0
    while (i < children.length) {
      const n = children[i]
      if (n.type === 2 || n.type === 5) { // Text / Interpolation run
        let j = i
        const run = []
        while (j < children.length && (children[j].type === 2 || children[j].type === 5)) run.push(children[j++])
        const hasHanText = run.some(x => x.type === 2 && HAN.test(x.content))
        const interpHan = run.some(x => x.type === 5 && HAN.test(x.content.content))
        if (hasHanText && parentTag !== 'pre' && parentTag !== 'script' && parentTag !== 'style') {
          if (!interpHan) {
            // 合并为单个 $t('...{0}...', [expr])
            let key = '', args = [], ai = 0
            for (const x of run) {
              if (x.type === 2) key += norm(x.content)
              else { key += `{${ai++}}`; args.push(x.content.content) }
            }
            const lead = key.match(/^\s*/)[0], trail = key.match(/\s*$/)[0]
            const core = key.trim()
            if (HAN.test(core)) {
              collect(core, ctx.file); wrappedCount++
              const call = args.length ? `$t(${quote(core)}, [${args.join(', ')}])` : `$t(${quote(core)})`
              edits.push({ start: run[0].loc.start.offset, end: run[run.length - 1].loc.end.offset,
                text: `${lead}{{ ${call} }}${trail}` })
            }
          } else {
            for (const x of run) {
              if (x.type === 2 && HAN.test(x.content)) {
                const core = norm(x.content).trim()
                const lead = x.content.match(/^\s*/)[0], trail = x.content.match(/\s*$/)[0]
                collect(core, ctx.file); wrappedCount++
                edits.push({ start: x.loc.start.offset, end: x.loc.end.offset, text: `${lead}{{ $t(${quote(core)}) }}${trail}` })
              } else if (x.type === 5) exprEdits(x.content, false)
            }
          }
        } else {
          for (const x of run) if (x.type === 5) exprEdits(x.content, false)
          if (hasHanText) reports.push({ file: ctx.file, kind: 'pre-text', detail: run.map(x => x.content).join('').slice(0, 80) })
        }
        i = j; continue
      }
      if (n.type === 1) walkElement(n)
      i++
    }
  }
  function walkElement(el) {
    const hasValueAttr = el.props.some(p => (p.type === 6 && p.name === 'value') ||
      (p.type === 7 && p.name === 'bind' && p.arg && p.arg.content === 'value'))
    for (const p of el.props) {
      if (p.type === 6) { // static attr
        if (p.value && HAN.test(p.value.content)) {
          if (ATTR_WRAP.has(p.name)) {
            collect(p.value.content, ctx.file); wrappedCount++
            edits.push({ start: p.loc.start.offset, end: p.loc.end.offset,
              text: `:${p.name}="$t(${quote(p.value.content).replace(/"/g, '&quot;')})"` })
          } else reports.push({ file: ctx.file, kind: 'static-attr', detail: `${el.tag} ${p.name}="${p.value.content}"` })
        }
      } else if (p.type === 7) { // directive
        if (p.name === 'slot' || p.name === 'model') continue
        ctx.__vfor = p.name === 'for'
        exprEdits(p.exp, true)
        ctx.__vfor = false
      }
    }
    // <option> 无 value 时文本即值：补 value=原文，文本走 $t
    if (el.tag === 'option' && !hasValueAttr && el.children.length === 1 &&
        el.children[0].type === 2 && HAN.test(el.children[0].content)) {
      const txt = el.children[0].content.trim()
      collect(txt, ctx.file); wrappedCount++
      const openEnd = src.indexOf('>', el.loc.start.offset)
      edits.push({ start: openEnd, end: openEnd, text: ` value="${txt.replace(/"/g, '&quot;')}"` })
      edits.push({ start: el.children[0].loc.start.offset, end: el.children[0].loc.end.offset, text: `{{ $t(${quote(txt)}) }}` })
      return
    }
    walkChildren(el.children, el.tag)
  }
  walkChildren(ast.children, '')
}

function lastImportEnd(code) {
  try {
    const ast = babelParse(code, { sourceType: 'module' })
    const imps = ast.program.body.filter(n => n.type === 'ImportDeclaration')
    if (!imps.length) return 0
    let end = imps[imps.length - 1].end
    if (code[end] === '\n') end++
    return end
  } catch { return 0 }
}

// ---------- 主流程 ----------
const SKIP = [/mock\/data\.js$/, /api\/app-settings\.js$/, /api\/i18n\.js$/, /locales\//, /utils\/errors\.js$/, /\.test\.mjs$/, /test-helpers\.mjs$/]
function listFiles(dir) {
  const out = []
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory()) out.push(...listFiles(p))
    else if (/\.(vue|js)$/.test(e.name)) out.push(p)
  }
  return out
}
const files = listFiles(path.join(ROOT, 'src')).filter(f => !SKIP.some(r => r.test(f)))
const perFile = []
for (const file of files) {
  const rel = path.relative(ROOT, file)
  const src = fs.readFileSync(file, 'utf8')
  const ctx = { file: rel, src, baseOff: 0,
    isSetting: rel.endsWith('batch1/Setting.vue'),
    isAce: rel.endsWith('shared/AssetConfigEditor.vue'),
    hasOldT: /import\s*\{\s*t\s*\}\s*from\s*['"][^'"]*i18n\.js['"]/.test(src) }
  const edits = []
  const beforeWrapped = wrappedCount
  if (file.endsWith('.vue')) {
    const { descriptor, errors } = sfcParse(src, { filename: rel })
    if (errors.length) reports.push({ file: rel, kind: 'sfc-parse', detail: String(errors[0]) })
    if (descriptor.template?.ast) transformTemplate(descriptor.template.ast, src, ctx, edits)
    for (const block of [descriptor.scriptSetup, descriptor.script]) {
      if (!block) continue
      const sub = transformJs(block.content, { ...ctx, baseOff: block.loc.start.offset })
      sub.forEach(e => edits.push({ start: e.start + block.loc.start.offset, end: e.end + block.loc.start.offset, text: e.text }))
    }
    // import 注入：scriptSetup 优先
    const block = descriptor.scriptSetup || descriptor.script
    if (block && (edits.length || ctx.hasOldT)) {
      const depth = rel.split('/').length - 2 // src/App.vue ->0, src/components/x/Y.vue ->2
      const relImport = (depth === 0 ? './' : '../'.repeat(depth)) + 'locales/index.js'
      if (ctx.hasOldT) {
        const m = src.match(/import\s*\{\s*t\s*\}\s*from\s*['"][^'"]*i18n\.js['"];?/)
        if (m) edits.push({ start: m.index, end: m.index + m[0].length, text: `import { t as $t } from '${relImport}'` })
      } else if (edits.some(e => e.text.includes('$t(')) && !src.includes('locales/index.js')) {
        const at = block.loc.start.offset + lastImportEnd(block.content)
        edits.push({ start: at, end: at, text: `import { t as $t } from '${relImport}'\n` })
      }
    } else if (!block && edits.length) {
      // 无 script 的组件：模板 $t 走全局属性，无需 import
    }
  } else {
    const sub = transformJs(src, ctx)
    edits.push(...sub)
    if (edits.some(e => e.text.includes('$t(')) && !src.includes('locales/index.js')) {
      const depth = rel.split('/').length - 2
      const relImport = (depth === 0 ? './' : '../'.repeat(depth)) + 'locales/index.js'
      const at = lastImportEnd(src)
      edits.push({ start: at, end: at, text: `import { t as $t } from '${relImport}'\n` })
    }
  }
  perFile.push({ file: rel, wrapped: wrappedCount - beforeWrapped, edits: edits.length })
  if (APPLY && edits.length) fs.writeFileSync(file, applyEdits(src, edits))
}

const report = {
  apply: APPLY, files: files.length, wrappedCount, uniqueKeys: keys.size,
  perFile: perFile.filter(f => f.wrapped || f.edits),
  excludedCount: excluded.length,
  excludedByReason: Object.fromEntries([...excluded.reduce((m, e) => m.set(e.reason, (m.get(e.reason) || 0) + 1), new Map())].sort((a, b) => b[1] - a[1])),
  reports,
}
fs.writeFileSync('/tmp/i18n-report.json', JSON.stringify({ ...report, excluded,
  keys: [...keys.entries()].map(([k, v]) => ({ key: k, count: v.count, files: [...v.files] })) }, null, 1))
console.log(JSON.stringify(report, null, 1))

// --apply 时同步生成语言包：zh-CN 恒等（转义 vue-i18n 特殊字符），
// en-US 保留已有译文、缺失先填中文占位（待翻译批次补齐，报告里列缺失数）
if (APPLY) {
  const esc = (s) => s.replace(/\{(\d+)\}/g, '\u0001$1\u0002')
    .replace(/([{}|@])/g, "{'$1'}").replace(/\u0001(\d+)\u0002/g, '{$1}')
  const dir = path.join(ROOT, 'src/locales')
  fs.mkdirSync(dir, { recursive: true })
  const zh = {}, en = {}
  let oldEn = {}
  try { oldEn = (await import(path.join(dir, 'en-US.js') + '?t=' + Date.now())).default || {} } catch {}
  // 旧 api/i18n.js 的 EN 字典作种子
  try {
    const old = fs.readFileSync(path.join(ROOT, 'src/api/i18n.js'), 'utf8')
    const m = old.match(/const EN = \{([\s\S]*?)\n\}/)
    if (m) for (const [, k, v] of m[1].matchAll(/'((?:[^'\\]|\\.)*)':'((?:[^'\\]|\\.)*)'/g))
      if (!(k in oldEn)) oldEn[k] = v
  } catch {}
  let missing = 0
  for (const k of keys.keys()) {
    zh[k] = esc(k)
    if (oldEn[k] && oldEn[k] !== k) en[k] = esc(oldEn[k].replace(/\{'([{}|@])'\}/g, '$1'))
    else { en[k] = esc(k); missing++ }
  }
  // 单文件 ≤800 行标准：语言包按 600 条/片拆到 <lang>/part-NN.js，
  // <lang>.js 只做合并导出（key 顺序与抽取顺序一致，两包同边界）。
  const dumpPack = (obj, lang, head) => {
    const entries = Object.entries(obj)
    const chunks = []
    for (let i = 0; i < entries.length; i += 600) chunks.push(entries.slice(i, i + 600))
    const sub = path.join(dir, lang)
    fs.mkdirSync(sub, { recursive: true })
    chunks.forEach((chunk, idx) => {
      const name = `part-${String(idx + 1).padStart(2, '0')}.js`
      fs.writeFileSync(path.join(sub, name),
        `${head} ${idx + 1}/${chunks.length}（由 scripts/i18n-extract.mjs 生成，勿手改）\nexport default `
        + JSON.stringify(Object.fromEntries(chunk), null, 1) + '\n')
    })
    for (const f of fs.readdirSync(sub))
      if (/^part-\d+\.js$/.test(f) && Number(f.slice(5, 7)) > chunks.length) fs.unlinkSync(path.join(sub, f))
    const imports = chunks.map((_, idx) =>
      `import part${String(idx + 1).padStart(2, '0')} from './${lang}/part-${String(idx + 1).padStart(2, '0')}.js'`).join('\n')
    const spread = chunks.map((_, idx) => `...part${String(idx + 1).padStart(2, '0')}`).join(', ')
    fs.writeFileSync(path.join(dir, `${lang}.js`),
      `${head}：按模块分片合并导出（分片在 ./${lang}/，由 scripts/i18n-extract.mjs 生成，勿手改）\n${imports}\n\nexport default { ${spread} }\n`)
  }
  dumpPack(zh, 'zh-CN', '// 简体中文语言包分片')
  dumpPack(en, 'en-US', '// English language pack shard')
  console.log(`locales: ${Object.keys(zh).length} keys, en missing ${missing}`)
}
