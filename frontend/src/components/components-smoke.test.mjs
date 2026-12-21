// node --test src/components/components-smoke.test.mjs
// 核心组件冒烟：全部 SFC 可被 Vue 编译器解析/编译（script setup + template），
// CanvasGrid 的 props/emits 契约，registry 懒加载映射指向的文件真实存在。
// 不挂载 DOM（Canvas 绘制依赖浏览器），数据处理逻辑由 utils 测试覆盖
// （db-features 转置/分组、sql-complete 等）。
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync, existsSync, readdirSync } from 'node:fs'
import { join, dirname } from 'node:path'
import { fileURLToPath } from 'node:url'
import { parse, compileScript, compileTemplate } from 'vue/compiler-sfc'

const SRC = join(dirname(fileURLToPath(import.meta.url)), '..')
function vueFiles(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap(e =>
    e.isDirectory() ? vueFiles(join(dir, e.name))
      : e.name.endsWith('.vue') ? [join(dir, e.name)] : [])
}

test('全部 .vue 组件 script+template 编译无错误', () => {
  const files = vueFiles(SRC)
  assert.ok(files.length >= 50, `组件数异常: ${files.length}`)
  const failures = []
  for (const file of files) {
    const source = readFileSync(file, 'utf8')
    const { descriptor, errors } = parse(source, { filename: file })
    if (errors.length) { failures.push(`${file}: ${errors[0].message}`); continue }
    try {
      const script = descriptor.scriptSetup
        ? compileScript(descriptor, { id: file })
        : null
      if (descriptor.template) {
        const tpl = compileTemplate({
          source: descriptor.template.content,
          filename: file,
          id: file,
          compilerOptions: { bindingMetadata: script?.bindings },
        })
        if (tpl.errors.length) failures.push(`${file}: ${tpl.errors[0].message}`)
      }
    } catch (e) {
      failures.push(`${file}: ${e.message}`)
    }
  }
  assert.deepEqual(failures, [])
})

function findCallArgKeys(ast, calleeName) {
  let keys = null
  const walk = (node) => {
    if (!node || typeof node !== 'object' || keys) return
    if (node.type === 'CallExpression' && node.callee?.name === calleeName) {
      const arg = node.arguments[0]
      if (arg?.type === 'ObjectExpression')
        keys = arg.properties.map(p => p.key.name ?? p.key.value)
      else if (arg?.type === 'ArrayExpression')
        keys = arg.elements.map(e => e.value)
      return
    }
    for (const v of Object.values(node)) {
      if (Array.isArray(v)) v.forEach(walk)
      else if (v && typeof v === 'object' && v.type) walk(v)
    }
  }
  walk(ast)
  return keys
}

test('CanvasGrid 契约：columns/rows 必备 props 与核心 emits', () => {
  const file = join(SRC, 'components/shared/CanvasGrid.vue')
  const { descriptor, errors } = parse(readFileSync(file, 'utf8'), { filename: file })
  assert.deepEqual(errors, [])
  const compiled = compileScript(descriptor, { id: file })
  const props = Object.keys(compiled.bindings)
    .filter(k => compiled.bindings[k] === 'props')
  for (const p of ['columns', 'rows', 'selectable', 'rowNumber', 'rowHeight',
    'sortable', 'sortKey', 'selectedIndexes', 'lockedCols'])
    assert.ok(props.includes(p), `缺 prop ${p}`)
  const emits = findCallArgKeys(compiled.scriptSetupAst, 'defineEmits')
  for (const e of ['row-click', 'row-dblclick', 'row-contextmenu', 'selection'])
    assert.ok(emits.includes(e), `缺 emit ${e}`)
})

test('registry 懒加载映射：名称不重复且文件存在', () => {
  const source = readFileSync(join(SRC, 'registry.js'), 'utf8')
  const entries = [...source.matchAll(/(\w+): \(\) => import\('(\.[^']+)'\)/g)]
  assert.ok(entries.length >= 25, `注册组件数异常: ${entries.length}`)
  const names = entries.map(e => e[1])
  assert.equal(new Set(names).size, names.length)
  for (const [, name, rel] of entries)
    assert.ok(existsSync(join(SRC, rel)), `${name} -> ${rel} 不存在`)
})
