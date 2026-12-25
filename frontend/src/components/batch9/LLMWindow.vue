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
                <span v-if="pendingContext" class="lm-tag" :title="aiContextSummary(pendingContext)"><v-icon size="12">mdi-target</v-icon>{{ $t('场景上下文') }}{{ pendingContext.asset_name ? ' · ' + pendingContext.asset_name : '' }}{{ pendingContext.selection?.table ? ' · ' + pendingContext.selection.table : '' }}</span>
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
                            <span class="silent-label">{{ $t(it.label) }}
                              <span v-if="it.desc" class="silent-desc">{{ $t(it.desc) }}</span>
                            </span>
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
                        <div v-for="r in alwaysRules" :key="r.id" class="silent-row silent-rule-row">
                          <span class="silent-label silent-rule-label"
                            :class="{expanded: expandedRules.has(r.id)}"
                            :title="ruleText(r)"
                            @click="toggleRuleExpand(r.id)">{{ ruleText(r) }}</span>
                          <button class="lm-btn ghost silent-rule-revoke" @click="removeAlways(r.id)">{{ $t('撤销') }}</button>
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
  fillSqlToEditor, goAiSettings, schemaToContext, revertAgentFiles, redoAgentFiles,
  extractToolEvidence,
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
import { fileToDataUrl, computeUsageTotal, computeUsageRing } from './llm-window-utils.js'
import { takeAiAsk, aiContextSummary } from '../../ai-context.js'

