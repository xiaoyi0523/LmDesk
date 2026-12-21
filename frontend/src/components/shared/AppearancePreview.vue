<template>
  <div class="preview-frame">
    <div class="preview-scale-viewport">
      <div class="preview-app" :style="{ '--preview-font': font }">
        <div class="preview-topbar">
          <div class="window-dots"><span></span><span></span><span></span></div>
          <div class="brand-mark"></div>
          <div class="brand-word"></div>
          <div class="topbar-icons">
            <span class="ti-pill"></span>
            <span class="ti-dot"></span>
            <span class="ti-sep"></span>
          </div>
        </div>
        <div class="preview-body">
          <div class="preview-rail">
            <span class="rail-dot"></span>
            <span class="rail-item active"></span>
            <span class="rail-separator"></span>
            <span class="rail-item"></span>
            <span class="rail-item"></span>
            <span class="rail-item"></span>
            <span class="rail-separator"></span>
            <span class="rail-item small"></span>
          </div>
          <div class="preview-tree-panel">
            <div class="tree-toolbar">
              <span class="tree-title"></span>
              <div class="tree-tools"><span></span><span></span><span></span></div>
            </div>
            <div class="tree-list">
              <div v-for="(r, i) in treeRows" :key="i" class="tree-row"
                   :class="['level-' + r.level, { folder: r.folder }]">
                <span class="tree-icon"></span>
                <span class="tree-line" :style="{ width: r.width }"></span>
              </div>
            </div>
          </div>
          <div class="preview-workspace">
            <div class="preview-tabs">
              <div class="tab active"><span class="tab-icon"></span><span class="tab-line"></span></div>
              <div class="tab"><span class="tab-icon"></span><span class="tab-line"></span></div>
            </div>
            <div class="workspace-toolbar">
              <div class="toolbar-left">
                <span class="tl-title"></span>
                <span class="tl-icon"></span>
                <span class="tl-icon"></span>
              </div>
              <div class="toolbar-search"></div>
              <div class="toolbar-actions"><span></span><span></span><span></span></div>
            </div>
            <div class="table-preview">
              <div class="table-head">
                <span v-for="(w, i) in tableHeads" :key="i" :style="{ width: w + 'px' }"></span>
              </div>
              <div v-for="(row, i) in tableRows" :key="i" class="table-row" :class="{ stripe: i % 2 === 1 }">
                <div class="table-name">
                  <span class="table-icon" :class="row.icon"></span>
                  <span class="table-line" :style="{ width: row.name + 'px' }"></span>
                </div>
                <span v-for="(w, j) in tableCells" :key="j" class="table-cell" :style="{ width: w + 'px' }"></span>
              </div>
            </div>
          </div>
        </div>
      </div>
    </div>
  </div>
</template>

<script setup>
// 设置 → 外观 → 基础：照着参考实现设置页的应用骨架预览实现（纯展示，不接业务数据）。
// 主题色/强调色直接复用全局 CSS 变量，换主题或配色时预览同步变化。
defineProps({
  font: { type: String, default: 'system-ui' },
})

const treeRows = [
  { level: 1, width: '44%' },
  { level: 2, width: '32%' },
  { level: 3, width: '52%' },
  { level: 0, width: '46%' },
  { level: 1, width: '33%', folder: true },
  { level: 2, width: '54%' },
  { level: 3, width: '41%' },
  { level: 0, width: '34%' },
  { level: 1, width: '56%' },
]
const tableHeads = [115, 67, 86, 77, 96]
const tableRows = [
  { icon: 'primary', name: 121 },
  { icon: 'yellow', name: 100 },
  { icon: 'primary', name: 79 },
  { icon: 'primary', name: 121 },
  { icon: 'yellow', name: 100 },
  { icon: 'primary', name: 79 },
]
const tableCells = [52, 67, 59, 74]
</script>

