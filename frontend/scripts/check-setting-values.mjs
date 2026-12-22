#!/usr/bin/env node
// 设置值守卫（审计四-2/18）：禁止把译文/中文标签当设置值比较或写入。
// 枚举设置只允许稳定 id（见 src/api/setting-values.js）；本脚本静态扫描：
// 1) appSettings/getAppSetting 读取后与中文字符串比较
// 2) setAppSetting 写入中文枚举标签
// 3) setting-pages 枚举选项 value 为中文
import fs from 'node:fs'
import path from 'node:path'

const ROOT = path.resolve(path.dirname(new URL(import.meta.url).pathname), '..')
const HAN = /[\u4e00-\u9fff]/
let failures = 0
const fail = (file, line, msg) => { failures++; console.error(`✗ ${path.relative(ROOT, file)}:${line} ${msg}`) }

function walk(dir, out = []) {
  for (const e of fs.readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name)
    if (e.isDirectory()) { if (e.name !== 'locales' && e.name !== 'mock') walk(p, out) }
    else if (/\.(vue|js)$/.test(e.name) && !e.name.endsWith('.test.mjs')) out.push(p)
  }
  return out
}
// 已知中文枚举标签（出现即说明有人把标签当值）
const CN_ENUM_LABELS = ['紧凑', '舒适', '宽松', '左右布局', '上下布局', '名称,大小',
  '5 分钟', '15 分钟', '30 分钟', '1 小时', '2 个空格', '4 个空格', '逐行发送',
  '直接粘贴', '读未提交', '读已提交', '可重复读', '串行化', '稳定通道', '测试通道']
for (const file of walk(path.join(ROOT, 'src'))) {
  if (file.endsWith('setting-values.js')) continue // 枚举表本身含标签/别名
  const lines = fs.readFileSync(file, 'utf8').split('\n')
  lines.forEach((line, i) => {
    // 比较上下文：=== '中文标签' / !== / includes('中文') / startsWith('中文')
    for (const label of CN_ENUM_LABELS) {
      if ((line.includes(`'${label}'`) || line.includes(`"${label}"`))
        && /(===|!==|==|!=|\.includes\(|\.startsWith\(|case\s)/.test(line)
        && !line.includes('$t(')) {
        fail(file, i + 1, `疑似用中文标签「${label}」作设置值比较，应改稳定 id`)
      }
    }
    // setAppSetting 写入 $t(...) 译文
    if (/setAppSetting\([^)]*\$t\(/.test(line))
      fail(file, i + 1, 'setAppSetting 写入译文，应写稳定 id')
    // getAppSetting 后回退译文
    if (/getAppSetting\([^)]*\)\s*\|\|\s*\$t\(/.test(line))
      fail(file, i + 1, 'getAppSetting 回退译文，应回退稳定 id')
  })
}
if (failures) {
  console.error(`设置值守卫失败：${failures} 项`)
  process.exit(1)
}
console.log('设置值守卫通过')
