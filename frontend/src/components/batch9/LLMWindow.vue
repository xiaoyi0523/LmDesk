<template>
  <!-- Agent 独立页面（参考实现 LLMWindow：左侧历史栏 220 + 右侧会话区，占主内容区，非弹窗） -->
  <div class="llm-window" :class="{panel, 'hist-collapsed': panel && histCollapsed}">
    <div class="llm-split">
      <!-- 左：历史会话（参考实现 .llm-history 220px；面板态常显，收起用宽度过渡动画） -->
      <aside class="llm-history" :class="{collapsed: panel && histCollapsed}">
        <div class="history-toolbar">
          <input v-model="kw" class="agents-filter-input" :placeholder="panel ? $t('搜索 Agent...') : $t('搜索会话...')">
          <button class="lm-btn primary new-session-btn" @click="newSession">
            <v-icon size="15">mdi-plus</v-icon>{{ panel ? $t('新建 Agent') : $t('新建会话') }}
          </button>
        </div>
        <div class="history-list">
          <button v-for="s in filteredSessions" :key="s.id" class="history-item" :class="{active:s.id===activeId}" @click="selectSession(s)">
            <span class="item-title">{{ $t(s.title || '未命名会话') }}</span>
            <span class="item-time">{{ fmtTime(s.updated_at || s.created_at) }}</span>
            <v-icon size="14" class="delete-btn" :title="$t('删除会话')" @click.stop="removeSession(s)">mdi-close</v-icon>
          </button>
          <div v-if="!filteredSessions.length" class="history-state">
            {{ loading ? $t('加载中…') : (panel ? $t('暂无持久化会话') : $t('暂无会话，点上方新建')) }}
          </div>
        </div>
        <div v-if="!panel && usageTotal" class="token">
          <div>{{ $t('本会话真实用量累计') }}</div>
          <div>{{ $t('输入 {0} · 输出 {1} · 共 {2} tokens', [usageTotal.prompt, usageTotal.completion, usageTotal.total]) }}</div>
        </div>
        <div v-else-if="!panel && !real" class="token">{{ $t('浏览器本地保存会话') }}</div>
      </aside>
      <!-- 右：会话区（参考实现 .session-panel grid 1fr/auto + .content-shell radius 8） -->
      <section class="ll-session">
        <button v-if="panel" class="hist-toggle" :title="histCollapsed ? $t('展开对话列表') : $t('收起对话列表')"
                @click="histCollapsed=!histCollapsed">
          <v-icon size="14" class="hist-chev" :class="{flipped: histCollapsed}">mdi-chevron-left</v-icon>
        </button>
        <div v-if="panel" class="panel-tools">
          <span class="sp"></span>
          <button class="lm-icon-btn" :title="$t('在对话中查找')" @click="findOpen=!findOpen"><v-icon size="16">mdi-magnify</v-icon></button>
          <button class="lm-icon-btn" :title="$t('开始新对话')" @click="newSession"><v-icon size="16">mdi-plus</v-icon></button>
        </div>
        <!-- 参考实现查找条：输入框 + Aa/整词/正则 + 0/0 + 上下 + 关闭 -->
        <div v-if="panel&&findOpen" class="find-bar">
          <div class="find-input">
            <input ref="findInput" v-model="findKw" placeholder="" @keyup.enter="findNext(1)">
            <button class="find-opt" :class="{on:findCase}" :title="$t('区分大小写')" @click="findCase=!findCase">Aa</button>
            <button class="find-opt" :class="{on:findWord}" :title="$t('全字匹配')" @click="findWord=!findWord">ab</button>
            <button class="find-opt" :class="{on:findRegex}" :title="$t('正则表达式')" @click="findRegex=!findRegex">.*</button>
          </div>
          <span class="find-count">{{ findTotal?findIndex+1:0 }}/{{ findTotal }}</span>
          <button class="lm-icon-btn" :title="$t('上一个')" :disabled="!findTotal" @click="findNext(-1)"><v-icon size="15">mdi-chevron-up</v-icon></button>
          <button class="lm-icon-btn" :title="$t('下一个')" :disabled="!findTotal" @click="findNext(1)"><v-icon size="15">mdi-chevron-down</v-icon></button>
          <button class="lm-icon-btn find-close" :title="$t('关闭查找')" @click="findOpen=false;findKw=''"><v-icon size="15">mdi-close</v-icon></button>
        </div>
        <div class="session-panel">
          <div class="card-container">
            <div class="content-shell">
              <div class="session-header">
                <span class="session-title">{{ $t(activeSession?.title || '未命名会话') }}</span>
                <span v-if="asset" class="lm-tag"><v-icon size="12">mdi-database-outline</v-icon>{{ asset.name }}</span>
                <span v-if="isMock" class="lm-tag mock">{{ $t('模拟回复') }}</span>
                <span class="session-header-actions">
                  <button class="lm-icon-btn" :title="$t('滚动至底部')" @click="scrollBottom"><v-icon size="16">mdi-arrow-down</v-icon></button>
                </span>
              </div>
              <div v-if="!models.length && !loading" class="lm-msg warn no-model">
                <span>{{ $t('尚未配置 AI 模型，当前发送只会得到本地模拟回复。') }}</span>
                <button class="lm-btn ghost sm" @click="goSettings">{{ $t('去设置页配置模型') }}</button>
              </div>
              <div v-if="error" class="lm-msg warn no-model">{{ error }}</div>
              <div ref="flow" class="conversation-body content-card flow">
                <div v-if="!messages.length && !generating" class="empty-tip">
                  <template v-if="panel">{{ $t('开始新对话') }}</template>
                  <template v-else>{{ $t('开始新对话。可以让我写 SQL、解释报错或生成终端命令；生成的内容只会填入编辑器或等你确认，不会自动执行。') }}</template>
                </div>
                <template v-for="m in messages" :key="m.id">
                  <div v-if="m.role==='user'" class="message-row role-user msg user">
                    <div class="message-card card-user bubble">
                      <div v-if="m.images?.length" class="msg-images">
                        <img v-for="(src,i) in m.images" :key="i" :src="src" :alt="$t('用户图片')">
                      </div>
                      <div v-if="m.content">{{ m.content }}</div>
                    </div>
                  </div>
                  <div v-else class="message-row msg ai">
                    <div class="card-assistant ai-body">
                      <AgentProcess v-if="m.agent" :state="m.agent"
                        @revert-file="onRevertFile" @revert-all="onRevertAll" @redo-file="onRedoFile">
                        <template #text="{ block }">
                          <AgentText :content="block.text" @fill="fillCode" />
                        </template>
                      </AgentProcess>
                      <template v-else>
                        <details v-if="m.reasoning" class="reasoning">
                          <summary>{{ $t('推理过程') }}</summary>
                          <div class="reasoning-body">{{ m.reasoning }}</div>
                        </details>
                        <AgentText v-if="m.content" :content="m.content" @fill="fillCode" />
                      </template>
                      <div v-if="m.streaming && !m.agent && !m.content && !m.reasoning" class="muted thinking">{{ $t('正在生成') }}<span class="dots">…</span></div>
                      <div v-else-if="m.streaming && !m.agent && !m.content" class="muted thinking">{{ $t('推理中') }}<span class="dots">…</span></div>
                      <div class="msg-acts message-meta">
                        <span v-if="m.usage" class="usage-one">{{ $t('用量 {0} tokens', [m.usage.total_tokens ?? m.usage.total ?? '']) }}</span>
                        <button class="lm-icon-btn" :title="$t('复制全文')" @click="copyCode(m.id, m.content)">
                          <v-icon size="14">{{ copied===m.id ? 'mdi-check' : 'mdi-content-copy' }}</v-icon></button>
                      </div>
                    </div>
                  </div>
                </template>
              </div>
            </div>
          </div>
          <!-- 输入区（参考实现 .input-shell min-height 112 padding 12 16 radius 8） -->
          <div class="input-container">
            <!-- @ 引用连接（参考实现：输入 @ 弹连接列表，图标+名称/路径） -->
            <div v-if="mentionOpen" class="mention-pop">
              <button v-for="(a,i) in mentionList" :key="a.id" class="mention-item" :class="{on:i===mentionIndex}"
                      @mouseenter="mentionIndex=i" @click="pickMention(a)">
                <v-icon size="18" :color="typeColor[a.type]||'#888'">{{ typeIcon[a.type]||'mdi-database' }}</v-icon>
                <span class="mention-main"><span class="mention-name">{{ a.name }}</span>
                <span class="mention-sub">{{ a.group ? a.group+' /' : '/' }}</span></span>
              </button>
              <div v-if="!mentionList.length" class="mention-empty">{{ $t('无匹配连接') }}</div>
            </div>
            <div class="input-shell">
              <div v-if="mentionAssets.length" class="attach-row mention-row">
                <span v-for="e in mentionAssets" :key="e.asset.id" class="attach-chip mention-chip">
                  <v-icon size="13" :color="typeColor[e.asset.type]||'#888'">{{ typeIcon[e.asset.type]||'mdi-database' }}</v-icon>
                  @{{ e.asset.name }}
                  <span class="mention-status">{{ e.status==='loading' ? $t('拉取表结构…') : e.status==='ready' ? $t('已带 ')+e.tables+$t(' 张表结构') : e.status==='error' ? $t('表结构拉取失败') : $t('仅连接信息') }}</span>
                  <button :title="$t('移除引用')" @click="removeMention(e.asset.id)"><v-icon size="13">mdi-close</v-icon></button>
                </span>
                <button v-if="mentionAssets.length>1" class="lm-btn ghost sm" @click="clearMentions">{{ $t('清除全部引用') }}</button>
              </div>
              <div v-if="attachments.length" class="attach-row">
                <span v-for="(at,i) in attachments" :key="i" class="attach-chip">
                  <img v-if="at.url" :src="at.url" alt="">{{ at.name }}
                  <button :title="$t('移除附件')" @click="attachments.splice(i,1)"><v-icon size="13">mdi-close</v-icon></button>
                </span>
              </div>
              <textarea ref="ta" v-model="draft" class="message-input" rows="2"
                 :placeholder="panel?$t('向 LmDesk 任意提问，@ 引用连接或终端标签，可直接粘贴图片'):$t('向 LmDesk 任意提问，例如：帮我写一条统计近 7 天订单量的 SQL')"
                @keydown="onDraftKeydown" @input="onDraftInput" @paste="onPaste"></textarea>
              <div class="toolbar input-bar">
                <button v-if="!models.length" class="toolbar-pill add-model" :title="$t('添加模型')" @click="goSettings">
                  <v-icon size="14">mdi-plus</v-icon>{{ $t('添加模型') }}</button>
                <select v-else v-model="modelId" class="toolbar-pill model-sel" :title="$t('选择模型')" @change="onModelChange">
                  <option v-for="m in models" :key="m.id" :value="m.id">{{ m.name || m.model }}</option>
                </select>
                <button v-if="!panel" class="toolbar-icon" :title="$t('刷新模型与会话')" @click="reloadAll"><v-icon size="15">mdi-refresh</v-icon></button>
                <span class="silent-wrap">
                  <button ref="silentBtn" class="toolbar-icon" :class="{on:silentOpen||silentAnyOn}" :title="$t('静默权限')"
                          @click.stop="toggleSilentPanel"><v-icon size="15">mdi-shield-outline</v-icon></button>
                </span>
                <Teleport to="body">
                  <Transition name="silent-pop">
                    <div v-if="silentOpen" class="silent-panel-anchor" :style="silentPanelStyle">
                      <div class="silent-panel" @click.stop>
                        <div class="silent-title">{{ $t('静默权限') }}</div>
                        <div class="silent-note">{{ $t('静默执行仅对已通过 @ 引用的资产生效。未通过 @ 引用的资产，即便开启静默执行，仍会询问确认。') }}</div>
                        <template v-for="(it, i) in silentItems" :key="it.key||('sep'+i)">
                          <div v-if="it.sep" class="silent-sep"></div>
                          <label v-else class="silent-row">
                            <v-icon size="18" class="silent-ico">{{ it.icon }}</v-icon>
                            <span class="silent-label">{{ $t(it.label) }}</span>
                            <span class="switch" @click.stop>
                              <input type="checkbox" :checked="silentPerms[it.key]" @change="onSilentToggle(it.key, $event.target.checked)">
                              <span class="track"></span>
                            </span>
                          </label>
                        </template>
                        <div class="silent-sep"></div>
                        <div class="silent-title">{{ $t('Agent 运行参数') }}</div>
                        <label class="silent-row"><span class="silent-label">{{ $t('最大步数') }}</span>
                          <input v-model.number="agentSettings.max_steps" type="number" min="1" max="200"
                            class="lm-input narrow" @change="saveAgentSettings"></label>
                        <label class="silent-row"><span class="silent-label">{{ $t('审批超时秒') }}</span>
                          <input v-model.number="agentSettings.approval_timeout_secs" type="number" min="5"
                            class="lm-input narrow" @change="saveAgentSettings"></label>
                        <label class="silent-row"><span class="silent-label">{{ $t('禁用工具（逗号分隔）') }}</span>
                          <input v-model="disabledToolsText" class="lm-input mid"
                            :placeholder="$t('如 bash,webfetch')" @change="saveAgentSettings"></label>
                        <div class="silent-sep"></div>
                        <div class="silent-title">{{ $t('已记住的总是允许') }}
                          <button class="lm-btn ghost" @click="clearAlways">{{ $t('全部撤销') }}</button></div>
                        <div v-for="r in alwaysRules" :key="r.id" class="silent-row">
                          <span class="silent-label">{{ r.tool }}
                            <template v-if="r.path_prefix">· {{ r.path_prefix }}</template>
                            <template v-if="r.command_prefix">· {{ r.command_prefix }}</template>
                            <template v-if="r.asset_id">· {{ r.asset_id }}</template></span>
                          <button class="lm-btn ghost" @click="removeAlways(r.id)">{{ $t('撤销') }}</button>
                        </div>
                        <div v-if="!alwaysRules.length" class="silent-note">{{ $t('暂无规则') }}</div>
                        <div class="silent-sep"></div>
                        <div class="silent-title">{{ $t('工具结果原文豁免资产') }}</div>
                        <div class="silent-note">{{ $t('默认脱敏后回填模型；勾选资产的工具结果原文回填并记审计') }}</div>
                        <label v-for="a in (assets || []).slice(0, 20)" :key="a.id" class="silent-row">
                          <span class="silent-label">{{ a.name }}</span>
                          <input type="checkbox" :checked="rawExempt.includes(String(a.id))"
                            @change="toggleRawExempt(a.id, $event.target.checked)">
                        </label>
                      </div>
                    </div>
                  </Transition>
                </Teleport>
                <button v-if="!panel" class="toolbar-icon" :title="$t('添加图片')" @click="pickImage"><v-icon size="15">mdi-image-outline</v-icon></button>
                <input ref="fileInput" type="file" accept="image/*" multiple hidden @change="onPickImage">
                <select v-if="presets.length" v-model="presetId" class="toolbar-pill model-sel preset-sel" :title="$t('提示词预设')">
                  <option value="">{{ $t('默认预设') }}</option>
                  <option v-for="p in presets" :key="p.id" :value="p.id">{{ $t(p.name) }}</option>
                </select>
                <span class="sp"></span>
                <span class="usage-ring" :class="{open:usagePanelOpen}"
                      @click.stop="toggleUsagePanel"
                      @mouseenter="onUsageEnter" @mouseleave="onUsageLeave">
                  <svg width="20" height="20" viewBox="0 0 20 20">
                    <circle cx="10" cy="10" r="8" fill="none" stroke="var(--border)" stroke-width="2.5"/>
                    <circle cx="10" cy="10" r="8" fill="none" :stroke="usageRing.pct>=90?'var(--danger)':usageRing.pct>=70?'var(--warning)':'var(--primary)'"
                      stroke-width="2.5" stroke-linecap="round" transform="rotate(-90 10 10)"
                      :stroke-dasharray="50.27" :stroke-dashoffset="50.27*(1-usageRing.pct/100)"/>
                  </svg>
                  <div v-if="usagePanelOpen" class="usage-panel" @click.stop @mouseenter="onUsageEnter" @mouseleave="onUsageLeave">
                    <div class="usage-panel-title">{{ $t('上下文详情') }}</div>
                    <div class="usage-panel-row">
                      <span>{{ $t('上下文占用') }}{{ usageRing.estimated ? $t('（估算）') : '' }}</span>
                      <b>{{ usageRing.used.toLocaleString() }} / {{ usageRing.window.toLocaleString() }}</b>
                    </div>
                    <div class="usage-bar"><i :style="{width:usageRing.pct+'%',background:usageRing.pct>=90?'var(--danger)':usageRing.pct>=70?'var(--warning)':'var(--primary)'}"></i></div>
                    <div class="usage-panel-row muted">{{ $t('约占窗口 {0}%', [usageRing.pct]) }}</div>
                    <template v-if="usageRing.lastPrompt!=null">
                      <div class="usage-panel-sep"></div>
                      <div class="usage-panel-row"><span>{{ $t('最近一轮输入') }}</span><b>{{ usageRing.lastPrompt.toLocaleString() }}</b></div>
                      <div class="usage-panel-row"><span>{{ $t('最近一轮输出') }}</span><b>{{ usageRing.lastCompletion.toLocaleString() }}</b></div>
                    </template>
                    <template v-if="usageRing.cumPrompt!=null">
                      <div class="usage-panel-sep"></div>
                      <div class="usage-panel-row"><span>{{ $t('本轮累计输入（多轮合计）') }}</span><b>{{ usageRing.cumPrompt.toLocaleString() }}</b></div>
                      <div class="usage-panel-row"><span>{{ $t('本轮累计输出（多轮合计）') }}</span><b>{{ usageRing.cumCompletion.toLocaleString() }}</b></div>
                    </template>
                    <template v-if="usageTotal">
                      <div class="usage-panel-sep"></div>
                      <div class="usage-panel-row"><span>{{ $t('本会话累计输入') }}</span><b>{{ usageTotal.prompt.toLocaleString() }}</b></div>
                      <div class="usage-panel-row"><span>{{ $t('本会话累计输出') }}</span><b>{{ usageTotal.completion.toLocaleString() }}</b></div>
                      <div class="usage-panel-row"><span>{{ $t('本会话累计合计') }}</span><b>{{ usageTotal.total.toLocaleString() }}</b></div>
                    </template>
                  </div>
                </span>
                <button v-if="generating" class="send-btn is-stop" :title="$t('停止生成')" @click="stop"><v-icon size="16">mdi-stop</v-icon></button>
                <button v-else class="send-btn" :title="$t('发送（Enter）')" :disabled="!draft.trim()&&!attachments.length" @click="send"><v-icon size="16">mdi-arrow-up</v-icon></button>
              </div>
            </div>
          </div>
        </div>
      </section>
    </div>
    <AgentApprovalDialog :approval="currentApproval" :busy="approvalBusy" :error="approvalError"
      @decide="onApprovalDecide" />
  </div>
