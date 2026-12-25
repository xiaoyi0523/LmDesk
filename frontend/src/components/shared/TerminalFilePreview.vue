<template>
  <div class="terminal-file-frame">
    <div class="terminal-split">
      <!-- 左：SSH 终端预览 -->
      <div class="term-pane">
        <div class="term-card">
          <div class="terminal-mock" :class="{ striped: cfg.striped, 'no-highlight': !cfg.highlight }" :style="mockStyle">
            <div v-for="(line, i) in lines" :key="i" class="term-line">
              <template v-for="(seg, j) in line" :key="j">
                <span v-if="seg.cursor" class="cursor" aria-hidden="true"></span>
                <span v-else :class="seg.c">{{ seg.t }}</span>
              </template>
            </div>
          </div>
        </div>
      </div>

      <!-- 分隔条（参考实现可拖动的 middle-fold-btn） -->
      <div class="split-divider">
        <span class="drag-handle"><span class="mdi mdi-chevron-right" aria-hidden="true"></span></span>
      </div>

      <!-- 右：远程文件预览 -->
      <div class="file-pane">
        <div class="file-browser">
          <div class="browser-toolbar">
            <div class="tool-left">
              <span class="tool-btn" :title="$t('返回')"><span class="mdi mdi-chevron-left" aria-hidden="true"></span></span>
              <span class="tool-btn" :title="$t('刷新')"><span class="mdi mdi-refresh" aria-hidden="true"></span></span>
            </div>
            <div class="path-box">{{ path }}</div>
            <div class="tool-right">
              <span class="tool-btn" :title="$t('搜索')"><span class="mdi mdi-magnify" aria-hidden="true"></span></span>
              <span class="tool-btn" :title="$t('历史')"><span class="mdi mdi-clock-outline" aria-hidden="true"></span></span>
            </div>
          </div>
          <div class="total-info">{{ totalInfo }}</div>
          <div class="rule"></div>
          <div class="file-table-wrap">
            <div class="file-table">
              <div class="file-head" :style="gridStyle">
                <span v-for="c in columns" :key="c.key" class="head-cell">
                  <span class="head-label">{{ $t(c.label || '') }}</span>
                  <span class="sort-mark mdi mdi-unfold-more-horizontal" aria-hidden="true"></span>
                </span>
              </div>
              <div v-for="(f, i) in visibleFiles" :key="f.name" class="file-row"
                   :class="{ alt: i % 2 === 1 }" :style="gridStyle">
                <span class="cell cell-name">
                  <span class="file-icon">
                    <span class="mdi" :class="fileIcon(f)" :style="{ color: iconColor(f) }" aria-hidden="true"></span>
                    <span v-if="f.link" class="link-badge mdi mdi-link-variant" aria-hidden="true"></span>
                  </span>
                  <span class="file-name">{{ f.name }}</span>
                </span>
                <span v-for="c in dataColumns" :key="c.key" class="cell">{{ f[c.key] }}</span>
              </div>
              <div class="file-filler"></div>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup>
// 设置 → 外观 → 终端：照参考实现设置页的「SSH 终端 + 远程文件」分栏预览实现。
// 纯展示组件：终端字体/字号/行高/间距、高亮增强、条纹背景、远程文件显示列、显示隐藏文件会随设置实时变化。
import { computed } from 'vue'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  settings: { type: Object, default: () => ({}) },
})
const cfg = computed(() => props.settings || {})
const path = '/srv/app'

/* 终端模拟输出配色对齐参考实现：提示符用户/主机绿、路径蓝、命令默认、选项橙、
   ls 输出时间绿、普通文件权限橙、目录/软链蓝、可执行文件绿、其余默认。 */
