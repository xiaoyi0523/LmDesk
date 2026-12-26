<template>
  <!-- 智能动态 × AI 聊天融合：无聊天记录时动态居中、底部悬浮聊天框；
       有聊天后中间聊天、动态收成右侧边栏，会话列表占左侧面板位（与连接列表互斥）。
       左侧 AI 面板打开时不重复挂聊天实例，首页只显示动态。 -->
  <div class="home-chat" :class="{ chatting: chatting && !panelAi, 'panel-ai': panelAi }">
    <div v-if="!panelAi" class="hc-chat">
      <LLMWindow ref="chat" home :assets="assets" :panel-list="panelList" @chat-state="onChatState" />
    </div>
    <div class="hc-feed">
      <HomeFeed :assets="assets" :compact="chatting && !panelAi"
        @open="it => emit('open', it)" @quick="(it, done) => emit('quick', it, done)"
        @ask="onAsk" />
    </div>
  </div>
</template>
<script setup>
import { ref, defineAsyncComponent } from 'vue'
import HomeFeed from './HomeFeed.vue'
import { t as $t } from '../../locales/index.js'

const LLMWindow = defineAsyncComponent(() => import('../batch9/LLMWindow.vue'))
defineProps({ assets: { type: Array, default: () => [] }, panelAi: Boolean, panelList: Boolean })
const emit = defineEmits(['open', 'quick', 'chat-state'])
const chat = ref(null)
const chatting = ref(false)

// 聊天状态驱动布局：当前会话有消息 → 中间聊天+右动态；切到空会话/新建 → 回居中。
// histOpen 上抛给 App 切左侧面板（聊天列表/连接列表只显示一个）
function onChatState(s) { chatting.value = !!s?.hasMessages; emit('chat-state', s) }

// 右侧动态 → 中间聊天联动：点动态卡把标题/正文预填进输入框并带上
// 类型化上下文（连接自动 @ 引用），只预填不自动发送
function onAsk(it) {
  const asset = it.asset_id != null ? { asset_id: String(it.asset_id) } : {}
  chat.value?.askAbout($t('帮我看看这条动态：{0}', [it.title || '']), {
    ...asset, asset_name: it.asset_name || '', selection: { table: '' },
    evidence: it.body ? [{ title: it.title || '', detail: it.body }] : [],
  })
}
</script>
<style scoped>
.home-chat{position:relative;display:flex;height:100%;min-height:0;overflow:hidden}
/* 无聊天：聊天层只悬浮底部输入框（内部隐藏历史/消息区），动态居中铺满。
   聊天层外壳整屏覆盖，必须 pointer-events:none 放行动态卡片点击/滚动，
   输入区在 llm-window.css 的 .home-empty .input-container 里单独 auto */
.hc-chat{position:absolute;inset:0;z-index:5}
.home-chat:not(.chatting) .hc-chat{pointer-events:none}
.hc-feed{flex:1;min-width:0;min-height:0;transition:flex-basis .38s cubic-bezier(.22,1,.36,1)}
.home-chat:not(.chatting):not(.panel-ai) .hc-feed :deep(.feed-wrap){padding-bottom:176px}
/* 有聊天：中间聊天占主区（会话列表在左侧面板），动态收成右侧边栏 */
.home-chat.chatting .hc-chat{position:relative;flex:1;min-width:0;animation:hc-in .38s cubic-bezier(.22,1,.36,1) both}
.home-chat.chatting .hc-feed{flex:0 0 420px;border-left:1px solid var(--border-soft);
  background:var(--surface);animation:hc-side .38s cubic-bezier(.22,1,.36,1) both}
@keyframes hc-in{from{opacity:0;transform:translateX(-14px)}to{opacity:1;transform:none}}
@keyframes hc-side{from{opacity:0;transform:translateX(24px)}to{opacity:1;transform:none}}
</style>
