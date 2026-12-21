<template>
  <HxDialog ref="dlg" :title="$t('AI 命令')" :width="620" @close="$emit('close')">
    <div class="ai-dlg">
      <div class="row muted">
        <span class="hx-tag"><v-icon size="12">mdi-console</v-icon>{{ targetLabel || $t('当前终端') }}</span>
        <span class="sp"></span>
        <select v-if="models.length" v-model="modelId" class="hx-input model-sel" :title="$t('选择模型')">
          <option v-for="m in models" :key="m.id" :value="m.id">{{ m.name || m.model }}</option>
        </select>
      </div>
      <div v-if="!models.length" class="hx-msg warn"> {{ $t('尚未配置 AI 模型，当前为本地模拟生成。') }} <button class="hx-btn ghost sm" @click="goAiSettings">{{ $t('去设置页配置模型') }}</button>
      </div>
      <label class="lb">{{ $t('用自然语言描述你想在终端里做什么') }}</label>
      <textarea v-model="requirement" class="hx-input req" rows="3"
        :placeholder="$t('例如：看一下磁盘还剩多少、哪个目录占得最多')"
        @keydown.enter.exact.prevent="generate"></textarea>
      <div class="row">
        <button v-if="generating" class="hx-btn danger" @click="stop"><v-icon size="14">mdi-stop</v-icon>{{ $t('停止生成') }}</button>
        <button v-else class="hx-btn primary" :disabled="!requirement.trim()" @click="generate">
          <v-icon size="14">mdi-creation-outline</v-icon>{{ output ? $t('重新生成') : $t('生成命令') }}</button>
      </div>
      <div v-if="error" class="hx-msg warn">{{ error }}</div>
      <template v-if="output">
        <label class="lb">{{ $t('生成结果') }}<span v-if="isMock" class="hx-tag mock">{{ $t('模拟') }}</span></label>
        <pre class="code mono">{{ output }}</pre>
        <template v-if="command">
          <label class="lb">{{ $t('将写入终端执行的命令（可修改）') }}</label>
          <textarea v-model="command" class="hx-input cmd mono" rows="2" spellcheck="false"></textarea>
          <div v-if="dangers.length" class="hx-msg warn danger-box">
            <v-icon size="15">mdi-alert-outline</v-icon>
            <span>{{ $t('危险命令：{0}。请逐字核对，确认无误再勾选并执行。', [dangers.join('、')]) }}</span>
          </div>
          <label v-if="dangers.length" class="confirm-check">
            <input type="checkbox" v-model="dangerConfirmed"> {{ $t('我已核对这条危险命令，确认要在终端执行') }} </label>
          <div class="row foot">
            <span class="muted hint">{{ $t('点确认才会写入终端执行，取消不执行') }}</span>
            <span class="sp"></span>
            <button class="hx-btn" @click="copy"><v-icon size="14">{{ copied ? 'mdi-check' : 'mdi-content-copy' }}</v-icon>{{ $t('复制') }}</button>
            <button class="hx-btn" @click="$refs.dlg.close()">{{ $t('取消') }}</button>
            <button class="hx-btn" :class="dangers.length ? 'danger' : 'primary'"
              :disabled="!command.trim() || generating || (dangers.length && !dangerConfirmed)" @click="confirm">
              <v-icon size="14">mdi-play</v-icon>{{ dangers.length ? $t('确认执行危险命令') : $t('确认并执行') }}</button>
          </div>
        </template>
      </template>
    </div>
  </HxDialog>
</template>
<script setup>
import { ref, computed, onMounted, onUnmounted } from 'vue'
import HxDialog from './HxDialog.vue'
import { aiModelsList, pickModel, createChatStream, extractCommand, dangerousCommand, goAiSettings } from '../../api/ai.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
const dlg = ref(null) // HxDialog ref：内部关闭先退场再 emit close

const props = defineProps({ targetLabel: { type: String, default: '' }, context: { type: String, default: '' } })
const emit = defineEmits(['close', 'execute'])
const models = ref([]), modelId = ref('')
const requirement = ref(''), output = ref(''), command = ref(''), error = ref('')
const generating = ref(false), isMock = ref(false), copied = ref(false), dangerConfirmed = ref(false)
let handle = null
const dangers = computed(() => dangerousCommand(command.value))

onMounted(async () => {
  try { models.value = await aiModelsList(); modelId.value = await pickModel(models.value) || '' }
  catch (e) { error.value = $t('模型列表加载失败：') + errText(e) }
})
onUnmounted(() => handle?.cancel())

async function generate() {
  const req = requirement.value.trim()
  if (!req || generating.value) return
  error.value = ''; output.value = ''; command.value = ''; copied.value = false; dangerConfirmed.value = false
  generating.value = true
  try {
    handle = createChatStream({
      modelId: modelId.value || null, scene: 'terminal_command',
      context: props.context || (props.targetLabel ? $t('目标终端：{0}', [props.targetLabel]) : null),
      messages: [{ role: 'user', content: req }],
      onDelta: (_d, full) => { output.value = full },
    })
    isMock.value = handle.mock
    const r = await handle.promise
    output.value = r.text
    command.value = extractCommand(r.text)
    if (!r.cancelled && !command.value) error.value = $t('生成结果里没有提取到命令，可换个说法重新生成')
  } catch (e) {
    error.value = $t('生成失败：') + errText(e)
  } finally { generating.value = false; handle = null }
}
function stop() { handle?.cancel() }
function confirm() {
  const cmd = command.value.trim()
  if (!cmd || (dangers.value.length && !dangerConfirmed.value)) return
  emit('execute', cmd)
  dlg.value?.close()
}
async function copy() { try { await navigator.clipboard.writeText(command.value); copied.value = true } catch {} }
</script>
<style scoped>
.ai-dlg{display:flex;flex-direction:column;gap:9px}
.row{display:flex;align-items:center;gap:7px;flex-wrap:wrap}
.sp{flex:1}
.model-sel{width:auto;min-width:150px;height:27px}
.lb{font-size:12px;color:var(--muted);display:flex;align-items:center;gap:7px}
.req,.cmd{line-height:1.55}
.hint{font-size:11.5px}
.code{background:var(--terminal);border:1px solid var(--border-soft);border-radius:8px;padding:10px 13px;font-size:12px;line-height:1.6;overflow:auto;max-height:220px;white-space:pre-wrap;margin:0}
.hx-btn.sm{padding:2px 8px;font-size:12px}
.hx-btn:disabled{opacity:.45;cursor:default}
.hx-tag.mock{color:var(--warning)}
.danger-box{display:flex;align-items:flex-start;gap:7px;line-height:1.55}
.confirm-check{display:flex;align-items:center;gap:7px;font-size:12.5px;cursor:pointer}
.foot{margin-top:2px}
</style>
