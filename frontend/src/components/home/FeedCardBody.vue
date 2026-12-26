<template>
  <!-- 智能动态多模板卡身：指标告警/预测/任务备份/列表/状态五类，
       deck=堆叠大卡，flow=展开流，side=聊天右侧栏。标题正文由父级排，
       side 形态标题在卡身内（大数字在上）。颜色走父卡 --lv，深浅跟随主题。 -->
  <div class="fcb" :class="[variant, 'tpl-' + tpl]">
    <!-- 右侧栏：大数字 + 标题 + 副行 + 模板附加区 -->
    <template v-if="variant === 'side'">
      <div class="fcb-side-top">
        <div class="fcb-side-left">
          <div v-if="item.metric_value" class="fcb-num side">{{ item.metric_value }}</div>
          <span v-else class="fcb-icon side"><v-icon size="20">{{ item.icon || 'mdi-pulse' }}</v-icon></span>
          <div class="fcb-side-title">{{ item.title }}</div>
          <div v-if="item.body" class="fcb-side-sub">{{ item.body }}</div>
        </div>
        <Sparkline v-if="tpl !== 'metric' && tpl !== 'list' && item.spark?.length > 1"
                   :data="item.spark" :color="levelColor" :w="72" :h="28" />
      </div>
      <div v-if="pct !== null" class="fcb-bar"><i :style="{ width: pct + '%' }"></i></div>
      <div v-if="bars.length && (tpl === 'metric' || tpl === 'list')" class="fcb-bars side">
        <i v-for="(b, i) in bars" :key="i" :class="{ top: b.top }" :style="{ height: b.h + '%' }"></i>
      </div>
      <div v-if="tpl === 'predict' && item.confidence" class="fcb-conf">
        <div class="fcb-bar conf"><i :style="{ width: Math.round(item.confidence * 100) + '%' }"></i></div>
        <span>{{ Math.round(item.confidence * 100) }}%</span>
      </div>
      <div v-if="cells.length" class="fcb-chips">
        <span v-for="c in cells" :key="c.label" class="fcb-chip">{{ $t(c.label) }} <b>{{ c.value }}</b></span>
      </div>
    </template>

    <!-- 堆叠大卡 / 展开流：左大数字，右指标格，下趋势柱 -->
    <template v-else>
      <div class="fcb-row">
        <div class="fcb-hero">
          <template v-if="tpl === 'status'">
            <span class="fcb-icon"><v-icon :size="variant === 'deck' ? 30 : 22">{{ item.icon || 'mdi-pulse' }}</v-icon></span>
            <div v-if="item.metric_value" class="fcb-num status">{{ item.metric_value }}</div>
          </template>
          <template v-else>
            <div v-if="item.metric_value" class="fcb-num">{{ item.metric_value }}</div>
            <div v-if="item.metric_label" class="fcb-num-label">{{ item.metric_label }}</div>
          </template>
        </div>
        <div v-if="cells.length" class="fcb-cells">
          <div v-for="c in cells" :key="c.label" class="fcb-cell">
            <span>{{ $t(c.label) }}</span><b>{{ c.value }}</b>
          </div>
        </div>
        <Sparkline v-if="variant === 'flow' && !bars.length && item.spark?.length > 1"
                   :data="item.spark" :color="levelColor" :w="120" :h="36" />
      </div>

      <div v-if="pct !== null && !bars.length" class="fcb-bar big">
        <i :style="{ width: pct + '%' }"></i>
      </div>
      <div v-if="bars.length" class="fcb-bars" :class="variant">
        <i v-for="(b, i) in bars" :key="i" :class="{ top: b.top }" :style="{ height: b.h + '%' }"></i>
      </div>

      <div v-if="item.prediction" class="fcb-predict">
        <v-icon size="14">mdi-crystal-ball</v-icon>
        <span class="fcb-predict-text">{{ item.prediction }}</span>
        <span v-if="item.confidence" class="fcb-conf-num">{{ Math.round(item.confidence * 100) }}%</span>
      </div>
      <div v-if="item.confidence && tpl === 'predict'" class="fcb-bar conf">
        <i :style="{ width: Math.round(item.confidence * 100) + '%' }"></i>
      </div>
      <div v-if="item.evidence" class="fcb-evidence">{{ item.evidence }}</div>
      <div v-if="item.accuracy" class="fcb-evidence acc">
        <v-icon size="12">mdi-target</v-icon>{{ item.accuracy }}
      </div>
    </template>
  </div>
</template>
<script setup>
import { computed } from 'vue'
import Sparkline from './Sparkline.vue'
import { templateOf, pctOf, sparkBars, cellsOf } from './feed-card.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({
  item: { type: Object, required: true },
  variant: { type: String, default: 'deck' },
  levelLabel: { type: String, default: '' },
  levelColor: { type: String, default: '' },
})
const tpl = computed(() => templateOf(props.item))
const pct = computed(() => pctOf(props.item))
const bars = computed(() => sparkBars(props.item, props.variant === 'side' ? 18 : 28))
// 预测类置信度已在预测行胶囊+进度条展示，指标格不重复
const cells = computed(() => cellsOf(props.item, props.levelLabel)
  .filter(c => tpl.value !== 'predict' || c.label !== '置信度'))