<style scoped>
.preview-frame{
  width:100%;height:100%;padding:10px;box-sizing:border-box;
  border:1px solid var(--pv-border);border-radius:6px;background:var(--pv-surface-2);
  --pv-bg:#EDEFF2; --pv-surface:#FFFFFF; --pv-surface-2:#F7F7F8;
  --pv-border:#EEEEEE; --pv-border-strong:#E0E0E0;
  --pv-ink:#111111; --pv-ink-32:rgba(17,17,17,.32); --pv-ink-18:rgba(17,17,17,.18);
  --pv-rail-active:#D1D5DB; --pv-stripe:rgba(17,17,17,.06);
}
:global(html[data-theme="dark"] .preview-frame){
  --pv-bg:#2A2C2F; --pv-surface:#1E2023; --pv-surface-2:#242629;
  --pv-border:#34373B; --pv-border-strong:#3E4247;
  --pv-ink:#EEEEEE; --pv-ink-32:rgba(255,255,255,.32); --pv-ink-18:rgba(255,255,255,.16);
  --pv-rail-active:#4A4E55; --pv-stripe:rgba(255,255,255,.04);
}
.preview-scale-viewport{
  width:100%;height:100%;box-sizing:border-box;overflow:hidden;
  border:1px solid var(--pv-border-strong);border-radius:6px;background:var(--pv-bg);
}
.preview-app{
  width:100%;height:100%;display:flex;flex-direction:column;overflow:hidden;
  background:var(--pv-surface);color:var(--pv-ink);
  font-family:var(--preview-font, system-ui);font-size:12px;line-height:18px;
}
.preview-topbar{
  flex:none;display:flex;align-items:center;gap:10px;height:48px;padding:0 12px;box-sizing:border-box;
  background:var(--pv-surface);border-bottom:1px solid var(--pv-border);
}
.window-dots{display:flex;align-items:center;gap:8px;flex:none}
.window-dots span{display:block;width:13px;height:13px;border-radius:50%}
.window-dots span:nth-child(1){background:#FF5F57}
.window-dots span:nth-child(2){background:#FEBC2E}
.window-dots span:nth-child(3){background:#28C840}
.brand-mark{width:16px;height:16px;border-radius:5px;background:var(--pv-ink-32);flex:none}
.brand-word{width:56px;height:10px;border-radius:4px;background:var(--pv-ink-32);flex:none}
.topbar-icons{display:flex;align-items:center;gap:14px;margin-left:auto;flex:none}
.topbar-icons .ti-pill{display:block;width:46px;height:18px;border-radius:4px;background:var(--pv-surface-2);border:1px solid var(--pv-border)}
.topbar-icons .ti-dot{display:block;width:11px;height:11px;border-radius:4px;background:var(--pv-ink-18)}
.topbar-icons .ti-sep{display:block;width:2px;height:22px;border-radius:1px;background:var(--pv-border)}

.preview-body{
  flex:1;min-height:0;display:grid;gap:8px;padding:8px 8px 8px 0;box-sizing:border-box;
  grid-template-columns:44px minmax(150px, 22%) minmax(0, 1fr);
}
.preview-rail{
  display:flex;flex-direction:column;align-items:center;gap:8px;width:44px;min-height:0;
  padding:8px 6px;box-sizing:border-box;border-right:1px solid var(--pv-border);
}
.rail-dot{display:block;width:18px;height:18px;border-radius:6px;background:var(--primary);flex:none}
.rail-item{display:block;width:24px;height:24px;border-radius:6px;background:var(--pv-bg);flex:none}
.rail-item.active{background:var(--pv-rail-active)}
.rail-item.small{width:18px;height:18px;margin-top:auto}
.rail-separator{display:block;width:26px;height:1px;background:var(--pv-border);flex:none}

.preview-tree-panel{display:flex;flex-direction:column;min-width:0;min-height:0;background:var(--pv-bg);border-radius:6px;overflow:hidden}
.tree-toolbar{flex:none;display:flex;align-items:center;justify-content:space-between;gap:10px;height:46px;padding:0 12px;box-sizing:border-box}
.tree-title{display:block;width:66px;height:10px;border-radius:4px;background:var(--pv-ink-32)}
.tree-tools{display:flex;align-items:center;gap:10px}
.tree-tools span{display:block;width:12px;height:12px;border-radius:4px;background:var(--pv-ink-18)}
.tree-list{flex:1;min-height:0;padding:8px 10px 10px;box-sizing:border-box;overflow:hidden}
.tree-row{display:flex;align-items:center;gap:9px;height:34px;box-sizing:border-box;min-width:0}
.tree-row.level-1{padding-left:10px}
.tree-row.level-2{padding-left:20px}
.tree-row.level-3{padding-left:30px}
.tree-icon{display:block;flex:none;width:14px;height:11px;border-radius:3px;background:var(--pv-ink-32)}
.tree-row.folder .tree-icon{background:#F7B731}
.tree-line{display:block;height:8px;border-radius:4px;background:var(--pv-ink-18);max-width:100%}

.preview-workspace{display:flex;flex-direction:column;min-width:0;min-height:0;background:var(--pv-bg);border-radius:6px;overflow:hidden}
.preview-tabs{flex:none;display:flex;height:44px;box-sizing:border-box;background:var(--pv-surface-2);border-bottom:1px solid var(--pv-border)}
.tab{display:flex;align-items:center;gap:8px;flex:none;min-width:118px;height:43px;padding:0 12px;box-sizing:border-box;border-right:1px solid var(--pv-border)}
.tab.active{background:var(--pv-bg);border-bottom:2px solid var(--primary);height:44px}
.tab-icon{display:block;flex:none;width:13px;height:9px;border-radius:4px;background:var(--pv-ink-32)}
.tab-line{display:block;width:48px;height:9px;border-radius:4px;background:var(--pv-ink-18)}
.workspace-toolbar{
  flex:none;display:grid;align-items:center;gap:14px;height:52px;padding:0 12px;box-sizing:border-box;
  grid-template-columns:minmax(0, 1fr) 210px 88px;border-bottom:1px solid var(--pv-border);
}
.toolbar-left{display:flex;align-items:center;gap:12px;min-width:0}
.toolbar-left .tl-title{display:block;flex:none;width:74px;height:10px;border-radius:4px;background:var(--pv-ink-32)}
.toolbar-left .tl-icon{display:block;flex:none;width:13px;height:13px;border-radius:4px;background:var(--pv-ink-18)}
.toolbar-search{width:100%;height:32px;box-sizing:border-box;border:1px solid var(--pv-border);border-radius:5px;background:var(--pv-surface-2)}
.toolbar-actions{display:flex;align-items:center;gap:12px}
.toolbar-actions span{display:block;width:13px;height:13px;border-radius:4px;background:var(--pv-ink-18)}
.table-preview{flex:1;min-height:0;overflow:hidden}
.table-head,.table-row{
  display:grid;align-items:center;padding:0 12px;box-sizing:border-box;
  grid-template-columns:1.7fr 1fr 1.3fr 1.15fr 1.43fr;
}
.table-head{height:36px;background:var(--pv-surface-2);border-bottom:1px solid var(--pv-border)}
.table-head span{display:block;height:8px;border-radius:4px;background:var(--pv-ink-18)}
.table-row{height:42px}
.table-row.stripe{background:var(--pv-stripe)}
.table-name{display:flex;align-items:center;gap:8px;min-width:0}
.table-icon{display:block;flex:none;width:14px;height:11px;border-radius:3px}
.table-icon.primary{background:var(--primary)}
.table-icon.yellow{background:#F7B731}
.table-line{display:block;height:8px;border-radius:4px;background:var(--pv-ink-32);max-width:100%}
.table-cell{display:block;height:8px;border-radius:4px;background:var(--pv-ink-18);max-width:100%}

@media (max-width: 900px){
  .workspace-toolbar{grid-template-columns:minmax(0, 1fr) 140px 60px;gap:8px}
  .toolbar-actions{gap:8px}
  .toolbar-actions span:nth-child(n+3){display:none}
}
</style>