</template>
<script setup>
import { ref, reactive, computed, nextTick, onMounted, onUnmounted } from 'vue'
import { aiReal, aiModelsList, aiPresetsList, pickModel, aiSessionsList, aiSessionCreate,
  aiSessionDelete, aiSessionUpdate, aiMessagesList, aiMessageAppend, createChatStream,
  fillSqlToEditor, goAiSettings, schemaToContext, estimateTokensMessages, revertAgentFiles, redoAgentFiles,
 } from '../../api/ai.js'
import { getSilentPerms, setSilentPerm, warmSilentPerms, SILENT_PERM_ITEMS } from '../../api/ai-silent.js'
import { listAlwaysRules, removeAlwaysRule } from '../../api/ai.js'
import { guardGet, guardSet } from '../../api/guard-state.js'
import { fmtTime, mockSchema } from '../../api/tools.js'
import { dbSchema } from '../../api/tauri.js'
import { isReal, rawOf } from '../../api/real.js'
import { typeIcon, typeColor } from '../../mock/data.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
import AgentProcess from './agent/AgentProcess.vue'
import AgentText from './agent/AgentText.vue'
import AgentApprovalDialog from './agent/AgentApprovalDialog.vue'
import { createAgentState, applyAgentEvent, resolveApproval } from './agent/agent-events.js'

