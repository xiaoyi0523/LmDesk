// RedisView Canvas 键网格与详情小表列定义（原 RedisView.vue 内联拆出，数值逐字保留）。
import { computed } from 'vue'
import { t as $t } from '../../locales/index.js'

export function useRedisGrid({ pageRows, checked, collapsedDirs, typeChip, expireAt, valuePreview, hashRows, current, members, zsetRows, inspect, fmtBytes }) {
  const keySelIdx = computed(() => pageRows.value.map((r, i) => r.kind === 'key' && checked.value.has(r.k.key) ? i : -1).filter(i => i >= 0))
  const keyGridCols = [
    { key: 'name', title: $t('名称'), width: 290, format: row => row.kind === 'dir'
        ? { text: row.name + ' (' + row.count + ')', icons: [
            { name: collapsedDirs.value.has(row.name) ? 'mdi-chevron-right' : 'mdi-chevron-down', size: 15 },
            { name: 'mdi-folder', color: '#E8B93C', size: 16 }] }
        : { text: row.label, mono: true, indent: row.child ? 18 : 0,
            icons: [{ name: 'mdi-key-outline', color: '#E8A13C', size: 15 }] } },
    { key: 'type', title: $t('类型'), width: 120, format: row => { const t = row.kind === 'dir' ? 'dir' : row.k.type
        const chip = typeChip[t] || typeChip.none; return { text: t, chip: { bg: chip[0], fg: chip[1], h: 20 } } } },
    { key: 'ttl', title: 'TTL', width: 130, mono: true, format: row => row.kind === 'dir' ? { text: '-', muted: true }
        : { text: row.k.ttl == null || row.k.ttl < 0 ? '-' : String(row.k.ttl) } },
    { key: 'expire', title: $t('过期时间'), width: 150, mono: true, format: row => ({ text: row.kind === 'dir' ? '-' : expireAt(row.k), muted: true }) },
    { key: 'size', title: $t('内存'), width: 120, mono: true, format: row => row.kind === 'dir' ? { text: '-', muted: true } : { text: row.k.size } },
    { key: 'value', title: $t('值'), width: 360, mono: true, format: row => row.kind === 'dir' ? { text: '-', muted: true } : { text: valuePreview(row.k) } },
  ]

  // ---- 详情小表 Canvas（原 kv-table 数值：表头 30 / 行 32 / pad 6 / 边框） ----
  const kvH = n => 30 + Math.max(1, Math.min(n || 0, 10)) * 32
  const opCol = icon => ({ key: '_op', title: '', width: 40, sortable: false, editable: false,
    format: () => ({ text: '', icons: [{ name: icon, size: 14 }] }) })
  const hashCols = [
    { key: 'field', title: $t('字段'), mono: true },
    { key: 'value', title: $t('值'), mono: true },
    opCol('mdi-minus'),
  ]
  function onHashEdit({ index, key, value }) { if (hashRows.value[index]) hashRows.value[index][key] = value }
  const memberCols = computed(() => [
    { key: 'idx', title: current.value?.type === 'list' ? $t('下标') : '#', width: 56, mono: true, editable: false,
      format: r => ({ text: String(r.idx), muted: true, mono: true }) },
    { key: 'member', title: $t('成员'), mono: true },
    opCol('mdi-minus'),
  ])
  const memberRows = computed(() => members.value.map((m, i) => ({ idx: i, member: m })))
  function onMemberEdit({ index, value }) { members.value[index] = value }
  const streamCols = [
    { key: 'id', title: 'ID', width: 190, mono: true, format: r => ({ text: r.id, muted: true, mono: true }) },
    { key: 'fields', title: $t('字段'), mono: true,
      format: r => ({ text: (r.fields || []).map(fv => fv[0] + ' = ' + fv[1]).join(' · '), mono: true }) },
    opCol('mdi-delete-outline'),
  ]
  const zsetCols = [
    { key: 'member', title: $t('成员'), mono: true },
    { key: 'score', title: $t('分数'), width: 130, mono: true },
    opCol('mdi-minus'),
  ]
  function onZsetEdit({ index, key, value }) {
    const row = zsetRows.value[index]; if (!row) return
    row[key] = key === 'score' ? (Number(value) || 0) : value
  }
  const inspectCols = [
    { key: 'k1', title: '', width: 90, format: r => ({ text: r.k1, muted: true }) },
    { key: 'v1', title: '', mono: true },
    { key: 'k2', title: '', width: 110, format: r => ({ text: r.k2, muted: true }) },
    { key: 'v2', title: '', mono: true },
  ]
  const inspectRows = computed(() => !inspect.value ? [] : [
    { k1: $t('类型'), v1: inspect.value.type, k2: $t('编码'), v2: inspect.value.encoding || '-' },
    { k1: $t('内存'), v1: inspect.value.memory_bytes == null ? '-' : fmtBytes(inspect.value.memory_bytes),
      k2: $t('DUMP 大小'), v2: inspect.value.dump_size == null ? '-' : fmtBytes(inspect.value.dump_size) },
  ])
  return { keySelIdx, keyGridCols, kvH, hashCols, onHashEdit, memberCols, memberRows, onMemberEdit, streamCols, zsetCols, onZsetEdit, inspectCols, inspectRows }
}
