// AutomationCenter DAG 编排：初始编排与 SVG 布局（由 AutomationCenter.vue 内联拆出）。
import { computed } from 'vue'
import { validateDagLocal } from '../../api/automation.js'

export function defaultDag() {
  return { nodes: [
    { id: 'n1', action: 'backup_db', target_type: 'database', timeout_secs: 600,
      approval: false, parallel_group: '', rollback: '', subtask_id: '',
      target_asset_id: '', join_policy: 'all' },
    { id: 'n2', action: 'notify', target_type: 'any', timeout_secs: 60,
      approval: false, parallel_group: '', rollback: '', subtask_id: '',
      target_asset_id: '', join_policy: 'all' },
  ], edges: [{ from: 'n1', to: 'n2', condition: 'success' }] }
}

export function useDagSvgLayout({ dag, actions }) {
  const svgLayout = computed(() => {
    const { layers } = validateDagLocal(dag)
    const pos = new Map()
    layers.forEach((layer, li) => layer.forEach((id, ni) =>
      pos.set(id, { id, x: 16 + li * 176, y: 16 + ni * 64,
        label: actions.value.find(a => a.id ===
          dag.nodes.find(n => n.id === id)?.action)?.label || '' })))
    dag.nodes.forEach((n, i) => { if (!pos.has(n.id))
      pos.set(n.id, { id: n.id, x: 16, y: 16 + i * 64, label: n.action }) })
    return pos
  })
  const svgNodes = computed(() => [...svgLayout.value.values()])
  const svgLines = computed(() => dag.edges.flatMap(e => {
    const a = svgLayout.value.get(e.from), b = svgLayout.value.get(e.to)
    return a && b ? [{ x1: a.x + 130, y1: a.y + 20, x2: b.x, y2: b.y + 20 }] : []
  }))
  const svgSize = computed(() => ({
    w: Math.max(320, ...svgNodes.value.map(p => p.x + 146)),
    h: Math.max(120, ...svgNodes.value.map(p => p.y + 56)) }))
  return { svgLayout, svgNodes, svgLines, svgSize }
}