const props = defineProps({ asset: { type: Object, default: null }, preview: Boolean, panel: Boolean, assets: { type: Array, default: () => [] } })
const histCollapsed = ref(false), attachments = ref([])
const findOpen = ref(false), findKw = ref(''), findCase = ref(false), findWord = ref(false), findRegex = ref(false), findIndex = ref(0)
const findInput = ref(null), fileInput = ref(null)
const mentionOpen = ref(false), mentionKw = ref(''), mentionIndex = ref(0)
const mentionAssets = ref([]) // [{asset,status,tables,context,error,promise}] 多选引用，可逐个/全部清除
const pendingContext = ref(null) // 场景问 AI 的类型化信封，发送时拼入并清除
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
  flow.value?.querySelectorAll('.message-row')[findMatches.value[findIndex.value]]
    ?.scrollIntoView({ block: 'center', behavior: 'smooth' })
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
const removeMention = (id) => { mentionAssets.value = mentionAssets.value.filter(e => e.asset.id !== id) }
const clearMentions = () => { mentionAssets.value = [] }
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
  try { attachments.value.push({ name: file.name || $t('粘贴的图片'), url: await fileToDataUrl(file) }) }
  catch (e) { error.value = $t('图片读取失败：') + errText(e) }
}
function onPaste(e) {
  const files = [...(e.clipboardData?.files || [])]
  if (files.length) { e.preventDefault(); files.forEach(addAttachment) }
}
function pickImage() { fileInput.value?.click() }
function onPickImage(e) { [...e.target.files].forEach(addAttachment); e.target.value = '' }
const silentOpen = ref(false), silentBtn = ref(null), silentPanelStyle = ref({})
const silentPerms = ref(getSilentPerms())
const silentItems = SILENT_PERM_ITEMS
let silentIgnoreDoc = false
// 开启写文件/命令/拦截/禁本地时高亮盾牌，表示有收紧或放宽的风险项
const silentAnyOn = computed(() => {
  const p = silentPerms.value
  return !!(p.fullTrust || p.aiSmartReview || p.silentWrite || p.silentCommand || p.blockUnmentioned || p.forbidLocal)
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
const expandedRules = ref(new Set())
function ruleText(r) {
  return [r.tool, r.path_prefix, r.command_prefix, r.asset_id]
    .filter(Boolean).join(' · ')
}
function toggleRuleExpand(id) {
  const set = new Set(expandedRules.value)
  set.has(id) ? set.delete(id) : set.add(id); expandedRules.value = set
}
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
  await guardSet('ai_agent_settings', { max_steps: agentSettings.value.max_steps,
    approval_timeout_secs: agentSettings.value.approval_timeout_secs,
    disabled_tools: disabled, enabled_tools: null })
    .catch((e) => { error.value = String(e?.message || e) })
}
async function removeAlways(id) {
  await removeAlwaysRule(id).catch(() => {})
  alwaysRules.value = await listAlwaysRules().catch(() => [])
}
const clearAlways = async () => { await removeAlwaysRule('*').catch(() => {}); alwaysRules.value = [] }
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
let activeRun = null, runSeq = 0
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
const usageTotal = computed(() => computeUsageTotal(messages.value, activeSession.value))
const usageRing = computed(() => computeUsageRing(messages.value, models.value, modelId.value))
const usagePanelOpen = ref(false)
let usageHoverTimer = null, usageLeaveTimer = null
let usagePanelPinned = false // 点击打开则保持，直至再点或点外侧关闭
function openUsagePanel(pin = false) { usagePanelOpen.value = true; if (pin) usagePanelPinned = true }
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
function onUsageDocClick() { if (usagePanelOpen.value) closeUsagePanel() }
function scrollBottom() { nextTick(() => { if (flow.value) flow.value.scrollTop = flow.value.scrollHeight }) }
function goSettings() { goAiSettings() }

async function loadMessages(sessionId) {
  messages.value = []
  if (!sessionId) return
  try {
    const list = await aiMessagesList(sessionId)
    messages.value = list.map(m => ({ id: m.id || ++mid, role: m.role, content: m.content || '',
      reasoning: m.reasoning_content || '', images: m.images || [],
      tool_calls: m.tool_calls || [],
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
      context: [mentionContext, aiContextSummary(pendingContext.value),
        !mentionContext && props.asset ? $t('当前连接：{0}（{1}）', [props.asset.name, props.asset.type || '']) : '']
        .filter(Boolean).join('\n\n') || null,
      mentionedAssetIds: [...new Set([...mentionAssets.value.map(e => String(e.asset?.id)),
        pendingContext.value?.asset_id].filter(Boolean))],
      maxSteps: agentSettings.value.max_steps || null,
      approvalTimeoutSecs: agentSettings.value.approval_timeout_secs || null,
      // 工具证据回流（A16）：后端按 sessionId 读已落库证据，
      // 并直传本会话内存中的已完成工具记录，防下一轮重复执行
      sessionId,
      toolEvidence: messages.value.flatMap(m => m.tool_calls || []),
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
    run.handle = handle; pendingContext.value = null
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
    aiMsg.tool_calls = extractToolEvidence(aiMsg.agent)
    if (aiMsg.content || aiMsg.reasoning || aiMsg.tool_calls.length)
      aiMessageAppend(sessionId, 'assistant', aiMsg.content,
        { usage: aiMsg.usage, reasoning_content: aiMsg.reasoning,
          tool_calls: aiMsg.tool_calls }).catch(() => {})
  } catch (e) {
    aiMsg.content = aiMsg.content || ''
    applyAgentEvent(aiMsg.agent, { kind: 'error', error: errText(e) }, { t: $t })
    if (isActiveRun(run)) error.value = $t('生成失败：') + errText(e)
    aiMsg.tool_calls = extractToolEvidence(aiMsg.agent)
    if (aiMsg.content || aiMsg.reasoning || aiMsg.tool_calls.length)
      aiMessageAppend(sessionId, 'assistant', aiMsg.content,
        { usage: aiMsg.usage, reasoning_content: aiMsg.reasoning,
          tool_calls: aiMsg.tool_calls }).catch(() => {})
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
  // 场景「问 AI」预填入口：类型化信封只填输入框，不自动发送；
  // asset_id 能对上连接时自动 @ 引用（按 id 精确匹配，不按名称猜）
  const ask = takeAiAsk()
  if (ask) {
    draft.value = ask.text; pendingContext.value = ask
    const p = presets.value.find(x => x.scene === ask.scene)
    if (p) presetId.value = p.id
    const hit = (props.assets || []).find(a => String(a.raw?.id ?? a.id) === ask.asset_id)
    if (hit && !mentionAssets.value.some(e => e.asset.id === hit.id)) {
      const entry = { asset: hit, status: 'note', tables: 0, context: '', error: '', promise: null }
      mentionAssets.value.push(entry); entry.promise = fetchMentionSchema(entry)
    }
  }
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
<style scoped src="./llm-window.css"></style>
<!-- 与 .lm-menu 同款：用 keyframes；并对 html.no-anim 放行（否则动画被压成 0） -->
<style src="./llm-window-global.css"></style>