const props = defineProps({ asset: { type: Object, default: null }, preview: Boolean, panel: Boolean, assets: { type: Array, default: () => [] } })
const histCollapsed = ref(false)
const findOpen = ref(false), findKw = ref(''), findCase = ref(false), findWord = ref(false), findRegex = ref(false), findIndex = ref(0)
const findInput = ref(null), fileInput = ref(null)
const attachments = ref([])
const mentionOpen = ref(false), mentionKw = ref(''), mentionIndex = ref(0)
const mentionAssets = ref([]) // [{asset,status,tables,context,error,promise}] 多选引用，可逐个/全部清除
const mentionList = computed(() => (props.assets || [])
  .filter(a => !mentionKw.value || a.name.toLowerCase().includes(mentionKw.value.toLowerCase())).slice(0, 30))
const findMatches = computed(() => {
  if (!findKw.value) return []
  let re
  try {
    const src = findRegex.value ? findKw.value : findKw.value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
    re = new RegExp(findWord.value ? "\\b" + src + "\\b" : src, findCase.value ? "g" : "gi")
  } catch { return [] }
  const out = []
  messages.value.forEach((m, i) => { const n = (String(m.content || '').match(re) || []).length; for (let k = 0; k < n; k++) out.push(i) })
  return out
})
const findTotal = computed(() => findMatches.value.length)
function findNext(dir) {
  if (!findTotal.value) return
  findIndex.value = (findIndex.value + dir + findTotal.value) % findTotal.value
  const row = flow.value?.querySelectorAll('.message-row')[findMatches.value[findIndex.value]]
  row?.scrollIntoView({ block: 'center', behavior: 'smooth' })
}
function onDraftInput() {
  const m = draft.value.match(/@([^@\s]*)$/)
  if (m && (props.assets || []).length) { mentionOpen.value = true; mentionKw.value = m[1]; mentionIndex.value = 0 }
  else mentionOpen.value = false
}
function onDraftKeydown(e) {
  if (mentionOpen.value) {
    if (e.key === 'ArrowDown') { e.preventDefault(); mentionIndex.value = Math.min(mentionIndex.value + 1, mentionList.value.length - 1); return }
    if (e.key === 'ArrowUp') { e.preventDefault(); mentionIndex.value = Math.max(mentionIndex.value - 1, 0); return }
    if (e.key === 'Enter' && mentionList.value[mentionIndex.value]) { e.preventDefault(); pickMention(mentionList.value[mentionIndex.value]); return }
    if (e.key === 'Escape') { mentionOpen.value = false; return }
  }
  if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); send() }
}
const DB_TYPES = ['MySQL','MariaDB','PostgreSQL','SQLite','DuckDB','SQLServer','ClickHouse','Doris','StarRocks','TDengine','Cassandra','Elasticsearch','MongoDB','Redis']
function pickMention(a) {
  draft.value = draft.value.replace(/@([^@\s]*)$/, `@${a.name} `)
  mentionOpen.value = false
  if (!mentionAssets.value.some(e => e.asset.id === a.id)) {
    const entry = { asset: a, status: 'note', tables: 0, context: '', error: '', promise: null }
    mentionAssets.value.push(entry)
    entry.promise = fetchMentionSchema(entry)
  }
  nextTick(() => ta.value?.focus())
}
function removeMention(id) { mentionAssets.value = mentionAssets.value.filter(e => e.asset.id !== id) }
function clearMentions() { mentionAssets.value = [] }
// @ 引用真拉表结构：数据库连接走 db_schema，失败明确标注不假装带上；
// 非数据库连接只带连接信息。结果缓存于条目，发送时拼进 context。
async function fetchMentionSchema(entry) {
  const a = entry.asset
  const head = $t('引用连接：{0}（{1}{2}）', [a.name, a.type || a.kind || '', a.host ? ' ' + a.host + (a.port ? ':' + a.port : '') : ''])
  if (!DB_TYPES.includes(a.type) && !['mysql','postgres','sqlite','duckdb','sqlserver','clickhouse','doris','starrocks','tdengine','cassandra','elasticsearch','mongodb','redis'].includes(a.kind)) {
    entry.context = head; return
  }
  entry.status = 'loading'
  try {
    let res, note = ''
    if (isReal(a)) {
      const raw = rawOf(a)
      res = await dbSchema(raw, raw?.database || null)
    } else {
      res = mockSchema(rawOf(a)?.database || undefined); note = $t('（浏览器预览模拟表结构）')
    }
    entry.tables = (res?.tables || []).length
    entry.context = head + note + '\n' + schemaToContext(res, {
      dialect: a.type || a.kind || '', database: rawOf(a)?.database || res?.database || '',
      maxChars: 9000 })
    entry.status = 'ready'
  } catch (e) {
    entry.status = 'error'; entry.error = errText(e)
    entry.context = head + $t('（表结构拉取失败：{0}，回答时不要臆造该连接的表结构）', [entry.error])
  }
}
const MAX_IMAGES = 4
async function addAttachment(file) {
  if (!file) return
  if (!file.type?.startsWith('image/')) { error.value = $t('仅支持图片附件（png/jpeg/webp/gif）'); return }
  if (attachments.value.length >= MAX_IMAGES) { error.value = $t('单条消息最多带 {0} 张图片', [MAX_IMAGES]); return }
  try {
    const url = await fileToDataUrl(file)
    attachments.value.push({ name: file.name || $t('粘贴的图片'), url })
  } catch (e) { error.value = $t('图片读取失败：') + errText(e) }
}
// 图片转 base64 data URL 真传模型；大图先缩到最长边 1568 并转 jpeg 压缩
function fileToDataUrl(file) {
  return new Promise((resolve, reject) => {
    const reader = new FileReader()
    reader.onerror = () => reject(new Error($t('读取文件失败')))
    reader.onload = () => {
      const raw = String(reader.result || '')
      if (file.size < 800 * 1024 || file.type === 'image/gif') return resolve(raw)
      const img = new Image()
      img.onerror = () => resolve(raw)
      img.onload = () => {
        const scale = Math.min(1, 1568 / Math.max(img.width, img.height))
        if (scale >= 1 && file.size < 2 * 1024 * 1024) return resolve(raw)
        const canvas = document.createElement('canvas')
        canvas.width = Math.round(img.width * scale); canvas.height = Math.round(img.height * scale)
        canvas.getContext('2d').drawImage(img, 0, 0, canvas.width, canvas.height)
        resolve(canvas.toDataURL('image/jpeg', 0.85))
      }
      img.src = raw
    }
    reader.readAsDataURL(file)
  })
}
function onPaste(e) {
  const files = [...(e.clipboardData?.files || [])]
  if (files.length) { e.preventDefault(); files.forEach(addAttachment) }
}
function pickImage() { fileInput.value?.click() }
function onPickImage(e) { [...e.target.files].forEach(addAttachment); e.target.value = '' }
const silentOpen = ref(false)
const silentBtn = ref(null)
const silentPanelStyle = ref({})
const silentPerms = ref(getSilentPerms())
const silentItems = SILENT_PERM_ITEMS
let silentIgnoreDoc = false
// 开启写文件/命令/拦截/禁本地时高亮盾牌，表示有收紧或放宽的风险项
const silentAnyOn = computed(() => {
  const p = silentPerms.value
  return !!(p.silentWrite || p.silentCommand || p.blockUnmentioned || p.forbidLocal)
})
function placeSilentPanel() {
  const el = silentBtn.value
  if (!el) return
  const r = el.getBoundingClientRect()
  const w = 300
  const left = Math.max(8, Math.min(r.left, window.innerWidth - w - 8))
  const bottom = Math.max(8, window.innerHeight - r.top + 8)
  silentPanelStyle.value = {
    position: 'fixed', left: left + 'px', bottom: bottom + 'px', width: w + 'px', zIndex: 9999,
  }
}
function toggleSilentPanel() {
  if (silentOpen.value) { silentOpen.value = false; return }
  silentPerms.value = getSilentPerms()
  loadAgentPanel()
  placeSilentPanel()
  silentOpen.value = true
  // 同一次点击会冒泡到 document，跳过这一拍避免刚打开就被关掉
  silentIgnoreDoc = true
  nextTick(() => { silentIgnoreDoc = false })
}
async function onSilentToggle(key, on) {
  silentPerms.value = { ...(await setSilentPerm(key, on)) }
}
const agentSettings = ref({ max_steps: 50, approval_timeout_secs: 120, enabled_tools: null })
const disabledToolsText = ref('')
const alwaysRules = ref([])
const rawExempt = ref([])
async function loadAgentPanel() {
  silentPerms.value = await warmSilentPerms().catch(() => getSilentPerms())
  const saved = await guardGet('ai_agent_settings', null).catch(() => null)
  if (saved) {
    agentSettings.value = { ...agentSettings.value, ...saved }
    disabledToolsText.value = (saved.disabled_tools || []).join(',')
  }
  alwaysRules.value = await listAlwaysRules().catch(() => [])
  rawExempt.value = await guardGet('ai_raw_exempt_assets', []).catch(() => []) || []
}
async function saveAgentSettings() {
  const disabled = disabledToolsText.value.split(',').map((x) => x.trim()).filter(Boolean)
  await guardSet('ai_agent_settings', {
    max_steps: agentSettings.value.max_steps,
    approval_timeout_secs: agentSettings.value.approval_timeout_secs,
    disabled_tools: disabled,
    enabled_tools: null,
  }).catch((e) => { error.value = String(e?.message || e) })
}
async function removeAlways(id) {
  await removeAlwaysRule(id).catch(() => {})
  alwaysRules.value = await listAlwaysRules().catch(() => [])
}
async function clearAlways() {
  await removeAlwaysRule('*').catch(() => {})
  alwaysRules.value = []
}
async function toggleRawExempt(id, on) {
  const set = new Set(rawExempt.value.map(String))
  if (on) set.add(String(id)); else set.delete(String(id))
  rawExempt.value = [...set]
  await guardSet('ai_raw_exempt_assets', rawExempt.value)
    .catch((e) => { error.value = String(e?.message || e) })
}
function onSilentDocClick(e) {
  if (!silentOpen.value || silentIgnoreDoc) return
  if (e.target?.closest?.('.silent-panel') || e.target?.closest?.('.silent-wrap')) return
  silentOpen.value = false
}
async function reloadAll() {
  try {
    const [ms, ps, ss] = await Promise.all([aiModelsList(), aiPresetsList().catch(() => []), aiSessionsList().catch(() => sessions.value)])
    models.value = ms; presets.value = ps; sessions.value = ss
    if (!modelId.value) modelId.value = await pickModel(ms) || ''
    isMock.value = !real || !models.value.length
  } catch (e) { error.value = $t('刷新失败：') + errText(e) }
}
defineEmits(['close'])
const real = aiReal()
const kw = ref(''), draft = ref(''), error = ref('')
const models = ref([]), modelId = ref(''), presets = ref([]), presetId = ref('')
const sessions = ref([]), activeId = ref(null), messages = ref([])
const loading = ref(true), generating = ref(false), isMock = ref(false)
const copied = ref(''), flow = ref(null), ta = ref(null)
const currentApproval = ref(null), approvalBusy = ref(false), approvalError = ref('')
let mid = 0
// A17：run token 从发送点击起创建（含引用准备期），绑定 session/aiMsg/handle；
// 切会话先取消并等待收尾，超时则隔离（旧 run 回调只写自己的 aiMsg，
// 审批不弹到新会话、finally 不清新 run 状态）。
let activeRun = null
let runSeq = 0
const runsById = new Map() // approval 只存 _runId，避免 reactive proxy 身份比较失效
const isActiveRun = (run) => activeRun === run && activeId.value === run.sessionId
async function stopAndWaitRun(timeoutMs = 3000) {
  const run = activeRun
  if (!run) return
  run.cancelled = true
  run.handle?.cancel()
  if (currentApproval.value?._runId === run.id) currentApproval.value = null
  if (run.promise) {
    await Promise.race([run.promise.catch(() => {}),
      new Promise(r => setTimeout(r, timeoutMs))])
  }
  if (activeRun === run) { activeRun = null; generating.value = false }
}
const activeSession = computed(() => sessions.value.find(s => s.id === activeId.value))
const filteredSessions = computed(() => sessions.value.filter(s => (s.title || '').includes(kw.value)))
const usageTotal = computed(() => {
  let prompt = 0, completion = 0, total = 0, seen = false
  for (const m of messages.value) {
    const u = m.usage; if (!u) continue
    seen = true
    prompt += u.prompt_tokens ?? u.prompt ?? 0
    completion += u.completion_tokens ?? u.completion ?? 0
    total += u.total_tokens ?? u.total ?? 0
  }
  if (seen) return { prompt, completion, total }
  // 消息还没加载时用会话列表聚合的落库累计
  const sess = activeSession.value
  if (sess?.total_tokens) return { prompt: sess.prompt_tokens || 0,
    completion: sess.completion_tokens || 0, total: sess.total_tokens }
  return null
})
// 用量圈（A16）：上下文占用只用最后一轮 prompt usage；后端 Done usage
// 是全轮累计（add_usage），只能单独展示为累计用量，绝不拿来算占用
// 百分比（旧实现会错误显示接近/超过 100%）。无最后一轮 usage（后端
// 尚未补 last_usage、历史消息只有累计）时按历史 token 估算并标注。
const usageRing = computed(() => {
  const model = models.value.find(m => m.id === modelId.value)
  const window_ = model?.context_window || 128000
  const lastMsg = [...messages.value].reverse().find(m => m.lastUsage || m.usage)
  const last = lastMsg?.lastUsage || null
  const cum = lastMsg?.usage || null
  const cumPrompt = cum ? (cum.prompt_tokens ?? cum.prompt ?? 0) : null
  const cumCompletion = cum ? (cum.completion_tokens ?? cum.completion ?? 0) : null
  if (last) {
    const used = last.prompt_tokens ?? last.prompt ?? 0
    return { pct: Math.min(100, Math.round(used / window_ * 100)), used, window: window_,
      estimated: false, lastPrompt: used,
      lastCompletion: last.completion_tokens ?? last.completion ?? 0, cumPrompt, cumCompletion }
  }
  const used = estimateTokensMessages(messages.value)
  return { pct: Math.min(100, Math.round(used / window_ * 100)), used, window: window_,
    estimated: true, lastPrompt: null, lastCompletion: null, cumPrompt, cumCompletion }
})
const usagePanelOpen = ref(false)
let usageHoverTimer = null
let usageLeaveTimer = null
let usagePanelPinned = false // 点击打开则保持，直至再点或点外侧关闭
function openUsagePanel(pin = false) {
  usagePanelOpen.value = true
  if (pin) usagePanelPinned = true
}
function closeUsagePanel() {
  usagePanelOpen.value = false
  usagePanelPinned = false
  clearTimeout(usageHoverTimer); usageHoverTimer = null
  clearTimeout(usageLeaveTimer); usageLeaveTimer = null
}
function toggleUsagePanel() {
  if (usagePanelOpen.value && usagePanelPinned) closeUsagePanel()
  else { clearTimeout(usageLeaveTimer); usageLeaveTimer = null; openUsagePanel(true) }
}
function onUsageEnter() {
  clearTimeout(usageLeaveTimer); usageLeaveTimer = null
  clearTimeout(usageHoverTimer)
  if (usagePanelOpen.value) return
  usageHoverTimer = setTimeout(() => openUsagePanel(false), 1500)
}
function onUsageLeave() {
  clearTimeout(usageHoverTimer); usageHoverTimer = null
  if (usagePanelPinned) return
  clearTimeout(usageLeaveTimer)
  usageLeaveTimer = setTimeout(() => { if (!usagePanelPinned) usagePanelOpen.value = false }, 120)
}
function onUsageDocClick() {
  if (usagePanelOpen.value) closeUsagePanel()
}

