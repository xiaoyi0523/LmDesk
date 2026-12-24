#!/usr/bin/env node
// 打包防复发守卫（2026-12-22 v0.1.1 打包连环失败后固化）：
// 1. workflow 引用的仓库内脚本/文件必须存在且已入库（git ls-files），
//    防 tools/ 被 .gitignore 整目录忽略导致 CI checkout 后文件不存在。
// 2. 平台签名证书 env 不许直接写进 tauri-action 步骤：Secrets 未配置时
//    空字符串仍会触发 codesign 导入空证书而失败；必须经条件注入步骤
//    （有值才写 GITHUB_ENV）。
// 3. 版本守卫脚本必须用 fileURLToPath，禁用 new URL(...).pathname
//    （Windows 下得到 /D:/... 路径读不到文件）。
// 4. test workflow 必须含 Windows/macOS 全应用 cargo check，
//    cfg(windows)/cfg(macos) 代码在打包前就被编译检查。
// 5. DuckDB 动态库 resources 四平台必须显式 --config 注入且产物校验
//    步骤保留：平台配置 tauri.<os>.conf.json 在 CI 未可靠生效
//    （#12 Linux deb 缺 libduckdb.so、0.1.1 Mac 缺 dylib 崩溃）。
// 6. 编译 lmdesk-app 的 workflow（ci/test）cargo 前必须建 frontend/dist
//    占位：tauri generate_context! 编译期嵌入 frontendDist，checkout 后
//    dist 不存在（.gitignore）会直接 panic（2026-12-23 CI 失败）。
// 7. macOS ad-hoc 临时签名必须内置：tauri.conf.json signingIdentity="-"，
//    且 release workflow 打包后 codesign 校验步骤保留。改回 null 产物
//    下载打开会报「已损坏」（无 Developer ID 时靠 ad-hoc 封印 bundle）。
// 用法: node tools/check-packaging-guards.mjs
import fs from 'node:fs'
import path from 'node:path'
import { execFileSync } from 'node:child_process'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const errors = []
const fail = (m) => errors.push(m)

// ---- 1. workflow 引用的仓库文件存在且入库 ----
let tracked = null
try {
  tracked = new Set(
    execFileSync('git', ['ls-files'], { cwd: ROOT, encoding: 'utf8' })
      .split('\n').filter(Boolean),
  )
} catch { /* 无 .git 时只查存在性 */ }

const wfDir = path.join(ROOT, '.github/workflows')
const refRe = /(?:node|python3?|bash|sh)\s+((?:tools|frontend\/scripts|\.github\/scripts)\/[\w./-]+\.(?:mjs|js|py|sh))/g
for (const name of fs.readdirSync(wfDir).filter((f) => /\.ya?ml$/.test(f))) {
  const text = fs.readFileSync(path.join(wfDir, name), 'utf8')
  for (const m of text.matchAll(refRe)) {
    const rel = m[1]
    if (!fs.existsSync(path.join(ROOT, rel))) {
      fail(`${name} 引用的 ${rel} 不存在`)
    } else if (tracked && !tracked.has(rel)) {
      fail(`${name} 引用的 ${rel} 未入库（git ls-files 无此文件，多半被 .gitignore 忽略）`)
    }
  }
}

// .gitignore 必须放行守卫脚本本身
const gi = fs.readFileSync(path.join(ROOT, '.gitignore'), 'utf8')
for (const s of ['tools/check-version.mjs', 'tools/check-packaging-guards.mjs']) {
  if (tracked && !tracked.has(s)) fail(`${s} 未入库，检查 .gitignore 是否放行`)
  if (!gi.includes(`!/${s}`) && !gi.includes(`!${s}`)) {
    fail(`.gitignore 缺少 !/${s} 放行规则（/tools/ 整目录忽略会吞掉它）`)
  }
}