const P = t => ({ t, c: 'tok-prompt' })
const X = t => ({ t, c: 'tok-punct' })
const B = t => ({ t, c: 'tok-path' })
const K = t => ({ t, c: 'tok-cmd' })
const O = t => ({ t, c: 'tok-out' })
const G = t => ({ t, c: 'tok-ok' })
const F = t => ({ t, c: 'tok-flag' })
const W = t => ({ t, c: 'tok-warn' })
const lines = [
  [B('$ '), K('ssh root@prod-web-01')],
  [O('Welcome to Ubuntu 22.04.4 LTS (GNU/Linux 5.15.0-105-generic x86_64)')],
  [P('root@prod-web-01'), X(':'), B('~'), B('$ '), K('cd '), B('/srv/app')],
  [P('root@prod-web-01'), X(':'), B('/srv/app'), B('# '), K('ls '), F('-al')],
  [O('total 28')],
  [O('drwxr-xr-x  4 root root 4096 May 15 '), G('10:20'), O(' '), B('.')],
  [O('drwxr-xr-x  3 root root 4096 May 15 '), G('10:18'), O(' '), B('..')],
  [F('-rw-------'), O('  1 root root  256 May 15 '), G('10:17'), O(' .env')],
  [O('drwxr-xr-x  2 root root 4096 May 15 '), G('10:15'), O(' '), B('dist')],
  [O('drwxr-xr-x  2 root root 4096 May 15 '), G('10:16'), O(' '), B('logs')],
  [F('-rw-r--r--'), O('  1 root root 1.3K May 15 '), G('10:18'), O(' package.json')],
  [F('-rwxr-xr-x'), O('  1 root root  842 May 15 '), G('10:18'), O(' '), G('deploy.sh')],
  [F('-rw-r--r--'), O('  1 root root 512K May 15 '), G('10:19'), O(' app.log')],
  [O('lrwxrwxrwx  1 root root   12 May 15 '), G('10:20'), O(' '), B('current'), O(' -> '), B('dist')],
  [P('root@prod-web-01'), X(':'), B('/srv/app'), B('# '), K('tail '), F('-f '), B('logs/app.log')],
  [G('[INFO]'), O(' 2024-05-15 10:24:32 server listening on :8080')],
  [G('[INFO]'), O(' 2024-05-15 10:24:33 connected to database')],
  [W('[WARN]'), O(' 2024-05-15 10:24:38 slow query 812ms')],
  [P('root@prod-web-01'), X(':'), B('/srv/app'), B('# '), { cursor: true }],
]

const fontSizePx = computed(() => {
  const n = parseFloat(cfg.value.fontSize)
  return Number.isFinite(n) ? Math.min(28, Math.max(8, n)) : 12
})
const lineHeightPx = computed(() => {
  const v = Number(cfg.value.lineHeight)
  const lh = Number.isFinite(v) && v >= 0.3 ? Math.min(4, v) : 1
  return Math.max(18, Math.round(fontSizePx.value * (1.2 + lh * 0.8)))
})
const spacingPx = computed(() => {
  const v = Number(cfg.value.spacing)
  return Number.isFinite(v) ? Math.min(10, Math.max(-2, v)) : 0
})
const mockStyle = computed(() => ({
  '--pv-term-font': cfg.value.font || 'monospace',
  '--pv-term-size': `${fontSizePx.value}px`,
  '--pv-term-line': `${lineHeightPx.value}px`,
  '--pv-term-spacing': `${spacingPx.value}px`,
}))

/* 远程文件列的展示顺序与可选值一一对应（值为「名称,大小」这样的逗号列表） */
const COLUMN_DEFS = {
  name: { key: 'name', label: $t('名称'), width: 'minmax(0, 1fr)' },
  size: { key: 'size', label: $t('大小'), width: '64px' },
  modified: { key: 'mtime', label: $t('修改时间'), width: '126px' },
  permissions: { key: 'mode', label: $t('权限'), width: '92px' },
  owner: { key: 'owner', label: $t('所有者'), width: '90px' },
}
const columns = computed(() => {
  const picked = String(cfg.value.columns || 'name,size').split(',').map(s => s.trim())
    .map(name => COLUMN_DEFS[name]).filter(Boolean)
  const list = picked.length ? picked : [COLUMN_DEFS.name, COLUMN_DEFS.size]
  return list.some(c => c.key === 'name') ? list : [COLUMN_DEFS.name, ...list]
})
const dataColumns = computed(() => columns.value.filter(c => c.key !== 'name'))
const gridStyle = computed(() => ({ gridTemplateColumns: columns.value.map(c => c.width).join(' ') }))