function scrollBottom() { nextTick(() => { if (flow.value) flow.value.scrollTop = flow.value.scrollHeight }) }
function goSettings() { goAiSettings() }

async function loadMessages(sessionId) {
  messages.value = []
  if (!sessionId) return
  try {
    const list = await aiMessagesList(sessionId)
    messages.value = list.map(m => ({ id: m.id || ++mid, role: m.role, content: m.content || '',
      reasoning: m.reasoning_content || '', images: m.images || [],
      usage: m.total_tokens != null ? { prompt_tokens: m.prompt_tokens || 0,
        completion_tokens: m.completion_tokens || 0, total_tokens: m.total_tokens } : null }))
  } catch (e) { error.value = $t('历史消息加载失败：') + errText(e) }
  scrollBottom()
}
async function selectSession(s) {
  if (s.id === activeId.value) return
  await stopAndWaitRun()
  currentApproval.value = null
  activeId.value = s.id
  // 恢复该会话所用模型（已删除则保留当前选择）
  if (s.model_id && models.value.some(m => m.id === s.model_id)) modelId.value = s.model_id
  await loadMessages(s.id)
}
function onModelChange() {
  if (activeId.value) {
    const sess = activeSession.value
    if (sess) sess.model_id = modelId.value || null
    aiSessionUpdate(activeId.value, { modelId: modelId.value || '' }).catch(() => {})
  }
}
async function newSession() {
  await stopAndWaitRun()
  currentApproval.value = null
  error.value = ''
  try {
    const s = await aiSessionCreate('未命名会话', modelId.value || null)
    const item = { id: s?.id || ('sess-' + Date.now()), title: s?.title || '未命名会话',
      model_id: s?.model_id ?? (modelId.value || null),
      created_at: s?.created_at || Date.now(), updated_at: s?.updated_at || Date.now() }
    sessions.value.unshift(item); activeId.value = item.id; messages.value = []
    nextTick(() => ta.value?.focus())
  } catch (e) { error.value = $t('新建会话失败：') + errText(e) }
}
async function removeSession(s) {
  if (activeRun?.sessionId === s.id) await stopAndWaitRun()
  try {
    await aiSessionDelete(s.id)
    sessions.value = sessions.value.filter(x => x.id !== s.id)
    if (activeId.value === s.id) {
      activeId.value = sessions.value[0]?.id || null
      await loadMessages(activeId.value)
    }
  } catch (e) { error.value = $t('删除会话失败：') + errText(e) }
}

