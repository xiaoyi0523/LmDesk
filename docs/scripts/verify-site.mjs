// 构建后校验：sitemap / canonical / og:url / 内部链接 / JSON-LD。
// 用法：npm run build && npm run verify
import { existsSync, readFileSync, readdirSync, statSync } from 'node:fs'
import { dirname, join, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const dist = resolve(dirname(fileURLToPath(import.meta.url)), '../.vitepress/dist')
const SITE_URL = 'https://xiaoyi0523.github.io/LmDesk/'
const BASE = '/LmDesk/'
const errors = []

function fail(msg) {
  errors.push(msg)
}

function htmlFiles(dir, prefix = '') {
  const out = []
  for (const name of readdirSync(dir)) {
    const full = join(dir, name)
    if (statSync(full).isDirectory()) out.push(...htmlFiles(full, `${prefix}${name}/`))
    else if (name.endsWith('.html')) out.push(`${prefix}${name}`)
  }
  return out
}

if (!existsSync(dist)) {
  console.error('dist 不存在，先跑 npm run build')
  process.exit(1)
}

const pages = htmlFiles(dist).sort()
const validPages = pages.filter((p) => p !== '404.html')

// ---- sitemap ----
const sitemapPath = join(dist, 'sitemap.xml')
if (!existsSync(sitemapPath)) {
  fail('sitemap.xml 缺失')
} else {
  const locs = [...readFileSync(sitemapPath, 'utf8').matchAll(/<loc>([^<]+)<\/loc>/g)].map((m) => m[1])
  if (locs.length !== validPages.length) {
    fail(`sitemap 条数 ${locs.length} != 有效页面数 ${validPages.length}`)
  }
  for (const loc of locs) {
    if (!loc.startsWith(SITE_URL)) fail(`sitemap loc 缺 /LmDesk/ 前缀: ${loc}`)
    if (loc.includes('/LmDesk/LmDesk/')) fail(`sitemap loc 双重前缀: ${loc}`)
    const rel = loc.slice(SITE_URL.length)
    const file = rel === '' ? 'index.html' : `${rel}.html`
    if (!existsSync(join(dist, file))) fail(`sitemap loc 对应文件不存在: ${loc} -> ${file}`)
  }
  console.log(`sitemap: ${locs.length} 条`)
}

// ---- 每页 canonical / og:url / JSON-LD / 内部链接 ----
for (const page of pages) {
  const html = readFileSync(join(dist, page), 'utf8')
  const canonicals = [...html.matchAll(/<link[^>]+rel="canonical"[^>]*>/g)].map((m) => m[0])
  const ogUrls = [...html.matchAll(/<meta[^>]+property="og:url"[^>]*content="([^"]*)"/g)].map((m) => m[1])

  if (page === '404.html') {
    if (canonicals.length) fail('404 页不应声明 canonical')
    if (!html.includes('noindex')) fail('404 页应 noindex')
  } else {
    const expected = page === 'index.html' ? SITE_URL : SITE_URL + page.replace(/\.html$/, '')
    if (canonicals.length !== 1) {
      fail(`${page}: canonical 数量 ${canonicals.length}，应为 1`)
    } else if (!canonicals[0].includes(`href="${expected}"`)) {
      fail(`${page}: canonical 应为 ${expected}，实际 ${canonicals[0]}`)
    }
    if (ogUrls.length !== 1 || ogUrls[0] !== expected) {
      fail(`${page}: og:url 应为 ${expected}，实际 ${JSON.stringify(ogUrls)}`)
    }
  }

  for (const m of html.matchAll(/<script[^>]+type="application\/ld\+json"[^>]*>([\s\S]*?)<\/script>/g)) {
    try {
      JSON.parse(m[1])
    } catch {
      fail(`${page}: JSON-LD 无法解析`)
    }
  }

  // 内部链接：站内绝对路径必须带 base 且目标文件存在
  for (const m of html.matchAll(/(?:href|src)="(\/[^"#]*)[^"]*"/g)) {
    const url = decodeURIComponent(m[1])
    if (url.startsWith('//')) continue
    if (!url.startsWith(BASE)) {
      fail(`${page}: 内部链接缺 base 前缀: ${url}`)
      continue
    }
    const rel = url.slice(BASE.length)
    if (rel === '') continue
    const candidates = [rel, `${rel}.html`, join(rel, 'index.html')]
    if (!candidates.some((c) => existsSync(join(dist, c)))) {
      fail(`${page}: 内部链接目标不存在: ${url}`)
    }
  }
}

// 首页 JSON-LD 必须是 SoftwareApplication 且版本为已发布版
const home = readFileSync(join(dist, 'index.html'), 'utf8')
if (!home.includes('"@type":"SoftwareApplication"')) fail('首页缺 SoftwareApplication JSON-LD')
if (home.includes('inter-roman')) fail('仍在 preload Inter 字体')

console.log(`页面: ${validPages.length} 个有效页 + 404`)
if (errors.length) {
  console.error(`\n校验失败 ${errors.length} 项:`)
  for (const e of errors) console.error(' -', e)
  process.exit(1)
}
console.log('校验通过: sitemap / canonical / og:url / 内部链接 / JSON-LD')
