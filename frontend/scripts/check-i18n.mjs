#!/usr/bin/env node
// i18n 守卫（审计四-3）：中英键集一致、占位符一致、代码 $t('字面量') 全收录。
// 任一不满足退出码 1（CI 拦截删键/漏译）。用法: node scripts/check-i18n.mjs
import fs from 'node:fs'
import path from 'node:path'
import { parse as babelParse } from '@babel/parser'
import { parse as sfcParse } from '@vue/compiler-sfc'
import zh from '../src/locales/zh-CN.js'
import en from '../src/locales/en-US.js'
import { ZH_OVERRIDES } from '../src/locales/index.js'

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..')
const HAN = /[\u4e00-\u9fff]/
let failures = 0
const fail = (msg) => { failures++; console.error('✗', msg) }

// 1) 键集一致
const zhKeys = new Set(Object.keys(zh))
const enKeys = new Set(Object.keys(en))
for (const k of zhKeys) if (!enKeys.has(k)) fail(`en-US 缺键: ${k}`)
for (const k of enKeys) if (!zhKeys.has(k)) fail(`zh-CN 缺键: ${k}`)
console.log(`键数 zh=${zhKeys.size} en=${enKeys.size}`)

// 1b) zh-CN 恒等包不进主入口（按需加载优化）：真实改写必须同步进
// locales/index.js 的 ZH_OVERRIDES，否则运行时中文会丢改写文案。
// {'@'} / {'{'} 是 vue-i18n 转义、还原后与键相同，不算真实改写。
const unescape = (s) => String(s).replace(/\{'([^']*)'\}/g, '$1')
for (const k of zhKeys) {
  if (unescape(zh[k]) !== k && ZH_OVERRIDES[k] !== zh[k])
    fail(`zh 真实改写未同步 ZH_OVERRIDES: ${k} -> ${zh[k]}`)
}
for (const k of Object.keys(ZH_OVERRIDES)) {
  if (zh[k] !== ZH_OVERRIDES[k])
    fail(`ZH_OVERRIDES 与 zh-CN 包不一致: ${k}`)
}

// 2) 占位符一致 + 英文不得残留中文（专名除外清单为空，残留即失败）
const placeholders = (s) => [...String(s).matchAll(/\{(\d+)\}/g)].map(m => m[1]).sort().join(',')
for (const k of zhKeys) {
  if (!enKeys.has(k)) continue
  if (placeholders(k) !== placeholders(en[k]))
    fail(`占位符不一致: ${k} -> ${en[k]}`)
  // 语言自称与非界面协议键允许保留原文
  const KEEP_ORIGINAL = new Set(['简体中文', '简体中文 (当前)', '繁體中文', '日本語',
    'newType:本地终端', 'general/锁屏设置/'])
  if (HAN.test(en[k]) && !KEEP_ORIGINAL.has(k)) fail(`英文译文残留中文: ${k} -> ${en[k]}`)
}

// 3) 代码 $t('字面量') / t('字面量') 全收录
function walk(dir, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory()) { if (e.name !== 'locales' && e.name !== 'mock') walk(p, out) }
    else if (/\.(vue|js|mjs)$/.test(e.name) && !e.name.endsWith('.test.mjs')) out.push(p)
  }
  return out
}
function extractFromCode(code, file, found) {
  let ast
  try {
    ast = babelParse(code, { sourceType: 'module', plugins: ['jsx'] })
  } catch { return }
  const visit = (node) => {
    if (!node || typeof node !== 'object') return
    if (node.type === 'CallExpression'
      && (node.callee?.name === '$t' || node.callee?.name === 't'
        || node.callee?.property?.name === '$t')
      && node.arguments?.[0]?.type === 'StringLiteral') {
      const key = node.arguments[0].value
      if (HAN.test(key)) {
        if (!found.has(key)) found.set(key, file)
      }
    }
    for (const v of Object.values(node)) {
      if (Array.isArray(v)) v.forEach(visit)
      else if (v && typeof v === 'object' && v.type) visit(v)
    }
  }
  visit(ast.program)
}
const found = new Map()
for (const file of walk(path.join(ROOT, 'src'))) {
  const src = fs.readFileSync(file, 'utf8')
  if (file.endsWith('.vue')) {
    const { descriptor } = sfcParse(src)
    const code = [descriptor.script?.content, descriptor.scriptSetup?.content]
      .filter(Boolean).join('\n')
    extractFromCode(code, file, found)
    // 模板里的 $t('...') 字面量
    const tpl = descriptor.template?.content || ''
    for (const m of tpl.matchAll(/\$t\(\s*'((?:[^'\\]|\\.)*)'/g)) {
      const key = m[1].replace(/\\'/g, "'").replace(/\\\\/g, '\\')
      if (HAN.test(key) && !found.has(key)) found.set(key, file)
    }
    for (const m of tpl.matchAll(/\$t\(\s*"((?:[^"\\]|\\.)*)"/g)) {
      const key = m[1].replace(/\\"/g, '"').replace(/\\\\/g, '\\')
      if (HAN.test(key) && !found.has(key)) found.set(key, file)
    }
  } else {
    extractFromCode(src, file, found)
  }
}
console.log(`代码 $t 字面量键 ${found.size} 个`)
for (const [key, file] of found)
  if (!zhKeys.has(key)) fail(`语言包未收录 $t 键: ${key} (${path.relative(ROOT, file)})`)