async function send() {
  const text = draft.value.trim()
  const images = attachments.value.map(a => a.url).filter(Boolean)
  if ((!text && !images.length) || generating.value) return
  error.value = ''
  if (!activeId.value) await newSession()
  if (!activeId.value) return
  const sessionId = activeId.value
  draft.value = ''; attachments.value = []
  messages.value.push({ id: ++mid, role: 'user', content: text, images })
  let title = null
  if (activeSession.value && (!activeSession.value.title || activeSession.value.title === '未命名会话' || activeSession.value.title === '新对话')) {
    title = text.slice(0, 24) || $t('图片消息')
    activeSession.value.title = title
  }
  aiMessageAppend(sessionId, 'user', text, { images }).catch(e => { error.value = $t('消息保存失败：') + errText(e) })
  // 标题与所用模型同步落库，重启/切会话可恢复
  aiSessionUpdate(sessionId, { title, modelId: modelId.value || '' }).catch(() => {})
  if (activeSession.value) activeSession.value.model_id = modelId.value || null
  // reactive：agent.blocks 原地增删必须走响应式代理，否则卡片 computed 不更新
  const aiMsg = reactive({ id: ++mid, role: 'assistant', content: '', reasoning: '', streaming: true, usage: null, lastUsage: null, agent: createAgentState() })
  messages.value.push(aiMsg)
  generating.value = true; scrollBottom()
  // run token 在引用准备前创建，准备期点停止/切会话都能取消且不启动
  const run = { id: ++runSeq, sessionId, aiMsg, handle: null, cancelled: false, promise: null, _resolve: null }
  run.promise = new Promise(r => { run._resolve = r }) // 准备期切会话也能等它收尾
  activeRun = run; runsById.set(run.id, run)
  const preset = presets.value.find(p => p.id === presetId.value)
  const history = messages.value.filter(m => !m.streaming)
    .map(m => ({ role: m.role, content: m.content, ...(m.images?.length ? { images: m.images } : {}) }))
  // @ 引用：等表结构拉取完成再拼 context（失败条目带失败说明，不阻塞发送）
  await Promise.allSettled(mentionAssets.value.map(e => e.promise).filter(Boolean))
  const mentionContext = mentionAssets.value.map(e => e.context).filter(Boolean).join('\n\n')
  const failed = mentionAssets.value.filter(e => e.status === 'error')
  if (failed.length && isActiveRun(run)) error.value = $t('引用连接表结构拉取失败：') + failed.map(e => e.asset.name).join('、') + $t('（已在上下文中标注）')
  const runPromise = (async () => {
  try {
    if (run.cancelled) {
      applyAgentEvent(aiMsg.agent, { kind: 'cancelled' }, { t: $t })
      aiMsg.content = $t('（已停止生成）')
      return
    }
    const handle = createChatStream({
      modelId: modelId.value || null,
      scene: preset?.scene || 'general',
      presetId: presetId.value || null,
      messages: history,
      context: mentionContext || (props.asset ? $t('当前连接：{0}（{1}）', [props.asset.name, props.asset.type || '']) : null),
      mentionedAssetIds: mentionAssets.value.map(e => String(e.asset?.id)).filter(Boolean),
      maxSteps: agentSettings.value.max_steps || null,
      approvalTimeoutSecs: agentSettings.value.approval_timeout_secs || null,
      onDelta: (d, full) => { aiMsg.content = full; applyAgentEvent(aiMsg.agent, { kind: 'text', text: d }, { t: $t }); scrollBottom() },
      onReasoning: (d, full) => { aiMsg.reasoning = full; applyAgentEvent(aiMsg.agent, { kind: 'thinking', text: d }, { t: $t }); scrollBottom() },
      onAgentEvent: (raw) => {
        const ev = applyAgentEvent(aiMsg.agent, raw, { t: $t })
        if (ev?.kind === 'approval' && ev.approval) {
          const approval = ev.approval
          // 审批绑定 session/run/aiMsg（A17）：只在所属会话为当前会话时弹窗；
          // 已切走的 run 自动拒绝，不让工具悬挂、也不弹到新会话上
          approval._runId = run.id; approval._sessionId = sessionId
          if (isActiveRun(run) && !run.cancelled) {
            approvalError.value = ''
            currentApproval.value = approval
          } else {
            run.handle?.respondApproval(approval, 'deny').catch(() => {})
            resolveApproval(aiMsg.agent, approval.id, 'deny')
          }
        }
        if (ev?.kind === 'approval_resolved' && currentApproval.value?._runId === run.id
          && (raw.approval_id === currentApproval.value.id || raw.approvalId === currentApproval.value.id))
          currentApproval.value = null
        if ((ev?.kind === 'done' || ev?.kind === 'error' || ev?.kind === 'cancelled')
          && currentApproval.value?._runId === run.id)
          currentApproval.value = null
        if (isActiveRun(run)) scrollBottom()
      },
      onUsage: (u, meta) => { if (u) aiMsg.usage = u; if (meta?.lastUsage) aiMsg.lastUsage = meta.lastUsage },
    })
    run.handle = handle
    if (run.cancelled) handle.cancel()
    if (isActiveRun(run)) isMock.value = handle.mock
    const r = await handle.promise
    aiMsg.content = r.text
    if (r.reasoning) aiMsg.reasoning = r.reasoning
    if (r.usage) aiMsg.usage = r.usage
    if (r.lastUsage) aiMsg.lastUsage = r.lastUsage
    // 真实终局事件已落位时不合成覆盖（step_limit/partial 不被冲成 done，A07）
    if (aiMsg.agent.status === 'running')
      applyAgentEvent(aiMsg.agent, { kind: r.cancelled ? 'cancelled' : 'done',
        stopped_reason: r.stoppedReason }, { t: $t })
    if (r.cancelled) aiMsg.content = (r.text || '') + (r.text ? $t('\n\n（已停止生成）') : $t('（已停止生成）'))
    if (aiMsg.content || aiMsg.reasoning)
      aiMessageAppend(sessionId, 'assistant', aiMsg.content,
        { usage: aiMsg.usage, reasoning_content: aiMsg.reasoning }).catch(() => {})
  } catch (e) {
    aiMsg.content = aiMsg.content || ''
    applyAgentEvent(aiMsg.agent, { kind: 'error', error: errText(e) }, { t: $t })
    if (isActiveRun(run)) error.value = $t('生成失败：') + errText(e)
    if (aiMsg.content || aiMsg.reasoning)
      aiMessageAppend(sessionId, 'assistant', aiMsg.content,
        { usage: aiMsg.usage, reasoning_content: aiMsg.reasoning }).catch(() => {})
  } finally {
    aiMsg.streaming = false
    if (currentApproval.value?._runId === run.id) currentApproval.value = null
    runsById.delete(run.id)
    // 旧 run 收尾不得清掉新 run 的生成状态（A17 隔离）
    if (activeRun === run) { activeRun = null; generating.value = false }
    if (activeId.value === sessionId) scrollBottom()
  }
  })()
  try { await runPromise } finally { run._resolve?.() }
}
function stop() {
  if (!activeRun) return
  activeRun.cancelled = true
  activeRun.handle?.cancel()
  if (currentApproval.value?._runId === activeRun.id) currentApproval.value = null
}
async function copyCode(key, text) { try { await navigator.clipboard.writeText(text); copied.value = key } catch {} }
function fillCode(code) {
  // 只填入编辑器（pending fill + 事件），不自动执行
  fillSqlToEditor(props.asset, code)
}
// 危险操作审批决定：回传后端（mock 剧本在本地等待），失败保留弹窗并报错
async function onApprovalDecide(decision) {
  const approval = currentApproval.value
  if (!approval || approvalBusy.value) return
  approvalBusy.value = true; approvalError.value = ''
  try {
    // 回传与卡片更新都走审批绑定的 run/aiMsg，不取最后一个 agent 消息
    const run = runsById.get(approval._runId)
    const r = await run?.handle?.respondApproval(approval, decision)
    if (r?.alwaysError) approvalError.value = $t('已批准执行，但长期授权规则保存失败：') + r.alwaysError
    if (run?.aiMsg) resolveApproval(run.aiMsg.agent, approval.id, decision)
    if (currentApproval.value?.id === approval.id) currentApproval.value = null
  } catch (e) {
    approvalError.value = $t('审批结果发送失败：') + errText(e)
  } finally { approvalBusy.value = false }
}
// 文件变更撤销：后端 ai_file_revert，成功后行内标记已撤销
async function onRevertFile(block, file) {
  // 传整个文件对象，api 层优先 ledger_id（A10），远端无账本直接拒绝
  try { await revertAgentFiles([file]); file.reverted = true; file.redoable = true }
  catch (e) {
    if (window.confirm($t('撤销冲突：{0}。强制覆盖当前内容撤销？', [errText(e)]))) {
      try { await revertAgentFiles([file], true); file.reverted = true; file.redoable = true }
      catch (e2) { error.value = $t('撤销失败：') + errText(e2) }
    } else error.value = $t('撤销失败：') + errText(e)
  }
}
async function onRedoFile(block, file) {
  try { await redoAgentFiles([file]); file.reverted = false; file.redoable = false }
  catch (e) { error.value = $t('重做失败：') + errText(e) }
}
async function onRevertAll(block) {
  // 逐项撤销并逐项标记（A10）：远端无账本跳过并明示，单项失败不连坐
  const targets = block.files.filter(f => !f.reverted && !(f.remote && !f.ledger_id))
  const skipped = block.files.filter(f => !f.reverted && f.remote && !f.ledger_id).length
  const failures = []
  for (const f of targets) {
    try { await revertAgentFiles([f]); f.reverted = true; f.redoable = true }
    catch (e) { failures.push(`${f.path}：${errText(e)}`) }
  }
  const notes = []
  if (skipped) notes.push($t('{0} 个远端文件无账本记录，不支持远端撤销，已跳过', [skipped]))
  if (failures.length) notes.push($t('撤销失败：') + failures.join('；'))
  if (notes.length) error.value = notes.join('；')
}