// ---- 2. 空证书不触发签名 ----
const release = fs.readFileSync(path.join(wfDir, 'release.yml'), 'utf8')
if (!release.includes('平台签名环境（有证书才注入')) {
  fail('release.yml 缺少条件注入签名环境步骤（空证书会触发 codesign 失败）')
}
// tauri-action 步骤的 env 块里不许出现平台证书变量
const tauriIdx = release.indexOf('tauri-apps/tauri-action')
if (tauriIdx >= 0) {
  const block = release.slice(tauriIdx, release.indexOf('\n      - name:', tauriIdx + 1) > 0
    ? release.indexOf('\n      - name:', tauriIdx + 1) : undefined)
  for (const v of ['APPLE_CERTIFICATE', 'APPLE_SIGNING_IDENTITY', 'APPLE_ID',
    'APPLE_TEAM_ID', 'WINDOWS_CERTIFICATE']) {
    if (new RegExp(`^\\s+${v}:`, 'm').test(block)) {
      fail(`release.yml tauri-action 步骤 env 直接含 ${v}，空 Secret 会触发签名失败；改走条件注入`)
    }
  }
} else {
  fail('release.yml 未找到 tauri-action 步骤')
}

// ---- 3. 版本守卫跨平台路径 ----
const cv = fs.readFileSync(path.join(ROOT, 'tools/check-version.mjs'), 'utf8')
if (!cv.includes('fileURLToPath(import.meta.url)')) {
  fail('tools/check-version.mjs 必须用 fileURLToPath(import.meta.url) 取路径')
}
if (/new URL\(import\.meta\.url\)\.pathname/.test(cv)) {
  fail('tools/check-version.mjs 禁用 new URL(import.meta.url).pathname（Windows 路径错误）')
}

// ---- 4. Windows/macOS 全应用 cargo check ----
const test = fs.readFileSync(path.join(wfDir, 'test.yml'), 'utf8')
for (const os of ['windows-latest', 'macos-15']) {
  if (!test.includes(os)) fail(`test.yml 缺少 ${os} 平台检查 job`)
}
if (!/(cargo check|ci-cargo\.sh check)[^\n]*(--workspace|lmdesk-app)/.test(test)) {
  fail('test.yml 缺少全应用 cargo check -p lmdesk-app（cfg 平台代码打包前须编译检查）')
}

// ---- 5. DuckDB resources 显式注入 + 产物校验（R05：配置已迁
// .github/release-matrix.json，守卫解析 JSON 而非在 release.yml 里
// 找字符串；release.yml 只校验它确实消费 matrix）----
const EXPECTED_MATRIX = [
  { target: 'aarch64-apple-darwin', os: 'macos-15-intel',
    dir: 'vendor/duckdb/macos-arm64', lib: 'libduckdb.dylib', bundles: 'dmg,app' },
  { target: 'x86_64-apple-darwin', os: 'macos-15-intel',
    dir: 'vendor/duckdb/macos-x64', lib: 'libduckdb.dylib', bundles: 'dmg,app' },
  { target: 'x86_64-pc-windows-msvc', os: 'windows-latest',
    dir: 'vendor/duckdb/windows-x64', lib: 'duckdb.dll', bundles: 'msi,nsis' },
  { target: 'x86_64-unknown-linux-gnu', os: 'ubuntu-22.04',
    dir: 'vendor/duckdb/linux-x64', lib: 'libduckdb.so', bundles: 'appimage,deb' },
]
const matrixRel = '.github/release-matrix.json'
if (tracked && !tracked.has(matrixRel))
  fail(`${matrixRel} 未入库（git ls-files 无此文件，CI checkout 后 plan job 读不到）`)
let matrix = null
try {
  matrix = JSON.parse(fs.readFileSync(path.join(ROOT, matrixRel), 'utf8'))
} catch (e) { fail(`${matrixRel} 读取/解析失败：${e.message}`) }
const include = Array.isArray(matrix?.include) ? matrix.include : []
if (matrix && include.length !== EXPECTED_MATRIX.length)
  fail(`${matrixRel} include 必须恰 ${EXPECTED_MATRIX.length} 个平台，实际 ${include.length}`)