</script>
<style scoped>
.fcb{display:flex;flex-direction:column;min-width:0}
.fcb.deck{flex:1;min-height:0;justify-content:flex-end;gap:10px;padding-top:14px}
.fcb.deck>*{flex:none}
.fcb.flow{gap:9px;margin-top:10px}
.fcb.side{gap:0}

.fcb-row{display:flex;align-items:flex-end;gap:22px}
.fcb-hero{flex:none;display:flex;flex-direction:column;gap:3px;min-width:0}
.fcb-num{font-size:46px;font-weight:700;line-height:1.05;color:var(--text);
  font-variant-numeric:tabular-nums;white-space:nowrap}
.fcb.flow .fcb-num{font-size:28px}
.fcb-num.status{font-size:30px;color:var(--lv)}
.fcb.flow .fcb-num.status{font-size:22px}
.fcb-num-label{font-size:11px;color:var(--muted)}
.fcb-icon{width:58px;height:58px;border-radius:16px;display:flex;align-items:center;justify-content:center;
  background:color-mix(in srgb,var(--lv) 15%,var(--surface));color:var(--lv)}
.fcb.flow .fcb-icon{width:44px;height:44px;border-radius:13px}
.fcb-icon.side{width:36px;height:36px;border-radius:11px}
.tpl-task .fcb-num{color:var(--lv)}

.fcb.deck .fcb-cells{max-width:370px;margin-left:auto;width:100%}
.fcb-cells{flex:1;min-width:0;display:flex;flex-direction:column;gap:7px;padding-bottom:2px}
.fcb.flow .fcb-cells{flex-direction:row;flex-wrap:wrap}
.fcb-cell{display:flex;justify-content:space-between;align-items:center;gap:14px;
  background:color-mix(in srgb,var(--lv) 6%,var(--surface-2));border-radius:9px;padding:8px 13px}
.fcb.flow .fcb-cell{justify-content:flex-start;gap:8px;padding:6px 11px;border-radius:100px}
.fcb-cell span{font-size:11px;color:var(--muted);white-space:nowrap}
.fcb-cell b{font-size:13px;font-weight:700;color:var(--text);white-space:nowrap;
  overflow:hidden;text-overflow:ellipsis}

.fcb-bar{height:6px;border-radius:100px;background:var(--surface-2);overflow:hidden}
.fcb-bar.big{height:8px}
.fcb-bar i{display:block;height:100%;border-radius:100px;background:var(--lv);
  transition:width .6s cubic-bezier(.22,1,.36,1)}
.fcb-bar.conf{height:5px}
.fcb-bar.conf i{background:color-mix(in srgb,var(--lv) 72%,var(--surface))}

.fcb-bars{display:flex;align-items:flex-end;gap:4px}
.fcb-bars.deck{height:40px;flex:none}
.fcb-bars.flow{height:36px}
.fcb-bars.side{height:34px;margin-top:12px}
.fcb-bars i{flex:1;min-width:3px;border-radius:3px 3px 1px 1px;
  background:color-mix(in srgb,var(--lv) 26%,var(--surface-2));
  transition:height .5s cubic-bezier(.22,1,.36,1)}
.fcb-bars i.top{background:var(--lv)}

.fcb-predict{display:flex;align-items:center;gap:7px;font-size:13px;font-weight:600;color:var(--lv)}
.fcb.flow .fcb-predict{font-size:12px}
.fcb-predict-text{flex:1;min-width:0}
.fcb-conf-num{flex:none;font-size:11px;font-weight:700;padding:2px 9px;border-radius:100px;
  background:var(--lv);color:#fff;font-variant-numeric:tabular-nums}
.fcb-evidence{font-size:11.5px;line-height:1.6;color:var(--muted);display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.fcb-evidence.acc{display:flex;align-items:center;gap:4px}

/* ---- 右侧栏 ---- */
.fcb-side-top{display:flex;justify-content:space-between;align-items:flex-start;gap:12px}
.fcb-side-left{flex:1;min-width:0}
.fcb-num.side{font-size:27px}
.tpl-task .fcb-num.side,.tpl-status .fcb-num.side{color:var(--lv)}
.fcb-side-title{margin-top:9px;font-size:13.5px;font-weight:700;line-height:1.45;color:var(--text);
  display:-webkit-box;-webkit-line-clamp:2;-webkit-box-orient:vertical;overflow:hidden}
.fcb-side-sub{margin-top:5px;font-size:11px;line-height:1.5;color:var(--muted);
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.fcb.side .fcb-bar{margin-top:12px}
.fcb-conf{display:flex;align-items:center;gap:9px;margin-top:12px}
.fcb-conf .fcb-bar{flex:1;margin-top:0}
.fcb-conf span{font-size:11px;font-weight:700;color:var(--lv);font-variant-numeric:tabular-nums}
.fcb-chips{display:flex;flex-wrap:wrap;gap:6px;margin-top:12px}
.fcb-chip{font-size:11px;color:var(--muted);background:var(--surface-2);
  border-radius:100px;padding:4px 10px;white-space:nowrap}
.fcb-chip b{color:var(--text);font-weight:700}
</style>