/* 文件列表 mock，名称 / 大小 / 图标与预览截图一致；.env 受「显示隐藏文件」控制 */
const files = [
  { name: '..', dir: true, size: '-', bytes: 0, mtime: '', mode: 'drwxr-xr-x', owner: 'root root' },
  { name: 'dist', dir: true, size: '0B', bytes: 0, mtime: '2024-05-15 10:15', mode: 'drwxr-xr-x', owner: 'root root' },
  { name: 'logs', dir: true, size: '0B', bytes: 0, mtime: '2024-05-15 10:16', mode: 'drwxr-xr-x', owner: 'root root' },
  { name: 'deploy.sh', dir: false, size: '842B', bytes: 842, mtime: '2024-05-15 10:18', mode: '-rwxr-xr-x', owner: 'root root', exe: true },
  { name: 'app.log', dir: false, size: '512KB', bytes: 524288, mtime: '2024-05-15 10:19', mode: '-rw-r--r--', owner: 'root root' },
  { name: 'package.json', dir: false, size: '1.3KB', bytes: 1200, mtime: '2024-05-15 10:18', mode: '-rw-r--r--', owner: 'root root' },
  { name: '.env', dir: false, size: '256B', bytes: 256, mtime: '2024-05-15 10:17', mode: '-rw-r--r--', owner: 'root root', hidden: true },
  { name: 'current', dir: false, size: '12B', bytes: 12, mtime: '2024-05-15 10:20', mode: 'lrwxrwxrwx', owner: 'root root', link: true },
]
const showHidden = computed(() => cfg.value.showHidden !== false)
const visibleFiles = computed(() => files.filter(f => f.name === '..' || showHidden.value || !f.hidden))
const stats = computed(() => {
  const list = visibleFiles.value.filter(f => f.name !== '..')
  return {
    fileCount: list.filter(f => !f.dir).length,
    dirCount: list.filter(f => f.dir).length,
    bytes: list.reduce((n, f) => n + (f.bytes || 0), 0),
  }
})
const totalInfo = computed(() => {
  const s = stats.value
  return $t('共 {0} 个文件，{1} 个文件夹，{2}', [s.fileCount, s.dirCount, formatSize(s.bytes)])
})
function formatSize(n) {
  if (!n) return '0B'
  if (n >= 1024 * 1024) { const v = n / 1024 / 1024; return (v % 1 ? v.toFixed(1) : v) + 'MB' }
  if (n >= 1024) { const v = n / 1024; return (v % 1 ? v.toFixed(1) : v) + 'KB' }
  return n + 'B'
}
function fileIcon(f) {
  if (f.dir) return 'mdi-folder'
  if (f.link || f.exe) return 'mdi-file-cog-outline'
  if (f.hidden) return 'mdi-file-outline'
  return 'mdi-file-document-outline'
}
/* 文件图标配色取自参考实现：文件夹黄 / 可执行绿 / 文档蓝 / 未知浅灰蓝 */
function iconColor(f) {
  if (f.dir) return 'var(--pv-icon-folder)'
  if (f.link || f.exe) return 'var(--pv-icon-exec)'
  if (f.hidden) return 'var(--pv-icon-unknown)'
  return 'var(--pv-icon-blue)'
}
</script>

<style scoped>
.terminal-file-frame{
  width:100%;height:100%;padding:8px;box-sizing:border-box;display:flex;min-width:0;
  border:1px solid var(--pv-border);border-radius:6px;background:var(--pv-bg);
  --pv-bg:#EDEFF2; --pv-surface:#FFFFFF; --pv-surface-2:#F7F7F8;
  --pv-border:#EEEEEE; --pv-border-strong:#E0E0E0;
  --pv-ink:#111111; --pv-muted:#666666;
  --pv-term-bg:#FFFFFF; --pv-term-fg:#111111; --pv-stripe:#F3F7FF; --pv-term-cursor:#909090;
  --pv-green:#4C9A3F; --pv-blue:#0F46B8; --pv-orange:#F57C00;
  --pv-icon-folder:#FFCA28; --pv-icon-exec:#8BBC1C; --pv-icon-blue:#86A8D5; --pv-icon-unknown:#C8D8DC;
  --pv-row-alt:#F2F3F3; --pv-link:#5696FF;
}
:global(html[data-theme="dark"] .terminal-file-frame){
  --pv-bg:#2A2C2F; --pv-surface:#1E2023; --pv-surface-2:#242629;
  --pv-border:#34373B; --pv-border-strong:#3E4247;
  --pv-ink:#EEEEEE; --pv-muted:#9AA3AD;
  --pv-term-bg:#1E2023; --pv-term-fg:#D6D9DE; --pv-stripe:#232A36; --pv-term-cursor:#8A8F98;
  --pv-green:#6FCF6F; --pv-blue:#79A8FF; --pv-orange:#FFA657;
  --pv-icon-folder:#FFCA28; --pv-icon-exec:#A0CE3A; --pv-icon-blue:#86A8D5; --pv-icon-unknown:#6E7F85;
  --pv-row-alt:#24272B; --pv-link:#79C0FF;
}
.terminal-split{flex:1;min-width:0;display:flex;background:var(--pv-surface);border-radius:6px;overflow:hidden}
.term-pane,.file-pane{flex:1 1 0;min-width:0;display:flex;padding:4px 6px;box-sizing:border-box}
.term-card{flex:1;min-width:0;display:flex;border:1px solid var(--pv-border-strong);border-radius:6px;background:var(--pv-term-bg);overflow:hidden}
.terminal-mock{
  flex:1;min-width:0;padding:6px 10px;box-sizing:border-box;overflow:hidden;
  font-family:var(--pv-term-font,monospace);font-size:var(--pv-term-size,12px);
  line-height:var(--pv-term-line,24px);letter-spacing:var(--pv-term-spacing,0px);
  color:var(--pv-term-fg);background-color:var(--pv-term-bg);
}
.terminal-mock.striped{
  background-image:linear-gradient(to bottom,transparent 50%,var(--pv-stripe) 50%);
  background-size:100% var(--pv-term-line,24px);
}
.term-line{height:var(--pv-term-line,24px);line-height:var(--pv-term-line,24px);white-space:pre;overflow:hidden}
.tok-prompt{color:var(--pv-green)}
.tok-punct{color:var(--pv-term-fg)}
.tok-path{color:var(--pv-blue)}
.tok-cmd{color:var(--pv-term-fg)}
.tok-out{color:var(--pv-term-fg)}
.tok-ok{color:var(--pv-green)}
.tok-flag{color:var(--pv-orange)}
.tok-warn{color:var(--pv-orange)}
.terminal-mock.no-highlight .term-line span:not(.cursor){color:var(--pv-term-fg)!important}
.cursor{display:inline-block;width:.62em;height:1.06em;vertical-align:-.12em;background:var(--pv-term-cursor);animation:pv-blink 1.05s steps(2,start) infinite}
@keyframes pv-blink{to{visibility:hidden}}

