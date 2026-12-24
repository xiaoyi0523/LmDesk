<script setup lang="ts">
import { onMounted, onUnmounted, nextTick, ref } from 'vue'
import HomeNav from './components/HomeNav.vue'
import HeroDither from './components/HeroDither.vue'
import HeroCtaGlow from './components/HeroCtaGlow.vue'
import { initHomeGsap, startHeroTail } from './composables/useHomeGsap'

const BASE = '/LmDesk'

const heroSubtitleLines = [
  'MySQL、PostgreSQL、Redis、MongoDB、SSH、Docker、自动化任务，全在一个窗口里。',
  '免费开源，连接存本地不用注册账号，Mac、Windows、Linux 都能装。',
]

const navItems = [
  { label: '安装', link: `${BASE}/guide/install` },
  { label: '连接数据源', link: `${BASE}/guide/connections` },
  { label: '自动化', link: `${BASE}/guide/schedule` },
  { label: '磁盘分析', link: `${BASE}/guide/disk` },
  {
    label: 'AI',
    children: [
      { label: 'AI 助手', link: `${BASE}/guide/ai` },
      { label: 'MCP 服务端', link: `${BASE}/guide/mcp` },
      { label: '智能动态首页', link: `${BASE}/guide/home-feed` },
      { label: '场景链互通', link: `${BASE}/guide/scene-chain` },
    ],
  },
  { label: 'GitHub', link: 'https://github.com/xiaoyi0523/LmDesk', external: true },
]

const techStack = ['MySQL', 'PostgreSQL', 'Redis', 'MongoDB', 'SSH / SFTP', 'Docker']

const tickerItems = [
  '智能动态', '自动化流水线', '磁盘分析', 'Redis 大 key', 'AI 工具调用', 'MCP 服务端',
  '资源监控', '表设计器', 'ER 图', '结构同步', '慢查询', '场景链互通',
]

const platformStats = [
  { value: '13+', label: '种数据源', hint: '关系型到时序' },
  { value: '33', label: 'AI 工具', hint: '危险操作走审批' },
  { value: '14', label: '自动化模板', hint: '开箱就能排' },
  { value: '17', label: 'MCP 工具', hint: '对外开放调用' },
  { value: '3', label: '个平台', hint: 'Mac · Win · Linux' },
  { value: '0', label: '账号要注册', hint: '打开就能用' },
]

const platformGroups = [
  {
    code: 'DB',
    title: '数据库',
    desc: 'MySQL、PostgreSQL、SQLite、Redis、MongoDB 等十几种数据源一个连接列表管完。查数据、改表、ER 图、结构同步、慢查询都在手边，结果网格一万行滚动也不卡。',
    link: `${BASE}/guide/query`,
    tags: ['MySQL · PostgreSQL', 'Redis · MongoDB', '表设计器 · ER 图', '结构与数据同步', '慢查询分析'],
  },
  {
    code: 'SSH',
    title: '服务器与文件',
    desc: '终端、SFTP 文件管理、传输面板在一个窗口。本地文件直接拖进服务器目录上传，隧道、跳板、密钥登录都支持，FTP、Telnet、串口也在。',
    link: `${BASE}/guide/ssh-sftp`,
    tags: ['终端 · 本地终端', 'SFTP · 传输面板', 'SSH 隧道', 'FTP / Telnet / 串口'],
  },
  {
    code: 'AUTO',
    title: '自动化',
    desc: '每天晚上十一点半扫服务器磁盘、只删标了可放心清的垃圾——这种活排成任务就行。流水线能串行也能编排，关掉应用也能交给系统调度按时跑。',
    link: `${BASE}/guide/schedule`,
    tags: ['流水线 · DAG 编排', '触发器 · 审批', '运行中心 · 告警', '备份 · 清理 · 巡检'],
  },
  {
    code: 'AI',
    title: 'AI 助手与 MCP',
    desc: '配上自己的模型接口，AI 可以查表、跑 SQL、操作终端和文件，33 个工具全集。危险操作先弹审批，你点头才执行；也能把能力通过 MCP 开给外部工具。',
    link: `${BASE}/guide/ai`,
    tags: ['33 个工具', '审批后执行', 'MCP 服务端', '场景链互通'],
  },
  {
    code: 'MON',
    title: '监控与磁盘',
    desc: '本机和 SSH 服务器的 CPU、内存、磁盘、网络一屏看完。磁盘分析用矩形树图看出空间被谁吃了，每个大文件都标明是什么、能不能删。',
    link: `${BASE}/guide/monitor`,
    tags: ['资源监控 · 历史回溯', '磁盘树图', '文件识别四档', 'Redis 大 key'],
  },
]