// 4) 盲区守卫：动态键与硬编码文案。label:'中文' 后 $t(label)、
// 模板文本节点/静态属性、模板字面量拼接、抛错文案都不在上面
// $t('字面量') 的扫描范围内，英文界面会残留中文，故一并拦截：
// - 模板文本节点与静态属性（value 是选项值不算）不得硬编码中文
// - 脚本模板字面量含中文必须改 $t('...{0}...', [..])
// - 界面字段（label/title/note/reason/name/message 等）、界面工厂
//   调用（f/sel/F/step/S/SEL/INP/BTN/toast/confirm）的中文源串
//   与 new Error('中文') 必须已收录语言包（渲染/errText 时翻译）
// 豁免仅限非界面字符串：设置键路径、SQL 示例、mock 数据、
// AI 提示词/注释词典、内部审计标识。新增豁免须写明理由。
const UI_PROPS = new Set(['label', 'title', 'note', 'reason', 'name', 'message',
  'text', 'hint', 'tip', 'ph', 'placeholder', 'detail', 'summary', 'description',
  'implementation', 'current', 'location', 'engine', 'body', 'btn', 'group',
  'what', 'source', 'impact', 'advice', 'error'])
const UI_CALLS = { f: [1], sel: [1], F: [1], step: [1], S: [0], SEL: [0],
  INP: [0], BTN: [0, 1], toast: [0], confirm: [0] }
const ALLOW = new Set([
  'transfer-panel:传输失败', 'confirm-execute 已确认重试传输', // 内部审计标识
])
const isSettingKey = (s) => /^(setting:)?[\w-]+(\/[^/]+)+\/?$/.test(s) && s.includes('/')
function checkDynamic(code, file) {
  let ast
  try { ast = babelParse(code, { sourceType: 'module', plugins: ['jsx'] }) } catch { return }
  const rel = path.relative(ROOT, file)
  const visit = (node, parent) => {
    if (!node || typeof node !== 'object') return
    if (node.type === 'TemplateLiteral') {
      const text = node.quasis.map(q => q.value.cooked).join('')
      const isT = parent?.type === 'CallExpression'
        && (parent.callee?.name === '$t' || parent.callee?.name === 't')
      if (HAN.test(text) && !isT && !/\bSELECT\b/.test(text) && !text.startsWith('setting:'))
        fail(`模板字面量硬编码中文（改 $t 占位符）: ${text.slice(0, 60)} (${rel})`)
    }
    if (node.type === 'StringLiteral' && HAN.test(node.value)
      && !zhKeys.has(node.value) && !ALLOW.has(node.value) && !isSettingKey(node.value)) {
      const prop = parent?.type === 'ObjectProperty' && parent.value === node
        ? (parent.key.name || parent.key.value) : null
      const callee = parent?.type === 'CallExpression'
        ? (parent.callee?.name || parent.callee?.property?.name) : null
      const argIdx = parent?.type === 'CallExpression' ? parent.arguments.indexOf(node) : -1
      if (prop && UI_PROPS.has(prop))
        fail(`动态键未收录语言包: ${prop}: ${node.value.slice(0, 60)} (${rel})`)
      else if (callee && UI_CALLS[callee]?.includes(argIdx))
        fail(`界面文案未收录语言包: ${callee}(...${node.value.slice(0, 60)}) (${rel})`)
      else if (parent?.type === 'NewExpression' && parent.callee?.name === 'Error')
        fail(`抛错文案未收录语言包: ${node.value.slice(0, 60)} (${rel})`)
    }
    for (const v of Object.values(node)) {
      if (Array.isArray(v)) v.forEach(c => { if (c?.type) visit(c, node) })
      else if (v?.type) visit(v, node)
    }
  }
  visit(ast.program, null)
}
for (const file of walk(path.join(ROOT, 'src'))) {
  if (file.endsWith('-mock.js')) continue // 浏览器预览 mock 数据
  const src = fs.readFileSync(file, 'utf8')
  const rel = path.relative(ROOT, file)
  if (file.endsWith('.vue')) {
    const { descriptor } = sfcParse(src)
    for (const b of [descriptor.script, descriptor.scriptSetup].filter(Boolean))
      checkDynamic(b.content, file)
    const visitTpl = (node) => {
      if (!node || typeof node !== 'object') return
      if (node.type === 2 && HAN.test(node.content.trim()))
        fail(`模板文本硬编码中文: ${node.content.trim().slice(0, 60)} (${rel})`)
      if (node.type === 1) for (const p of node.props || [])
        if (p.type === 6 && p.name !== 'value' && p.value && HAN.test(p.value.content))
          fail(`模板属性硬编码中文: ${p.name}="${p.value.content.slice(0, 60)}" (${rel})`)
      for (const c of node.children || []) visitTpl(c)
      for (const b of node.branches || []) visitTpl(b)
    }
    visitTpl(descriptor.template?.ast)
  } else {
    checkDynamic(src, file)
  }
}

if (failures) {
  console.error(`i18n 守卫失败：${failures} 项`)
  process.exit(1)
}
console.log('i18n 守卫通过')
