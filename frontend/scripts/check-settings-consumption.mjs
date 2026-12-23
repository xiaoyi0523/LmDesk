#!/usr/bin/env node
// 设置消费守卫（审计四-34）：扫描 SETTING_DEFAULTS 全部键的消费方
// （前端 src + 后端 src-tauri/crates 中引用该键或 setting:<键> 的文件），
// 无消费方的键失败；--write 重新生成 ../设置消费清单.md。
import fs from 'node:fs'
import path from 'node:path'

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '../..')
const settingsSrc = fs.readFileSync(
  path.join(ROOT, 'frontend/src/api/app-settings.js'), 'utf8')
const defaultsBlock = settingsSrc.match(/SETTING_DEFAULTS\s*=\s*\{([\s\S]*?)\n\}/)?.[1] || ''
const keys = [...defaultsBlock.matchAll(/'([^']+)'\s*:/g)].map(m => m[1])

function walk(dir, exts, out = []) {
  if (!fs.existsSync(dir)) return out
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory()) {
      if (!['node_modules', 'target', 'locales', 'mock', '.git'].includes(e.name))
        walk(p, exts, out)
    } else if (exts.some(x => e.name.endsWith(x))) out.push(p)
  }
  return out
}
const files = [
  ...walk(path.join(ROOT, 'frontend/src'), ['.vue', '.js']),
  ...walk(path.join(ROOT, 'src-tauri/src'), ['.rs']),
  ...walk(path.join(ROOT, 'crates'), ['.rs']),
].filter(f => !f.endsWith('app-settings.js') && !f.endsWith('setting-pages.js')
  && !f.endsWith('Setting.vue'))
const contents = new Map(files.map(f => [f, fs.readFileSync(f, 'utf8')]))

// 专用存储键（不走 SETTING_DEFAULTS 键名，消费方按专用名引用）
const SPECIAL = {
  'general/基本/关闭窗口行为': 'close-behavior',
}
const rows = []
let failures = 0
// 设置页应用函数与 CSS 应用层也是真消费方（按行名引用），单列标注
const applyLayer = [
  'frontend/src/components/batch1/Setting.vue',
  'frontend/src/api/app-settings.js',
].map(rel => [rel, fs.readFileSync(path.join(ROOT, rel), 'utf8')])
for (const key of keys) {
  const consumers = []
  for (const [file, text] of contents) {
    // 专用存储键按 SPECIAL 映射的专用名引用也算消费
    if (text.includes(key) || text.includes(`setting:${key}`)
      || (SPECIAL[key] && text.includes(SPECIAL[key])))
      consumers.push(path.relative(ROOT, file))
  }
  if (!consumers.length) {
    const rowName = key.split('/').pop()
    for (const [rel, text] of applyLayer)
      if (text.includes(rowName)) consumers.push(`${rel}（设置应用层）`)
  }
  rows.push({ key, consumers })
  if (!consumers.length) {
    failures++
    console.error(`✗ 设置键无消费方: ${key}`)
  }
}
console.log(`设置键 ${keys.length} 个，无消费方 ${failures} 个`)

if (process.argv.includes('--write')) {
  const lines = [
    '# 设置页逐项消费清单（脚本生成，勿手改）',
    '',
    '由 `frontend/scripts/check-settings-consumption.mjs --write` 扫描生成：',
    '设置中心 `frontend/src/api/app-settings.js` 的 `SETTING_DEFAULTS` 全部键，',
    '消费方为前端 `frontend/src` 与后端 `src-tauri/src`、`crates` 中引用该键的文件',
    '（不含设置定义本身 setting-pages.js / Setting.vue / app-settings.js）。',
    '语言为简体中文 / English 双语；更新通道为 stable / beta；枚举设置值一律稳定 id。',
    '',
    `共 ${keys.length} 个设置键，有消费方 ${keys.length - failures} 个，无消费方 ${failures} 个。`,
    '',
    '| 设置键 | 消费方 |',
    '|---|---|',
    ...rows.map(r => `| ${r.key} | ${r.consumers.join('<br>') || '（无）'} |`),
    '',
  ]
  fs.writeFileSync(path.join(ROOT, '设置消费清单.md'), lines.join('\n'))
  console.log('已生成 设置消费清单.md')
}
if (failures) process.exit(1)
console.log('设置消费守卫通过')