const featureCards = [
  {
    variant: 'zero',
    title: '连接管得住',
    desc: '十几种数据源加上 SSH、Docker、FTP，连接列表里一起找。密码用主密码加密存本地，分组、收藏、标签、回收站都有，导入导出也方便。',
    link: `${BASE}/guide/connections`,
  },
  {
    variant: 'workspace',
    title: '自动化能串流水线',
    desc: '任务、编辑器、历史、日历、模板、健康，加上运行中心和告警中心。流水线能串行也能并行编排，失败了能从失败那一步继续。',
    link: `${BASE}/guide/schedule`,
  },
  {
    variant: 'audit',
    title: 'AI 能动手',
    desc: 'AI 不只是聊天：查表、跑查询、终端命令、文件读写、画图都能做。生成的 SQL 默认只填入不执行，工具调用里的危险操作走审批。',
    link: `${BASE}/guide/ai`,
  },
]

const processSteps = [
  {
    step: '01',
    variant: 'create',
    title: '查数据',
    desc: '连上数据库就能查。结果网格走 Canvas 绘制，表设计器、ER 图、结构同步、慢查询、查询历史都在同一个工作台里。',
    link: `${BASE}/guide/query`,
  },
  {
    step: '02',
    variant: 'sync',
    title: '连服务器',
    desc: 'SSH 终端、文件管理、Docker 容器、资源监控一屏切换。告警能跳终端、表能右键建自动化，模块之间是串起来的。',
    link: `${BASE}/guide/ssh-sftp`,
  },
  {
    step: '03',
    variant: 'deploy',
    title: '交给自动化',
    desc: '备份、清理、巡检、证书检查排成任务，触发器和流水线编排好，剩下的交给它按时跑，跑完结果进智能动态。',
    link: `${BASE}/guide/schedule`,
  },
]

const missionLinks = [
  { label: '智能动态首页', link: `${BASE}/guide/home-feed` },
  { label: '磁盘分析', link: `${BASE}/guide/disk` },
  { label: 'MCP 服务端', link: `${BASE}/guide/mcp` },
]

const faqItems = [
  { q: 'LmDesk 要钱吗？要注册账号吗？', a: '免费开源，不用注册。连接和密码都存在本地，密码可以用主密码加密。' },
  { q: '支持哪些系统？', a: 'Mac（Intel 和 Apple 芯片）、Windows、Linux 都有安装包，装好之后走 GitHub Releases 自动更新。' },
  { q: 'Mac 提示软件已损坏怎么办？', a: '那是没做苹果签名公证被系统拦了，右键打开一次或者终端跑一条 xattr 命令就行，安装教程里写了具体步骤。' },
  { q: 'AI 功能要自己配模型吗？', a: '要配自己的模型接口，兼容 OpenAI 协议的都行。配好之后 AI 能查表、跑 SQL、操作终端，危险操作先审批。' },
  { q: '智能动态会把数据发出去吗？', a: '不会。智能动态是纯后端本地统计学习，不调用大模型，预测的依据和置信度都写在卡片上。' },
  { q: '和 Navicat、DataGrip 比怎么样？', a: '查数据这些基本功都有，另外多了 SSH、Docker、自动化流水线、磁盘分析和智能动态，收费工具一般没有这几样。' },
]

const APPEARANCE_KEY = 'vitepress-theme-appearance'
let docAppearance: string | null = null

function resolveDark(mode: string): boolean {
  if (mode === 'dark') return true
  if (mode === 'light') return false
  return window.matchMedia('(prefers-color-scheme: dark)').matches
}

function applyDocAppearance(mode: string) {
  document.documentElement.classList.toggle('dark', resolveDark(mode))
}

const homeRoot = ref<HTMLElement | null>(null)
let destroyGsap: (() => void) | undefined

