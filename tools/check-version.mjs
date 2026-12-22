#!/usr/bin/env node
// 版本号同步守卫（审计四-13）：tag / tauri.conf / Cargo workspace /
// frontend package 四处一致；--set x.y.z 一键同步三处文件（tag 由发布打）。
// 用法: node tools/check-version.mjs [--tag v0.1.0] [--set 0.2.0]
import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

const ROOT = path.resolve(path.dirname(fileURLToPath(import.meta.url)), '..')
const files = {
  tauri: path.join(ROOT, 'src-tauri/tauri.conf.json'),
  cargo: path.join(ROOT, 'Cargo.toml'),
  frontend: path.join(ROOT, 'frontend/package.json'),
}
function readVersions() {
  const tauri = JSON.parse(fs.readFileSync(files.tauri, 'utf8')).version
  const cargoText = fs.readFileSync(files.cargo, 'utf8')
  const cargo = cargoText.match(/\[workspace\.package\][\s\S]*?\nversion\s*=\s*"([^"]+)"/)?.[1]
  const frontend = JSON.parse(fs.readFileSync(files.frontend, 'utf8')).version
  return { tauri, cargo, frontend }
}
const args = process.argv.slice(2)
const setIdx = args.indexOf('--set')
if (setIdx >= 0) {
  const v = args[setIdx + 1]?.replace(/^v/, '')
  if (!/^\d+\.\d+\.\d+(-[\w.]+)?$/.test(v || '')) {
    console.error('版本号格式应为 x.y.z[-pre]'); process.exit(1)
  }
  const conf = JSON.parse(fs.readFileSync(files.tauri, 'utf8'))
  conf.version = v
  fs.writeFileSync(files.tauri, JSON.stringify(conf, null, 2) + '\n')
  let cargoText = fs.readFileSync(files.cargo, 'utf8')
  cargoText = cargoText.replace(/(\[workspace\.package\][\s\S]*?\nversion\s*=\s*")[^"]+(")/, `$1${v}$2`)
  fs.writeFileSync(files.cargo, cargoText)
  const pkg = JSON.parse(fs.readFileSync(files.frontend, 'utf8'))
  pkg.version = v
  fs.writeFileSync(files.frontend, JSON.stringify(pkg, null, 2) + '\n')
  console.log(`已同步版本到 ${v}（tauri.conf / Cargo workspace / frontend package）`)
}
const versions = readVersions()
console.log('版本：', versions)
const uniq = new Set(Object.values(versions))
let ok = uniq.size === 1 && !uniq.has(undefined)
const tagIdx = args.indexOf('--tag')
if (tagIdx >= 0) {
  const tag = args[tagIdx + 1]?.replace(/^v/, '')
  if (tag !== versions.tauri) {
    console.error(`✗ tag ${args[tagIdx + 1]} 与工程版本 ${versions.tauri} 不一致`)
    ok = false
  }
}
if (!ok) {
  console.error('✗ 版本号不一致，请运行 node tools/check-version.mjs --set <版本> 同步')
  process.exit(1)
}
console.log('版本守卫通过')