onMounted(async () => {
  try {
    const [ms, ps, ss] = await Promise.all([
      aiModelsList().catch(e => { error.value = $t('模型列表加载失败：') + errText(e); return [] }),
      aiPresetsList().catch(() => []),
      aiSessionsList().catch(e => { error.value = $t('会话列表加载失败：') + errText(e); return [] }),
    ])
    models.value = ms; presets.value = ps; sessions.value = ss
    // 优先恢复最近会话所用模型，其次默认模型
    const sessModel = sessions.value[0]?.model_id
    modelId.value = (sessModel && ms.some(m => m.id === sessModel)) ? sessModel
      : await pickModel(ms) || ''
    isMock.value = !real || !models.value.length
    if (sessions.value.length) { activeId.value = sessions.value[0].id; await loadMessages(activeId.value) }
  } finally { loading.value = false }
  // 报错「问 AI」预填入口：只填输入框，不自动发送
  try {
    const raw = localStorage.getItem('lmdesk-ai-ask')
    if (raw) {
      localStorage.removeItem('lmdesk-ai-ask')
      const ask = JSON.parse(raw)
      if (ask?.text && Date.now() - (ask.at || 0) < 5 * 60 * 1000) {
        draft.value = ask.text
        const p = presets.value.find(x => x.scene === ask.scene)
        if (p) presetId.value = p.id
      }
    }
  } catch {}
  nextTick(() => ta.value?.focus())
  document.addEventListener('click', onUsageDocClick)
  document.addEventListener('click', onSilentDocClick)
})
onUnmounted(() => {
  if (activeRun) { activeRun.cancelled = true; activeRun.handle?.cancel() }
  document.removeEventListener('click', onUsageDocClick)
  document.removeEventListener('click', onSilentDocClick)
  clearTimeout(usageHoverTimer)
  clearTimeout(usageLeaveTimer)
})
</script>
<style scoped>
/* 参考实现 LLMWindow-*.css / use-conversation-auto-scroll-*.css / Index-*.css 数值 */
.llm-window{height:100%;min-height:0;padding:0 8px 8px;background:var(--bg)}
/* 参考实现 Agent 面板形态：左侧宽面板，顶部搜索/历史/+，底部输入卡 */
.llm-window.panel{padding:0;background:transparent}
.llm-window.panel .ll-session{position:relative;flex-direction:column;background:var(--surface);border-radius:8px;min-width:0;padding-left:0}
.llm-window.panel .session-header{display:none}
.llm-window.panel .no-model{display:none}
.llm-window.panel .content-shell{border:none;background:transparent}
.llm-window.panel .content-card{padding:12px 14px}
.llm-window.panel .empty-tip{font-size:13px}
.llm-window.panel .input-container{margin-top:8px}
.llm-window.panel .llm-history{width:200px;min-width:200px;margin-right:0;padding:8px 6px;background:var(--bg);border-radius:0;
  transition:width .22s var(--ease,ease),min-width .22s var(--ease,ease),padding .22s var(--ease,ease),opacity .18s var(--ease,ease)}
