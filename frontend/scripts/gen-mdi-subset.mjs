// 生成 MDI 图标字体子集 CSS：只保留 src 中实际用到的 mdi-* 类（+ Vuetify 内部默认图标），
// 且 @font-face 只引用 woff2。新增图标后重跑：node scripts/gen-mdi-subset.mjs
import { readFileSync, writeFileSync, readdirSync, statSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
const root = join(dirname(fileURLToPath(import.meta.url)), '..')
const used = new Set()
// Vuetify 组件内部默认图标（不在 src 里出现，但演示页组件会用到）
for (const n of ['close','close-circle','menu-down','menu-up','chevron-down','chevron-up','chevron-left','chevron-right',
  'check','check-circle','information','alert','alert-circle','minus','plus','eye','eye-off','magnify','calendar',
  'clock-outline','arrow-up','arrow-down','arrow-left','arrow-right','radiobox-blank','radiobox-marked',
  'checkbox-blank-outline','checkbox-marked','star','star-outline','heart','heart-outline','delete','pencil',
  'content-copy','dots-vertical','dots-horizontal','loading','refresh','unfold-more-horizontal','page-first','page-last'])
  used.add('mdi-' + n)
function walk(dir) {
  for (const f of readdirSync(dir)) {
    const p = join(dir, f)
    if (statSync(p).isDirectory()) walk(p)
    else if (/\.(vue|js|css|html)$/.test(f) && !/mdi-subset(-2)?\.css$/.test(p))
      for (const m of readFileSync(p, 'utf8').matchAll(/mdi-[a-z0-9]+(?:-[a-z0-9]+)*/g)) used.add(m[0])
  }
}
walk(join(root, 'src'))
const css = readFileSync(join(root, 'node_modules/@mdi/font/css/materialdesignicons.css'), 'utf8')
const rules = []
for (const m of css.matchAll(/\.(mdi-[a-z0-9-]+)::before\s*\{[^}]*\}/g))
  if (used.has(m[1])) rules.push(m[0])
const missing = [...used].filter(n => !css.includes('.' + n + '::before'))
const out = `/* 由 scripts/gen-mdi-subset.mjs 生成，勿手改。图标 ${rules.length} 个（全量约 7000 个）。 */
@font-face {
  font-family: "Material Design Icons";
  src: url("../../node_modules/@mdi/font/fonts/materialdesignicons-webfont.woff2") format("woff2");
  font-weight: normal; font-style: normal; font-display: block;
}
.mdi::before, .mdi-set { display: inline-block; font: normal normal normal 24px/1 "Material Design Icons"; font-size: inherit; text-rendering: auto; line-height: inherit; -webkit-font-smoothing: antialiased; -moz-osx-font-smoothing: grayscale; }
.mdi-spin::before { animation: mdi-spin 2s infinite linear; }
@keyframes mdi-spin { 0% { transform: rotate(0deg); } 100% { transform: rotate(360deg); } }
${rules.slice(0, Math.ceil(rules.length / 2)).join('\n')}
`
const out2 = `/* 由 scripts/gen-mdi-subset.mjs 生成（第 2 片），勿手改。 */\n${rules.slice(Math.ceil(rules.length / 2)).join('\n')}\n`
writeFileSync(join(root, 'src/styles/mdi-subset.css'), out)
writeFileSync(join(root, 'src/styles/mdi-subset-2.css'), out2)
console.log(`mdi subset: ${rules.length} icons, ${(out.length / 1024).toFixed(1)} kB` + (missing.length ? `, 未找到: ${missing.join(',')}` : ''))
