<template>
  <!-- 输入框下方：Skills 入口 + caveman 档位 -->
  <div class="skills-bar">
    <div class="skills-wrap">
      <button class="skills-btn" :class="{ on: activeCount > 0, open }" :title="$t('技能')"
        @click.stop="open = !open">
        <v-icon size="15">mdi-puzzle-outline</v-icon>
        <span>Skills</span>
        <span v-if="activeCount" class="skills-count">{{ activeCount }}</span>
        <v-icon size="13" class="skills-chev">mdi-chevron-up</v-icon>
      </button>
      <Transition name="skills-pop">
        <div v-if="open" class="skills-pop" @click.stop>
          <div class="skills-row" :class="{ on: state.cavemanLevel !== 'off' }">
            <span class="skills-tile cave"><v-icon size="16">mdi-lightning-bolt-outline</v-icon></span>
            <span class="skills-name" :title="$t('去废话，先给结论')">caveman</span>
            <span class="seg" role="group" :aria-label="$t('caveman 档位')">
              <button v-for="lv in levels" :key="lv" :class="{ on: state.cavemanLevel === lv }"
                :title="levelTitle(lv)" @click="setLevel(lv)">{{ levelLabel(lv) }}</button>
            </span>
          </div>
          <div v-for="c in state.custom" :key="c.id" class="skills-row" :class="{ on: c.enabled }">
            <span class="skills-tile"><v-icon size="16">mdi-puzzle-outline</v-icon></span>
            <span class="skills-name" :title="c.desc || c.name">{{ c.name }}</span>
            <button class="skills-del" :title="$t('删除技能')" @click="removeCustom(c.id)">
              <v-icon size="14">mdi-close</v-icon>
            </button>
            <label class="switch" :title="c.enabled ? $t('已启用') : $t('已停用')">
              <input type="checkbox" :checked="c.enabled" @change="toggleCustom(c.id, $event.target.checked)">
              <span></span>
            </label>
          </div>
          <button v-if="!adding" class="skills-add" @click="adding = true">
            <v-icon size="15">mdi-plus</v-icon>{{ $t('添加自定义技能') }}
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
      </Transition>
    </div>
    <span class="seg seg-bar" role="group" :aria-label="$t('caveman 档位')">
      <span class="seg-name" :title="$t('去废话，先给结论')">
        <v-icon size="13">mdi-lightning-bolt-outline</v-icon>caveman
      </span>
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
.skills-bar{display:flex;align-items:center;gap:8px;padding:7px 2px 0;min-width:0}
.skills-wrap{position:relative;flex:none}
.skills-btn{display:inline-flex;align-items:center;gap:6px;height:28px;padding:0 8px 0 11px;
  border:1px solid var(--border-soft);border-radius:999px;background:var(--surface);
  color:var(--muted);font-size:12px;font-weight:550;cursor:pointer;transition:all .15s}
.skills-btn:hover{background:var(--hover);color:var(--text)}
.skills-btn.on{color:var(--primary);border-color:var(--primary);background:var(--primary-soft)}
.skills-btn.open{color:var(--text);border-color:var(--border)}
.skills-chev{opacity:.55;transition:transform .18s}
.skills-btn.open .skills-chev{transform:rotate(180deg)}
.skills-count{background:var(--primary);color:#fff;border-radius:999px;min-width:16px;height:16px;
  display:inline-flex;align-items:center;justify-content:center;font-size:10px;font-weight:650;padding:0 4px}
.skills-pop{position:absolute;left:0;bottom:calc(100% + 8px);z-index:7;width:356px;max-width:88vw;
  background:var(--surface);border:1px solid var(--border-soft);border-radius:14px;
  box-shadow:var(--shadow);padding:6px;transform-origin:bottom left}
.skills-pop-enter-active,.skills-pop-leave-active{transition:opacity .16s,transform .16s}
.skills-pop-enter-from,.skills-pop-leave-to{opacity:0;transform:translateY(4px) scale(.98)}
.skills-row{display:flex;align-items:center;gap:10px;padding:7px 8px;border-radius:10px;transition:background .13s}
.skills-row:hover{background:var(--hover)}
.skills-tile{width:30px;height:30px;flex:none;display:inline-flex;align-items:center;justify-content:center;
  border-radius:9px;background:var(--surface-2);color:var(--muted);transition:all .15s}
.skills-row.on .skills-tile{background:var(--primary-soft);color:var(--primary)}
.skills-name{flex:1;min-width:0;font-size:13px;font-weight:550;color:var(--text);
  white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.skills-row:not(.on) .skills-name{color:var(--muted)}
.skills-del{color:var(--muted);display:inline-flex;padding:4px;border-radius:6px;opacity:0;transition:all .13s}
.skills-row:hover .skills-del{opacity:1}
.skills-del:hover{color:var(--danger);background:var(--hover)}
.skills-add{display:flex;align-items:center;justify-content:center;gap:5px;width:100%;height:34px;margin-top:4px;
  border:1px dashed var(--border);border-radius:10px;color:var(--muted);font-size:12.5px;transition:all .13s}
.skills-add:hover{color:var(--primary);border-color:var(--primary);background:var(--primary-soft)}
.skills-form{display:flex;flex-direction:column;gap:7px;margin-top:4px;padding:8px;
  background:var(--surface-2);border-radius:10px}
.skills-form .lm-input{border-radius:8px}
.skills-prompt{resize:vertical;min-height:56px;font-size:12.5px;line-height:1.5}
.skills-error{font-size:11.5px;color:var(--danger)}
.skills-form-btns{display:flex;justify-content:flex-end;gap:6px}
.seg{display:inline-flex;align-items:center;gap:1px;background:var(--surface-2);
  border:1px solid var(--border-soft);border-radius:999px;padding:2px;flex:none}
.seg button{height:21px;padding:0 9px;border-radius:999px;font-size:11px;color:var(--muted);
  cursor:pointer;transition:all .14s}
.seg button:hover{color:var(--text)}
.seg button.on{background:var(--surface);color:var(--primary);font-weight:650;box-shadow:0 1px 4px rgba(20,30,50,.14)}
.seg-bar{margin-left:auto;height:28px;padding:2px 3px}
.seg-bar button{height:22px;padding:0 10px}
.seg-name{display:inline-flex;align-items:center;gap:3px;font-size:11px;font-weight:550;
  color:var(--muted);padding:0 5px 0 7px}
.switch{position:relative;display:inline-flex;flex:none;cursor:pointer}
.switch input{position:absolute;opacity:0;width:0;height:0}
.switch span{width:34px;height:19px;border-radius:999px;background:var(--border);transition:background .15s;position:relative}
.switch span::after{content:'';position:absolute;top:2px;left:2px;width:15px;height:15px;border-radius:50%;
  background:#fff;box-shadow:0 1px 3px rgba(20,30,50,.25);transition:left .15s}
.switch input:checked + span{background:var(--primary)}
.switch input:checked + span::after{left:17px}
</style>