.split-divider{position:relative;flex:none;width:1px;background:var(--pv-bg);z-index:2}
.drag-handle{
  position:absolute;top:50%;left:-14px;transform:translateY(-50%);
  display:flex;align-items:center;justify-content:center;width:15px;height:35px;
  border-radius:4px 0 0 4px;background:var(--pv-bg);color:var(--pv-ink);
}
.drag-handle .mdi{font-size:18px}

.file-browser{flex:1;min-width:0;display:flex;flex-direction:column;border:1px solid var(--pv-border-strong);border-radius:6px;background:var(--pv-surface-2);overflow:hidden}
.browser-toolbar{flex:none;display:flex;align-items:center;height:39px;box-sizing:border-box;padding:5px}
.tool-left,.tool-right{display:flex;align-items:center;flex:none}
.tool-btn{display:inline-flex;align-items:center;justify-content:center;width:28px;height:28px;border-radius:50%;color:var(--pv-ink);flex:none}
.tool-btn .mdi{font-size:16px}
.path-box{
  flex:1;min-width:0;height:28px;line-height:26px;box-sizing:border-box;padding:0 10px;
  border:1px solid var(--pv-border-strong);border-radius:6px;background:var(--pv-surface-2);
  font-size:12px;color:var(--pv-ink);white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
}
.total-info{flex:none;height:32px;padding:7px;box-sizing:border-box;font-size:12px;line-height:18px;text-align:center;color:var(--pv-ink);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.rule{flex:none;height:1px;background:var(--pv-ink);opacity:.12}
.file-table-wrap{flex:1;min-height:0;overflow:hidden;background:var(--pv-surface)}
.file-table{display:flex;flex-direction:column;min-height:100%;font-size:12px;color:var(--pv-ink)}
.file-head{
  flex:none;display:grid;align-items:center;height:30px;padding:0 4px;box-sizing:border-box;
  background:var(--pv-surface-2);color:var(--pv-ink);
}
.head-cell{display:flex;align-items:center;justify-content:space-between;gap:6px;padding:2px 4px;font-weight:400;line-height:18px;text-align:left;white-space:nowrap;overflow:hidden}
.head-label{min-width:0;overflow:hidden;text-overflow:ellipsis}
.sort-mark{flex:none;font-size:14px;line-height:1;color:var(--pv-ink)}
.head-cell:first-child{padding-left:5px}
.file-row{
  flex:none;display:grid;align-items:center;height:30px;padding:0 4px;box-sizing:border-box;
  background:var(--pv-surface);white-space:nowrap;overflow:hidden;
}
.file-row.alt{background:var(--pv-row-alt)}
.cell{
  min-width:0;padding:0 4px;font-size:12px;line-height:18px;text-align:center;
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis;
}
.cell-name{display:flex;align-items:center;gap:5px;text-align:left;padding-left:4px}
.file-icon{position:relative;display:inline-flex;align-items:center;justify-content:center;flex:none;width:18px;height:18px}
.file-icon .mdi{font-size:18px;line-height:1}
.link-badge{position:absolute;left:-5px;top:-4px;font-size:11px!important;color:var(--pv-link)!important}
.file-name{min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.file-filler{flex:1;min-height:0;background:var(--pv-surface)}

@media (max-width:1100px){
  .term-pane,.file-pane{padding:4px}
  .terminal-mock{padding:6px}
  .tool-btn{width:24px;height:24px}
}
</style>