.llm-window.panel .llm-history.collapsed{width:0;min-width:0;padding-left:0;padding-right:0;opacity:0;pointer-events:none}
.panel-tools{display:flex;align-items:center;gap:2px;height:32px;flex:none;padding:0 4px}
.hist-toggle{position:absolute;left:-1px;top:50%;z-index:5;transform:translateY(-50%);
  width:14px;height:36px;padding:0;border:1px solid var(--border-soft);border-left:none;
  border-radius:0 4px 4px 0;background:var(--surface-2);color:var(--muted);
  display:inline-flex;align-items:center;justify-content:center;cursor:pointer}
.hist-toggle:hover{background:var(--hover);color:var(--text)}
.hist-toggle .hist-chev{transition:transform .22s var(--ease,ease)}
.hist-toggle .hist-chev.flipped{transform:rotate(180deg)}
.llm-history.overlay{position:absolute;z-index:5;height:calc(100% - 8px);background:var(--surface);box-shadow:var(--shadow)}
.llm-split{height:100%;display:flex;position:relative}
.llm-history{width:220px;min-width:220px;flex:none;display:flex;flex-direction:column;margin-right:6px;
  border-radius:8px;overflow:hidden;padding:6px}
.history-toolbar{padding-bottom:10px}
.agents-filter-input{width:100%;height:30px;padding:0 10px;background:var(--input-bg);border-radius:8px;
  border:2px solid var(--input-border);margin-bottom:6px;font-size:12px;outline:none;color:var(--text)}
.agents-filter-input:focus{border-color:var(--input-focus)}
.new-session-btn{width:100%;height:28px;border-radius:6px;font-size:12px;justify-content:center}
.history-list{flex:1;min-height:0;overflow-y:auto}
.history-item{width:100%;height:28px;display:flex;align-items:center;gap:6px;padding:4px 8px 4px 12px;
  margin-bottom:2px;border:0;border-radius:8px;font-size:12px;text-align:left;cursor:pointer;color:var(--text-2);
  transition:background-color .2s var(--ease)}
