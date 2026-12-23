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
if (!/cargo check[^\n]*(--workspace|lmdesk-app)/.test(test)) {
  fail('test.yml 缺少全应用 cargo check -p lmdesk-app（cfg 平台代码打包前须编译检查）')
}

// ---- 5. DuckDB resources 显式注入 + 产物校验 ----
// 平台矩阵在 .github/release-matrix.json（单平台打包动态生成），一并检查
const matrixPath = path.join(ROOT, '.github/release-matrix.json')
const matrix = fs.existsSync(matrixPath) ? fs.readFileSync(matrixPath, 'utf8') : ''
const releaseAll = release + matrix
for (const lib of ['macos-arm64/libduckdb.dylib', 'macos-x64/libduckdb.dylib',
  'windows-x64/duckdb.dll', 'linux-x64/libduckdb.so']) {
  if (!releaseAll.includes(`--config`) || !releaseAll.includes(`../vendor/duckdb/${lib}`)) {
    fail(`release.yml/release-matrix.json 缺少 ${lib} 的显式 --config resources 注入`)
  }
}
if ((releaseAll.match(/--config/g) || []).length < 4) {
  fail('四平台 tauri_args 必须各带 --config 注入 DuckDB resources')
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

if (errors.length) {
  console.error('打包防复发守卫失败：')
  for (const e of errors) console.error(' - ' + e)
  process.exit(1)
}
console.log('打包防复发守卫通过：引用文件入库、空证书不签名、版本守卫跨平台、双平台 cargo check、DuckDB resources 显式注入与产物校验、frontend/dist 占位齐全')
