<template>
  <!-- 输入框下方：Skills 入口 + caveman 档位分段 -->
  <div class="skills-bar">
    <div class="skills-wrap">
      <button class="skills-btn" :class="{ on: activeCount > 0 }" :title="$t('技能')"
        @click.stop="open = !open">
        <v-icon size="14">mdi-puzzle-outline</v-icon>
        <span>Skills</span>
        <span v-if="activeCount" class="skills-count">{{ activeCount }}</span>
      </button>
      <div v-if="open" class="skills-pop" @click.stop>
        <div class="skills-row">
          <v-icon size="16" class="skills-ico">mdi-lightning-bolt-outline</v-icon>
          <span class="skills-main">
            <span class="skills-name">caveman</span>
            <span class="skills-desc">{{ $t('去废话，先给结论') }}</span>
          </span>
          <span class="seg" role="group" :aria-label="$t('caveman 档位')">
            <button v-for="lv in levels" :key="lv" :class="{ on: state.cavemanLevel === lv }"
              :title="levelTitle(lv)" @click="setLevel(lv)">{{ levelLabel(lv) }}</button>
          </span>
        </div>
        <div v-for="c in state.custom" :key="c.id" class="skills-row">
          <v-icon size="16" class="skills-ico">mdi-puzzle-outline</v-icon>
          <span class="skills-main">
            <span class="skills-name">{{ c.name }}</span>
            <span v-if="c.desc" class="skills-desc">{{ c.desc }}</span>
          </span>
          <button class="skills-del" :title="$t('删除技能')" @click="removeCustom(c.id)">
            <v-icon size="14">mdi-close</v-icon>
          </button>
          <label class="switch" :title="c.enabled ? $t('已启用') : $t('已停用')">
            <input type="checkbox" :checked="c.enabled" @change="toggleCustom(c.id, $event.target.checked)">
            <span></span>
          </label>
        </div>
        <div class="skills-sep"></div>
        <button v-if="!adding" class="skills-add" @click="adding = true">
          <v-icon size="14">mdi-plus</v-icon>{{ $t('添加自定义技能') }}
        </button>
        <div v-else class="skills-form">
          <input v-model="form.name" class="lm-input" :placeholder="$t('技能名称')">
          <textarea v-model="form.prompt" class="lm-input skills-prompt" rows="3"
            :placeholder="$t('指令：启用后每轮对话都会遵守')"></textarea>
          <div v-if="formError" class="skills-error">{{ formError }}</div>
          <div class="skills-form-btns">
            <button class="lm-btn ghost sm" @click="adding = false">{{ $t('取消') }}</button>
            <button class="lm-btn primary sm" @click="submitCustom">{{ $t('添加') }}</button>
          </div>
        </div>
      </div>
    </div>
    <span class="seg seg-bar" role="group" :aria-label="$t('caveman 档位')">
      <span class="seg-name" :title="$t('去废话，先给结论')">caveman</span>
      <button v-for="lv in levels" :key="lv" :class="{ on: state.cavemanLevel === lv }"
        :title="levelTitle(lv)" @click="setLevel(lv)">{{ levelLabel(lv) }}</button>
    </span>
  </div>
</template>

<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import { t as $t } from '../../../locales/index.js'
import {
  CAVEMAN_LEVELS, loadSkillsState, saveSkillsState, buildSkillsPrompt,
  activeSkillCount, addCustomSkill, removeCustomSkill,
} from '../../../api/agent-skills.js'

const emit = defineEmits(['change'])
const levels = CAVEMAN_LEVELS
const state = ref(loadSkillsState())
const open = ref(false), adding = ref(false), formError = ref('')
const form = ref({ name: '', prompt: '' })
const activeCount = computed(() => activeSkillCount(state.value))