for (const exp of EXPECTED_MATRIX) {
  const row = include.find((x) => x?.target === exp.target)
  if (!row) { fail(`${matrixRel} 缺少目标 ${exp.target}`); continue }
  if (row.os !== exp.os) fail(`${exp.target} os 应为 ${exp.os}，实际 ${row.os}`)
  if (row.duckdb_dir !== exp.dir)
    fail(`${exp.target} duckdb_dir 应为 ${exp.dir}，实际 ${row.duckdb_dir}`)
  if (!row.duckdb_asset) fail(`${exp.target} 缺少 duckdb_asset`)
  if (row.bundles !== exp.bundles)
    fail(`${exp.target} bundles 应为 ${exp.bundles}，实际 ${row.bundles}`)
  const args = String(row.tauri_args || '')
  if (!args.includes(`--target ${exp.target}`))
    fail(`${exp.target} tauri_args 缺少 --target ${exp.target}`)
  // --config '<json>' 必须把本平台 DuckDB 库映射为包内同名资源
  const cfgMatch = args.match(/--config\s+'([^']+)'/)
  let resources = null
  try { resources = cfgMatch && JSON.parse(cfgMatch[1])?.bundle?.resources }
  catch { /* 下方统一报 */ }
  if (!resources || typeof resources !== 'object') {
    fail(`${exp.target} tauri_args 缺少可解析的 --config bundle.resources`)
  } else {
    const wantKey = `../${exp.dir}/${exp.lib}`
    if (resources[wantKey] !== exp.lib)
      fail(`${exp.target} resources 必须含 "${wantKey}": "${exp.lib}"，实际 ${JSON.stringify(resources)}`)
    // 其它平台的同名库只能以 null 排除，不许映射进包（串平台库）
    for (const [k, v] of Object.entries(resources))
      if (k !== wantKey && v !== null)
        fail(`${exp.target} resources 含非本平台映射 ${k}: ${v}`)
  }
}
// release.yml 必须真消费 matrix（plan 读 JSON、build 用 matrix 字段），
// 而不是守卫查了 JSON、流水线却另写一份
for (const needle of [matrixRel, 'fromJSON(needs.plan.outputs.matrix)',
  '${{ matrix.tauri_args }}', '${{ matrix.duckdb_dir }}',
  '${{ matrix.duckdb_asset }}', '${{ matrix.target }}']) {
  if (!release.includes(needle))
    fail(`release.yml 未消费 ${needle}（matrix 配置与流水线脱节）`)
}
if (!release.includes('校验 DuckDB 库已打进产物')) {
  fail('release.yml 缺少 DuckDB 产物校验步骤（四平台）')
}

// ---- 6. cargo 编译应用前 frontend/dist 占位 ----
for (const name of ['ci.yml', 'test.yml']) {
  const text = fs.readFileSync(path.join(wfDir, name), 'utf8')
  const distIdx = text.indexOf('frontend/dist/index.html')
  const cargoIdx = text.search(/cargo (?:check|test)[^\n]*(?:lmdesk-app|--workspace)/)
  if (cargoIdx >= 0 && (distIdx < 0 || distIdx > cargoIdx)) {
    fail(`${name} cargo 编译 lmdesk-app 前缺少 frontend/dist/index.html 占位步骤（generate_context! 会 panic）`)
  }
}

// ---- 7. macOS ad-hoc 临时签名内置 ----
try {
  const conf = JSON.parse(fs.readFileSync(path.join(ROOT, 'src-tauri/tauri.conf.json'), 'utf8'))
  const identity = conf?.bundle?.macOS?.signingIdentity
  if (identity !== '-')
    fail(`tauri.conf.json bundle.macOS.signingIdentity 应为 "-"（ad-hoc 临时签名），实际 ${JSON.stringify(identity)}；改回 null 产物会报已损坏`)
  const ent = conf?.bundle?.macOS?.entitlements
  if (!ent || !fs.existsSync(path.join(ROOT, 'src-tauri', ent)))
    fail(`tauri.conf.json bundle.macOS.entitlements 指向的文件不存在: ${ent}`)
} catch (e) { fail(`tauri.conf.json 读取/解析失败：${e.message}`) }
if (!release.includes('校验 macOS 应用签名') || !release.includes('codesign --verify'))
  fail('release.yml 缺少 macOS 签名校验步骤（codesign --verify），ad-hoc 未生效会静默发坏包')

if (errors.length) {
  console.error('打包防复发守卫失败：')
  for (const e of errors) console.error(' - ' + e)
  process.exit(1)
}
console.log('打包防复发守卫通过：引用文件入库、空证书不签名、版本守卫跨平台、双平台 cargo check、DuckDB matrix resources 显式注入与产物校验、frontend/dist 占位、macOS ad-hoc 签名内置齐全')