onMounted(async () => {
  docAppearance = localStorage.getItem(APPEARANCE_KEY) ?? 'light'
  document.documentElement.classList.add('lm-home-active')
  document.documentElement.classList.remove('dark')
  await nextTick()
  homeRoot.value?.classList.add('is-loaded')
  destroyGsap = initHomeGsap(homeRoot.value)
  // Hero 副标题为静态文本立即显示，尾部入场动画随即播放
  startHeroTail()
})

onUnmounted(() => {
  destroyGsap?.()
  document.documentElement.classList.remove('lm-home-active')
  applyDocAppearance(docAppearance ?? localStorage.getItem(APPEARANCE_KEY) ?? 'light')
})
</script>

<template>
  <div class="Layout lumen-home-page">
    <div ref="homeRoot" class="home">
      <main id="main-content">
      <!-- Hero -->
      <section class="section-hero">
        <div class="hero-frame">
          <HomeNav :items="navItems" />

          <div class="hero-stage">
            <div class="hero-aurora" aria-hidden="true">
              <span class="hero-aurora__orb hero-aurora__orb--1" />
              <span class="hero-aurora__orb hero-aurora__orb--2" />
              <span class="hero-aurora__orb hero-aurora__orb--3" />
            </div>
            <div class="hero-light-pillar" aria-hidden="true" />
            <div class="dither-field" aria-hidden="true">
              <HeroDither
                :wave-speed="0.028"
                :wave-frequency="5.2"
                :wave-amplitude="0.14"
                :wave-color="[0.05, 0.38, 0.98]"
                :wave-color2="[0.35, 0.72, 1.0]"
                :color-num="5"
                :pixel-size="3"
                :mouse-radius="0.55"
                :color-bias="0.14"
                :enable-mouse-interaction="true"
              />
            </div>
            <div class="hero-dither-shade" aria-hidden="true" />
            <div class="hero-film-grain" aria-hidden="true" />

            <p class="hero-kicker lm-anim">LmDesk · 免费开源数据库与服务器客户端</p>
            <h1 class="hero-title">
              <span class="hero-title__line">
                <span class="hero-title__text">从查数据到服务器运维</span>
              </span>
              <span class="hero-title__line hero-title__line--accent">
                <span class="hero-title__text">一个窗口全搞定</span>
              </span>
            </h1>
            <p class="hero-subtitle hero-subtitle--static">
              <span class="hero-subtitle__content">{{ heroSubtitleLines.join(' ') }}</span>
            </p>

            <div class="hero-cta-stack lm-anim">
              <HeroCtaGlow href="https://github.com/xiaoyi0523/LmDesk/releases" label="立即下载" />
              <a class="hero-ghost-link" href="/LmDesk/guide/install">
                先看安装教程 <span aria-hidden="true">→</span>
              </a>
            </div>
          </div>

          <div class="client-strip lm-anim" aria-label="支持的数据源">
            <span
              v-for="tag in techStack"
              :key="tag"
              class="client-strip__item"
            >{{ tag }}</span>
          </div>
        </div>
      </section>

      <!-- 01 核心优势 -->
      <section class="section-security-intro">
        <div class="security-copy">
          <div class="security-kicker lm-reveal">
            <span>01</span><i aria-hidden="true" /><strong>核心优势</strong>
          </div>
          <h2 class="security-title lm-reveal" data-stagger="80">
            不是工具拼凑，<br /><span>而是串起来的完整工作台</span>
          </h2>
        </div>
        <div class="security-aside lm-reveal" data-stagger="160">
          <p>
            数据库、SSH、Docker、自动化、磁盘分析、AI 助手放在一个窗口里，模块之间能互相跳转：
            告警跳终端、表右键建自动化、AI 建议落到任务草稿，不用在几个软件之间来回切。
          </p>
          <div class="security-actions">
            <a href="/LmDesk/guide/schedule">自动化 <span>→</span></a>
            <a href="/LmDesk/guide/disk">磁盘分析</a>
          </div>
        </div>
      </section>

      <!-- 三卡片 + 图示 -->
      <section class="section-security-cards">
        <article
          v-for="(card, index) in featureCards"
          :key="card.title"
          class="security-card lm-reveal"
          :class="`security-card--${card.variant}`"
          :data-stagger="String(index * 120)"
        >
          <div class="security-card__content">
            <h3>{{ card.title }}</h3>
            <p>{{ card.desc }}</p>
            <a class="card-link" :href="card.link">了解更多 →</a>
          </div>

          <div class="security-card__diagram">
            <div v-if="card.variant === 'zero'" class="zero-diagram" aria-hidden="true">
            <span class="pill pill-left pill-a">连接分组</span>
            <span class="pill pill-left pill-b">收藏标签</span>
            <span class="zero-spine" />
            <span class="zero-flow-dot" />
            <span class="zero-sync-pulse zero-sync-pulse--l" />
            <span class="zero-sync-pulse zero-sync-pulse--r" />
            <span class="pill pill-right pill-c">主密码加密 <b>✓</b></span>
            <span class="pill pill-right pill-d">回收站 <b>✓</b></span>
            <span class="pill pill-bottom">十几种 <b>数据源</b></span>
          </div>

          <div v-else-if="card.variant === 'workspace'" class="workspace-diagram" aria-hidden="true">
            <div class="folder-node">
              <svg viewBox="0 0 24 24" fill="none"><path d="M4 7.5h6l1.7 2H20v8.2H4V7.5Z" stroke="currentColor" stroke-width="1.8" /></svg>
            </div>
            <span class="tree-line tree-line-v" />
            <span class="tree-line tree-line-h" />
            <span class="tree-pulse tree-pulse--down" />
            <span class="tree-pulse tree-pulse--left" />
            <span class="tree-pulse tree-pulse--right" />
            <div class="workspace-box workspace-left">
              <strong>任务层</strong>
              <span class="ws-tag ws-tag--1">14 个模板</span>
              <span class="ws-tag ws-tag--2">触发器</span>
            </div>
            <div class="workspace-box workspace-right">
              <strong>编排层</strong>
              <span class="ws-tag ws-tag--3">流水线</span>
              <span class="ws-tag ws-tag--4">DAG 编排</span>
            </div>
            <div class="pollution-badge">关掉应用 <b>也能跑</b></div>
          </div>

          <div v-else class="audit-diagram" aria-hidden="true">
            <span class="audit-line" />
            <span class="audit-scan" />
            <div class="audit-entry active" data-audit-index="0">
              <em>查表 / SQL</em><strong>查询</strong><span>只填入不执行</span><code>SQL</code>
            </div>
            <div class="audit-entry" data-audit-index="1">
              <em>流水线</em><strong>动手操作</strong><span>命令 · 读写 · 画图</span><code>Run</code>
            </div>
            <div class="audit-entry ghost" data-audit-index="2">
              <em>MCP</em><strong>对外开放</strong><span>17 个工具</span><code>+</code>
            </div>
            <div class="ledger-badge">危险操作先审批</div>
          </div>
          </div>
        </article>
      </section>

      <!-- 02 全栈架构 + 终端 -->
      <section class="section-cli">
        <div class="cli-copy lm-reveal">
          <div class="feature-badge">
            <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
              <path d="m8 9 3 3-3 3M13 16h4M6.5 5h11A2.5 2.5 0 0 1 20 7.5v9a2.5 2.5 0 0 1-2.5 2.5h-11A2.5 2.5 0 0 1 4 16.5v-9A2.5 2.5 0 0 1 6.5 5Z" stroke="currentColor" stroke-width="1.6" />
            </svg>
            Rust + Tauri 2
          </div>
          <h2>Rust 核心 + Tauri 2，<br />为日常运维而生。</h2>
          <p>
            核心逻辑拆成独立 crate：驱动、SSH、传输、监控、AI 各管一块。冷启动快、内存占用低，
            数据全存本地，崩溃有日志，更新走 GitHub Releases 验签安装。
          </p>
        </div>
        <div class="cli-visual" aria-hidden="true">
          <div class="terminal-window">
            <div class="terminal-top">
              <span class="console-pill"><i />LMDESK.RUNTIME</span>
              <span class="terminal-rail" />
              <span class="terminal-dot" /><span class="terminal-dot" /><span class="terminal-dot" />
            </div>
            <div class="terminal-body">
              <div class="terminal-meta">
                <span>ENGINE: <b>rust + tauri</b></span>
                <strong>13+ 数据源</strong>
              </div>
              <div class="terminal-command terminal-command-primary">
                <span class="terminal-prompt">›</span>
                <span class="terminal-type">lmdesk --open workspace</span>
              </div>
              <ul class="terminal-list">
                <li class="terminal-event event-one"><i /><span>connections: <b>本地加密存储</b></span></li>
                <li class="terminal-event event-two"><i /><span>feed: <b>智能动态已学习</b></span></li>
                <li class="terminal-event event-three"><i /><span>schedule: <b>自动化任务就绪</b></span></li>
              </ul>
              <div class="terminal-command terminal-command-secondary">
                <span class="terminal-prompt">›</span>
                <span class="terminal-type">ai --tools 33</span>
              </div>
              <div class="terminal-ready"><b>LIVE</b><span>MAC · WINDOWS · LINUX READY</span></div>
              <div class="terminal-cursor"><span class="terminal-prompt">›</span><i /></div>
            </div>
          </div>
        </div>
      </section>

      <!-- 统一模块 / 工具体系 -->
      <section class="section-platform">
        <div class="platform-intro lm-reveal">
          <div class="section-kicker">
            <span>02</span><i aria-hidden="true" /><strong>能力矩阵</strong>
          </div>
          <h2>不是零散工具堆叠，<br /><span>而是互相串联的能力矩阵</span></h2>
          <p>
            查数据、连服务器、排任务、看监控、问 AI，原本要开五六个软件。
            LmDesk 把它们放进一个窗口，场景之间还能直接跳转。
          </p>
          <a class="platform-intro__link" href="/LmDesk/guide/install">查看全部教程 <span>→</span></a>
        </div>

        <div class="platform-stats" aria-label="关键数字">
          <article
            v-for="(stat, index) in platformStats"
            :key="stat.label"
            class="platform-stat lm-reveal"
            :data-stagger="String(index * 60)"
          >
            <strong class="platform-stat__value">{{ stat.value }}</strong>
            <span class="platform-stat__label">{{ stat.label }}</span>
            <small class="platform-stat__hint">{{ stat.hint }}</small>
          </article>
        </div>

        <div class="platform-grid">
          <article
            v-for="(group, index) in platformGroups"
            :key="group.code"
            class="platform-group lm-reveal"
            :data-stagger="String(index * 90)"
          >
            <div class="platform-group__head">
              <code class="platform-group__code">{{ group.code }}</code>
              <h3>{{ group.title }}</h3>
            </div>
            <p>{{ group.desc }}</p>
            <div class="platform-group__tags" aria-label="包含能力">
              <span v-for="tag in group.tags" :key="tag" class="platform-tag">{{ tag }}</span>
            </div>
            <a class="platform-group__link" :href="group.link">深入了解 →</a>
          </article>
        </div>
      </section>

      <!-- 滚动 ticker -->
      <div class="feature-ticker" aria-hidden="true">
        <div class="feature-ticker__track">
          <template v-for="n in 2" :key="n">
            <span v-for="(item, i) in tickerItems" :key="`${n}-${item}`">
              <span>{{ item }}</span><i v-if="i < tickerItems.length - 1" />
            </span>
          </template>
        </div>
      </div>

      <!-- 三层能力 -->
      <section class="section-process-cards">
        <article
          v-for="(item, index) in processSteps"
          :key="item.step"
          class="process-card"
          :class="`process-card--${item.variant}`"
          :data-stagger="String(index * 140)"
        >
          <span class="step-label">// 能力层_{{ item.step }}</span>

          <div v-if="item.variant === 'create'" class="process-visual process-visual-create" aria-hidden="true">
            <div class="stack-card back" /><div class="stack-card front"><span class="mini-avatar" /><i /><b /><em /></div>
          </div>
          <div v-else-if="item.variant === 'sync'" class="process-visual process-visual-sync" aria-hidden="true">
            <span class="mini-node db" />
            <span class="sync-line"><span class="sync-packet" /></span>
            <span class="lock-node"><svg viewBox="0 0 24 24" fill="none"><path d="M7 10V8a5 5 0 0 1 10 0v2M6 10h12v9H6v-9Z" stroke="currentColor" stroke-width="1.8" /></svg><i /></span>
            <span class="sync-line"><span class="sync-packet" /></span>
            <span class="mini-node cloud" />
          </div>
          <div v-else class="process-visual process-visual-deploy" aria-hidden="true">
            <div class="deploy-window">
              <span class="deploy-light" /><span class="deploy-light dim" />
              <strong>自动化</strong><code class="deploy-code">› task.run</code>
            </div>
          </div>

          <h3>{{ item.title }}</h3>
          <p>{{ item.desc }}</p>
          <a :href="item.link">了解更多 →</a>
        </article>
      </section>

      <!-- 03 产品理念 -->
      <section class="section-mission">
        <div class="mission-copy lm-reveal">
          <div class="section-kicker"><span>03</span><i aria-hidden="true" /><strong>产品理念</strong></div>
          <h2>让手头的事在一个窗口里办完，<br />而不是来回切软件</h2>
          <p>
            查个表开一个软件，连服务器开一个，传文件再开一个，定时任务又是一个。
            LmDesk 把这些收进同一个窗口，首页还会自己看情况，磁盘快满、连接打满提前提醒。
          </p>
          <div class="mission-links" aria-label="核心能力">
            <a v-for="link in missionLinks" :key="link.link" :href="link.link">{{ link.label }} <span>›</span></a>
          </div>
        </div>
        <div class="mission-visual" data-reveal="mission" aria-hidden="true">
          <div class="trust-panel">
            <div class="trust-panel-top">
              <span><i />全部就绪</span><strong>LmDesk</strong><b />
            </div>
            <div class="trust-screen">
              <span class="trust-scan-beam" aria-hidden="true" />
              <div class="screen-meta trust-row"><span><i />数据源</span><strong class="trust-metric">13+ 种</strong></div>
              <div class="encryption-row trust-row"><span>AI 工具</span><b class="trust-metric">只填入不执行</b></div>
              <div class="proof-grid trust-row">
                <i /><span>自动化模板</span><strong class="trust-metric">14 个</strong>
                <span>账号</span><strong class="trust-metric">不用注册</strong>
              </div>
              <div class="scan-row trust-row"><span>智能动态</span><strong class="trust-metric">本地学习预测</strong><i /></div>
            </div>
            <small>LmDesk · 开源免费</small>
          </div>
          <blockquote>「数据库、服务器、自动化放一个窗口里，打开就能用。」</blockquote>
        </div>
      </section>

      <!-- 04 FAQ 双栏 -->
      <section class="section-faq-lumen">
        <div class="faq-copy lm-reveal">
          <div class="section-kicker"><span>04</span><i aria-hidden="true" /><strong>常见问题</strong></div>
          <h2>关于 LmDesk 的常见问题</h2>
          <p>
            收费、平台、AI 配置这些先说清楚。
            具体用法看本站各篇教程，步骤都写到能照着做。
          </p>
          <div class="faq-contact">
            <span>准备装上？先看安装教程</span>
            <a href="/LmDesk/guide/install">看安装教程</a>
          </div>
        </div>
        <div class="faq-list">
          <details
            v-for="(item, index) in faqItems"
            :key="item.q"
            class="faq-item lm-reveal"
            :data-stagger="String(index * 70)"
          >
            <summary>{{ item.q }} <span class="faq-plus" aria-hidden="true">+</span></summary>
            <p>{{ item.a }}</p>
          </details>
        </div>
      </section>

      <!-- 最终 CTA -->
      <section class="section-final-cta">
        <h2 class="final-cta-title">装上 LmDesk，数据库和服务器一个窗口管完</h2>
        <p class="final-cta-desc">
          三端都有安装包，装好之后自动更新。第一次用先看安装那篇，Mac 提示软件已损坏的解决办法也写在里面。
        </p>
        <div class="hero-cta-stack final-cta-actions">
          <HeroCtaGlow href="https://github.com/xiaoyi0523/LmDesk/releases" label="立即下载" />
          <a class="hero-ghost-link final-cta-sub" href="/LmDesk/guide/install">
            先看安装教程 <span aria-hidden="true">→</span>
          </a>
        </div>
      </section>

      <footer class="lumen-footer">
        <p class="lumen-footer__copy">LmDesk · 免费开源 · MIT 许可证 · Copyright © 2026 xiaoyi0523</p>
        <p class="lumen-footer__beian"><a class="lumen-footer__link" href="https://github.com/xiaoyi0523/LmDesk" target="_blank" rel="noreferrer noopener">GitHub</a></p>
      </footer>
      </main>
    </div>
  </div>
</template>