function levelLabel(lv) { return lv === 'off' ? $t('关') : lv }
function levelTitle(lv) {
  return { off: $t('关闭 caveman'), lite: 'lite · ' + $t('去废话，完整句子'),
    full: 'full · ' + $t('短句，只留实质'), ultra: 'ultra · ' + $t('压到极致') }[lv]
}
function commit(next) {
  state.value = saveSkillsState(next)
  emit('change', buildSkillsPrompt(state.value))
}
function setLevel(lv) { commit({ ...state.value, cavemanLevel: lv }) }
function toggleCustom(id, on) {
  commit({ ...state.value, custom: state.value.custom.map(c => c.id === id ? { ...c, enabled: on } : c) })
}
function removeCustom(id) { commit(removeCustomSkill(state.value, id)) }
function submitCustom() {
  const { state: next, error } = addCustomSkill(state.value, form.value)
  if (error === 'empty') { formError.value = $t('名称和指令都要填'); return }
  if (error === 'duplicate') { formError.value = $t('已有同名技能'); return }
  formError.value = ''; form.value = { name: '', prompt: '' }; adding.value = false
  commit(next)
}
const closeOnDoc = () => { open.value = false }
onMounted(() => { document.addEventListener('click', closeOnDoc); emit('change', buildSkillsPrompt(state.value)) })
onUnmounted(() => document.removeEventListener('click', closeOnDoc))
</script>

<style scoped>
.skills-bar{display:flex;align-items:center;gap:8px;padding:6px 2px 0;min-width:0}
.skills-wrap{position:relative;flex:none}
.skills-btn{display:inline-flex;align-items:center;gap:5px;height:26px;padding:0 10px;border:1px solid var(--border-soft);
  border-radius:999px;background:var(--surface);color:var(--text-2);font-size:11.5px;cursor:pointer}
.skills-btn:hover{background:var(--hover);color:var(--text)}
.skills-btn.on{color:var(--primary);border-color:var(--primary)}
.skills-count{background:var(--primary);color:#fff;border-radius:999px;min-width:15px;height:15px;
  display:inline-flex;align-items:center;justify-content:center;font-size:10px;padding:0 4px}
.skills-pop{position:absolute;left:0;bottom:calc(100% + 6px);z-index:7;width:340px;max-width:88vw;
  background:var(--surface);border:1px solid var(--border-soft);border-radius:12px;box-shadow:var(--shadow);padding:8px}
.skills-row{display:flex;align-items:center;gap:9px;padding:7px 8px;border-radius:8px}
.skills-row:hover{background:var(--hover)}
.skills-ico{color:var(--muted);flex:none}
.skills-main{flex:1;min-width:0;display:flex;flex-direction:column}
.skills-name{font-size:13px;color:var(--text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.skills-desc{font-size:11px;color:var(--muted)}
.skills-del{color:var(--muted);display:inline-flex;padding:3px;border-radius:6px}
.skills-del:hover{color:var(--danger);background:var(--hover)}
.skills-sep{height:1px;background:var(--border-soft);margin:6px 2px}
.skills-add{display:flex;align-items:center;gap:5px;width:100%;padding:7px 8px;border-radius:8px;
  color:var(--text-2);font-size:12.5px;text-align:left}
.skills-add:hover{background:var(--hover);color:var(--text)}
.skills-form{display:flex;flex-direction:column;gap:7px;padding:4px 2px 2px}
.skills-prompt{resize:vertical;min-height:56px;font-size:12.5px;line-height:1.5}
.skills-error{font-size:11.5px;color:var(--danger)}
.skills-form-btns{display:flex;justify-content:flex-end;gap:6px}
.seg{display:inline-flex;align-items:center;gap:2px;background:var(--surface-2);border:1px solid var(--border-soft);
  border-radius:999px;padding:2px;flex:none}
.seg button{height:20px;padding:0 9px;border-radius:999px;font-size:11px;color:var(--muted);cursor:pointer}
.seg button:hover{color:var(--text)}
.seg button.on{background:var(--surface);color:var(--primary);font-weight:600;box-shadow:var(--shadow)}
.seg-bar{margin-left:auto}
.seg-name{font-size:11px;color:var(--muted);padding:0 4px 0 8px}
.switch{position:relative;display:inline-flex;flex:none;cursor:pointer}
.switch input{position:absolute;opacity:0;width:0;height:0}
.switch span{width:34px;height:19px;border-radius:999px;background:var(--border);transition:background .15s;position:relative}
.switch span::after{content:'';position:absolute;top:2px;left:2px;width:15px;height:15px;border-radius:50%;
  background:var(--surface);transition:left .15s}
.switch input:checked + span{background:var(--primary)}
.switch input:checked + span::after{left:17px}
</style>