.history-item:hover,.history-item.active{background:var(--active)}
.item-title{flex:1;min-width:0;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.item-time{flex:none;font-size:11px;color:var(--muted)}
.delete-btn{display:none;flex:none}
.history-item:hover .delete-btn{display:block}
.history-item:hover .item-time{display:none}
.history-state{padding:14px 12px;font-size:12px;color:var(--muted)}
.token{font-size:11px;line-height:1.7;color:var(--muted);padding:8px 6px 2px}
.ll-session{flex:1;min-width:0;display:flex;height:100%;min-height:0;padding-left:1px}
.session-panel{flex:1;min-width:0;display:grid;grid-template-rows:minmax(0,1fr) auto;background:transparent;overflow:hidden}
.card-container{position:relative;display:flex;min-height:0;overflow:hidden;padding-bottom:10px;background:transparent}
.content-shell{position:relative;flex:1;height:100%;min-height:0;display:flex;flex-direction:column;
  border-radius:8px;border:1px solid var(--border-soft);background:var(--surface);overflow:hidden}
.session-header{display:flex;align-items:center;gap:12px;min-height:28px;padding:4px 14px 2px;background:transparent;flex:none}
.session-title{min-width:0;max-width:min(720px,100%);overflow:hidden;text-overflow:ellipsis;white-space:nowrap;
  font-size:13px;line-height:1.35;font-weight:600;opacity:.72}
.session-header-actions{display:inline-flex;align-items:center;gap:4px;flex-shrink:0;margin-left:auto}
.lm-tag.mock{color:var(--warning)}
.no-model{display:flex;align-items:center;gap:10px;margin:8px 14px 0;flex:none}
.conversation-body{position:relative;flex:1;min-height:0}
.content-card{overflow-y:auto;overflow-anchor:none;padding:16px 32px}
.empty-tip{font-size:12px;color:var(--muted);margin:10px 0 14px;padding:0 4px;line-height:1.7}
.message-row{display:flex;flex-direction:column;align-items:center;width:100%;padding:8px 0}
.message-row.role-user{align-items:flex-end;padding:24px 0}
.message-card{width:fit-content;max-width:min(86%,900px);border:0;border-radius:8px;padding:10px 12px;background:transparent}
.card-user{color:var(--text);background:var(--surface-2);font-size:14px;letter-spacing:.6px;line-height:1.55;
  white-space:pre-wrap;word-break:break-word}
.card-assistant{width:min(92%,960px);max-width:min(92%,960px);padding:2px 0;background:transparent;
  font-size:13px;line-height:1.6}
.sp{flex:1}
.message-meta{display:flex;align-items:center;justify-content:flex-end;gap:6px;margin-top:6px;
  color:var(--muted);font-size:11px;line-height:1.5}
.usage-one{font-size:11px}
.lm-btn.sm{padding:0 8px;font-size:12px}
.thinking{padding-top:4px}
.input-container{flex:0 0 auto;position:relative;z-index:2;min-width:0;background:transparent}
.input-shell{display:flex;flex-direction:column;min-height:112px;padding:12px 16px;
  border:1px solid var(--border-soft);border-radius:8px;box-sizing:border-box;background:var(--surface)}
.message-input{width:100%;height:auto;min-height:48px;max-height:240px;padding:0;outline:none;border:none;
  background:none;resize:none;box-sizing:border-box;font-size:13px;line-height:1.5;color:var(--text)}
.toolbar{display:flex;align-items:center;gap:6px;flex-wrap:wrap;min-width:0;padding-top:4px;
  padding-left:8px;padding-right:8px;border-top:1px solid var(--border-soft)}
.toolbar-pill{height:32px;min-width:80px;max-width:220px;padding:0 24px 0 9px;border:1px solid var(--border-soft);
  border-radius:8px;background:var(--hover);color:var(--text-2);font-size:11px;font-weight:500;cursor:pointer;
  appearance:none;-webkit-appearance:none;
  background-image:url("data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' width='14' height='14' viewBox='0 0 24 24'%3E%3Cpath fill='%23888' d='M7.4 8.6 12 13.2l4.6-4.6L18 10l-6 6-6-6z'/%3E%3C/svg%3E");
  background-repeat:no-repeat;background-position:right 6px center}
.send-btn{width:32px;min-width:32px;height:32px;padding:0;border:0;border-radius:999px;background:var(--primary);
  color:#fff;display:inline-flex;align-items:center;justify-content:center;flex:none}
.send-btn:disabled{background:var(--input-disabled);color:var(--surface);cursor:not-allowed}
.send-btn.is-stop{background:var(--warning);color:#fff}
.hint{font-size:11px;margin-right:4px}

/* ---- Agent 面板细节（参考实现量测：顶图标 28、开始新对话左距约 41、输入卡独立） ---- */
.llm-window.panel .panel-tools{height:37px;padding:5px 12px 0 4px}
.llm-window.panel .content-card{padding:12px 14px}
.llm-window.panel .empty-tip{font-size:13px;margin:0;padding:0}
.llm-window.panel .card-container{padding-bottom:6px}
.llm-window.panel .input-shell{min-height:104px;padding:10px 10px 8px}
.llm-window.panel .toolbar{flex-wrap:nowrap;gap:4px;padding-left:0;padding-right:0}
.llm-window.panel .toolbar-pill{flex:1 1 auto;min-width:96px;max-width:140px;height:28px;padding:0 20px 0 8px;font-size:11px}
.llm-window.panel .add-model{flex:0 0 auto;min-width:0;max-width:none;padding:0 10px;white-space:nowrap}
.llm-window.panel .preset-sel{flex:1 1 110px;min-width:110px}
.llm-window.panel .model-sel:not(.preset-sel){flex:1 1 100px;min-width:100px}
.llm-window.panel .toolbar-icon,.llm-window.panel .send-btn{width:28px;min-width:28px;height:28px}
.llm-window.panel .usage-ring{margin-right:0}
.llm-window.panel .sp{flex:1 1 0;min-width:2px}
.panel-tools .lm-icon-btn{width:28px;height:28px;border-radius:8px}
.panel-tools .lm-icon-btn.on{background:var(--active);color:var(--text)}
.find-bar{position:absolute;top:6px;right:12px;z-index:6;display:flex;align-items:center;gap:4px;
  background:var(--surface);border-radius:6px;box-shadow:var(--shadow);padding:6px 8px}
.find-input{display:flex;align-items:center;gap:2px;border:1.5px solid var(--text);border-radius:4px;padding:0 4px 0 8px;height:32px}
.find-input input{border:none;outline:none;background:transparent;font-size:12.5px;color:var(--text);width:190px}
.find-opt{font-size:11px;color:var(--muted);padding:3px 5px;border-radius:4px}
.find-opt.on{background:var(--primary-soft);color:var(--primary)}
.find-count{font-size:12px;color:var(--text-2);padding:0 6px;border-right:1px solid var(--border-soft)}
.find-close{color:var(--danger)}
.history-pop{position:absolute;top:44px;right:36px;z-index:6;width:280px;background:var(--surface);
  border-radius:8px;box-shadow:var(--shadow);padding:12px}
.history-pop-search{width:100%;height:32px;padding:0 10px;background:var(--input-light-bg);border:none;border-radius:6px;
  font-size:12.5px;outline:none;color:var(--text);box-sizing:border-box}
.history-pop-list{max-height:320px;overflow:auto;margin-top:8px}
.mention-pop{position:absolute;left:12px;bottom:calc(100% + 6px);z-index:7;width:260px;max-height:360px;overflow:auto;
  background:var(--surface);border-radius:8px;box-shadow:var(--shadow);padding:6px}
.mention-item{display:flex;align-items:center;gap:10px;width:100%;padding:7px 10px;border-radius:6px;text-align:left}
.mention-item.on{background:var(--primary-soft)}
.mention-main{display:flex;flex-direction:column;min-width:0}
.mention-name{font-size:13px;color:var(--text);white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.mention-sub{font-size:11px;color:var(--muted)}
.mention-empty{text-align:center;color:var(--muted);font-size:12px;padding:24px 0}
.attach-row{display:flex;flex-wrap:wrap;gap:6px;padding-bottom:8px}
.attach-chip{display:inline-flex;align-items:center;gap:6px;background:var(--surface-2);border:1px solid var(--border-soft);
  border-radius:6px;padding:3px 8px;font-size:11.5px;color:var(--text-2)}
.attach-chip img{width:26px;height:26px;object-fit:cover;border-radius:4px}
.toolbar-icon{width:32px;height:32px;flex:none;border:1px solid var(--border-soft);border-radius:8px;background:var(--surface);
  color:var(--text-2);display:inline-flex;align-items:center;justify-content:center}
.toolbar-icon:hover{background:var(--hover);color:var(--text)}
.toolbar-icon.on{color:var(--primary);border-color:var(--primary)}
.silent-wrap{position:relative;flex:none}
.silent-panel{padding:14px 14px 10px;border-radius:12px;border:1px solid var(--border);
  background:var(--card,var(--surface,#fff));box-shadow:0 10px 28px rgba(0,0,0,.14);
  display:flex;flex-direction:column;gap:2px;box-sizing:border-box}
.silent-title{font-size:14px;font-weight:600;color:var(--text);margin-bottom:8px}
.silent-note{font-size:12px;line-height:1.55;color:var(--text-2);background:var(--surface-2,#f3f4f6);border-radius:8px;padding:10px 12px;margin-bottom:8px}
.silent-row{display:flex;align-items:center;gap:10px;min-height:40px;padding:2px 2px;cursor:pointer;border-radius:6px}
.silent-row:hover{background:var(--hover)}
.silent-ico{flex:none;color:var(--muted);width:20px;height:20px;display:inline-flex;align-items:center;justify-content:center}
.silent-label{flex:1;font-size:13px;color:var(--text)}
.silent-sep{height:1px;background:var(--border-soft);margin:6px 0}
.add-model{display:inline-flex;align-items:center;gap:4px;padding:0 12px;cursor:pointer;
  background-image:none;min-width:0}
.usage-ring{position:relative;width:20px;height:20px;flex:none;margin-right:2px;display:inline-flex;cursor:pointer}
.usage-ring svg{display:block}
.usage-panel{position:absolute;bottom:calc(100% + 6px);right:-4px;z-index:40;min-width:240px;padding:12px 14px;border-radius:10px;border:1px solid var(--border);background:var(--card,var(--bg));box-shadow:0 8px 24px rgba(0,0,0,.12);display:flex;flex-direction:column;gap:6px}
.usage-panel::after{content:'';position:absolute;top:100%;left:0;right:0;height:8px}
.usage-panel-title{font-size:12px;font-weight:600;color:var(--text);margin-bottom:2px}
.usage-panel-row{display:flex;align-items:center;justify-content:space-between;gap:12px;font-size:12px;color:var(--text)}
.usage-panel-row span{color:var(--muted)}
.usage-panel-row b{font-weight:600;font-variant-numeric:tabular-nums;white-space:nowrap}
.usage-panel-row.muted{color:var(--muted);justify-content:flex-start}
.usage-panel-sep{height:1px;background:var(--border);margin:4px 0}
.usage-bar{height:4px;border-radius:2px;background:var(--border);overflow:hidden}
.usage-bar i{display:block;height:100%;border-radius:2px;transition:width .2s ease}
.msg-images{display:flex;flex-wrap:wrap;gap:6px;margin-bottom:6px}
.msg-images img{max-width:220px;max-height:220px;border-radius:6px;object-fit:cover}
.mention-status{color:var(--muted);font-size:11px}
.reasoning{margin-bottom:8px;border:1px solid var(--border-soft);border-radius:6px;padding:6px 10px;background:var(--surface-2)}
.reasoning summary{cursor:pointer;font-size:12px;color:var(--muted)}
.reasoning-body{white-space:pre-wrap;word-break:break-word;font-size:12px;color:var(--text-2);margin-top:6px;line-height:1.6}
.send-btn:disabled{background:#D8D8DA;color:#fff}
</style>
<!-- 与 .lm-menu 同款：用 keyframes；并对 html.no-anim 放行（否则动画被压成 0） -->
<style>
@keyframes silent-pop-in{from{opacity:0;transform:translateY(8px) scale(.96)}to{opacity:1;transform:none}}
@keyframes silent-pop-out{from{opacity:1;transform:none}to{opacity:0;transform:translateY(8px) scale(.96)}}
.silent-panel-anchor{transform-origin:bottom left}
.silent-pop-enter-active{animation:silent-pop-in .2s cubic-bezier(.4,0,.2,1) both}
.silent-pop-leave-active{animation:silent-pop-out .16s cubic-bezier(.4,0,.2,1) both;pointer-events:none}
html.no-anim .silent-pop-enter-active{animation-duration:.2s!important}
html.no-anim .silent-pop-leave-active{animation-duration:.16s!important}
</style>
