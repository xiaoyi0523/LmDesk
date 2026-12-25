// 生成 MDI 图标子集：只保留 src 中实际用到的 mdi-* 类（+ Vuetify
// 内部默认图标），CSS 与字体二进制一起子集化——旧版只裁 CSS，
// @font-face 仍引全量 403kB woff2，首屏图标一渲染就全量下载。
// 字体子集走 fontTools（pip install fonttools brotli）；缺失时
// 回退全量字体引用并警告，不静默产出缺字字体。
// 新增图标后重跑：node scripts/gen-mdi-subset.mjs
import { readFileSync, writeFileSync, readdirSync, statSync } from 'node:fs'
import { execFileSync } from 'node:child_process'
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
// 字体二进制子集：收集保留规则的码点，pyftsubset 裁 woff2
const codepoints = [...new Set(rules.flatMap(r =>
  [...r.matchAll(/content:\s*"\\([0-9A-Fa-f]+)"/g)].map(m => 'U+' + m[1].toUpperCase())))]
let fontUrl = './materialdesignicons-subset.woff2'
try {
  execFileSync('python3', ['-m', 'fontTools.subset',
    join(root, 'node_modules/@mdi/font/fonts/materialdesignicons-webfont.woff2'),
    `--unicodes=${codepoints.join(',')}`,
    '--flavor=woff2', '--layout-features=*',
    `--output-file=${join(root, 'src/styles/materialdesignicons-subset.woff2')}`],
    { stdio: 'pipe' })
} catch (e) {
  fontUrl = '../../node_modules/@mdi/font/fonts/materialdesignicons-webfont.woff2'
  console.warn('警告: fontTools 子集失败，@font-face 回退全量字体。' +
    '安装: pip install fonttools brotli\n' + String(e.stderr || e.message))
}
const out = `/* 由 scripts/gen-mdi-subset.mjs 生成，勿手改。图标 ${rules.length} 个（全量约 7000 个），字体已子集化。 */
@font-face {
  font-family: "Material Design Icons";
  src: url("${fontUrl}") format("woff2");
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
const fontKb = fontUrl.startsWith('./')
  ? (statSync(join(root, 'src/styles/materialdesignicons-subset.woff2')).size / 1024).toFixed(1)
  : '403.2（全量）'
console.log(`mdi subset: ${rules.length} icons, css ${(out.length / 1024).toFixed(1)} kB, font ${fontKb} kB`
  + (missing.length ? `, 未找到: ${missing.join(',')}` : ''))
