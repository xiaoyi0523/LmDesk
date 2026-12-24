// 回归：@click="run" 这类裸绑定会把 MouseEvent 当第一个参数传进去，
// run(sqlText = sql.value) 的默认参数只在 undefined 时生效，事件对象
// 被当 SQL 执行导致按钮点了没反应。同类写法（带参函数裸绑原生事件）
// 必须写成 @click="run()" 显式无参调用，或把参数写明。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, readdirSync } from 'node:fs'
import { join } from 'node:path'
import { fileURLToPath } from 'node:url'

const srcDir = fileURLToPath(new URL('./', import.meta.url))
const NATIVE_EVENTS = new Set(['click', 'change', 'input', 'submit', 'keydown',
  'keyup', 'focus', 'blur', 'scroll', 'wheel', 'paste', 'drop', 'dragover',
  'mousedown', 'mouseup', 'mousemove', 'mouseleave', 'pointerdown',
  'pointermove', 'pointerup', 'pointercancel', 'contextmenu', 'dblclick'])
const EVENT_PARAMS = new Set(['e', 'ev', 'evt', 'event'])

function vueFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap(ent =>
    ent.isDirectory() ? vueFiles(join(dir, ent.name))
      : ent.name.endsWith('.vue') ? [join(dir, ent.name)] : [])
}

// 本文件内定义的函数：function name(params) / const name = (params) =>
function localDefs(text) {
  const defs = new Map()
  for (const m of text.matchAll(/(?:async\s+)?function\s+([A-Za-z_$][\w$]*)\s*\(([^)]*)\)/g))
    defs.set(m[1], m[2].trim())
  for (const m of text.matchAll(/const\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s*)?\(([^)]*)\)\s*=>/g))
    if (!defs.has(m[1])) defs.set(m[1], m[2].trim())
  for (const m of text.matchAll(/const\s+([A-Za-z_$][\w$]*)\s*=\s*(?:async\s+)?([A-Za-z_$][\w$]*)\s*=>/g))
    if (!defs.has(m[1])) defs.set(m[1], m[2].trim())
  return defs
}

test('原生事件裸绑定不得指向带非事件参数的函数', () => {
  const bad = []
  for (const file of vueFiles(srcDir)) {
    const text = readFileSync(file, 'utf8')
    const defs = localDefs(text)
    for (const m of text.matchAll(/@([\w-]+)(?:\.[\w]+)*\s*=\s*"([A-Za-z_$][\w$]*)"/g)) {
      const [, ev, name] = m
      if (!NATIVE_EVENTS.has(ev) || !defs.has(name)) continue
      const first = defs.get(name).split(',')[0].split('=')[0].trim()
      if (first && !EVENT_PARAMS.has(first) && !first.startsWith('{') && !first.startsWith('['))
        bad.push(`${file.slice(srcDir.length)} @${ev}="${name}" 定义为 ${name}(${defs.get(name)})`)
    }
  }
  assert.deepEqual(bad, [],
    `以下裸绑定会把事件对象当参数传入，请改成显式调用：\n${bad.join('\n')}`)
})

test('查询运行/重试等按钮显式传参', () => {
  const read = p => readFileSync(join(srcDir, p), 'utf8')
  // 运行全部/运行：无参调用走默认 SQL，不能把点击事件当 SQL
  for (const p of ['components/batch2/MysqlView.vue',
    'components/batch3/PostgresqlView.vue', 'components/batch3/DuckdbView.vue'])
    assert.match(read(p), /@click="run\(\)"/, p)
  assert.equal(read('components/batch2/DbGenericView.vue')
    .match(/@click="run\(\)"/g).length, 2)
  // 连接失败重试：显式 force 刷新缓存，不靠事件对象真值蒙混
  for (const p of ['components/batch2/MysqlView.vue',
    'components/batch2/DbGenericView.vue'])
    assert.match(read(p), /@click="connectReal\(true\)"/, p)
  // 默认参数型：打开容器详情用选中行、添加节点用默认动作
  assert.match(read('components/monitor/MonitorProcesses.vue'),
    /@click="openContainer\(\)"/)
  assert.match(read('components/schedule/AutomationCenter.vue'),
    /@click="addNode\(\)"/)
})
