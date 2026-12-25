<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { withBase } from 'vitepress'
import HomeNav from './components/HomeNav.vue'
import HeroDither from './components/HeroDither.vue'
import HeroCtaGlow from './components/HeroCtaGlow.vue'
import HeroTypewriter from './components/HeroTypewriter.vue'
import { initHomeGsap, completeHeroTypewriter } from './composables/useHomeGsap'
import {
  CHANGELOG_URL,
  COUNTS,
  GUIDE_GROUPS,
  ISSUES_URL,
  LATEST_RELEASE_URL,
  LICENSE_URL,
  RELEASE,
  REPO_URL,
} from './data/site'

// 首页固定深色只作用于本布局容器，不改全局 dark 类、不污染教程主题。
// 正文、标题、真实链接默认可见；原版视觉（极光/打字机/发光按钮/三卡层叠/
// 终端/能力矩阵/跑马灯/GSAP）已恢复，动效只碰装饰层，脚本失败也能走完下载路径。
// 数字只取 data/site.ts 单一数据源，MCP 不写固定数，命令只写真实 lmdesk-cli 子命令。

const chooseHref = withBase('/guide/install#choose')
const installHref = withBase('/guide/install')

const heroSubtitleLines = [
  '从表格创建备份任务，从监控打开容器详情。',
  'SQL、SSH、SFTP 和 Docker 共用一个工作台，免费开源、不用注册。',
]

const techStack = ['MySQL', 'PostgreSQL', 'Redis', 'MongoDB', 'SSH / SFTP', 'Docker']

const tickerItems = [
  '智能动态', '自动化流水线', '磁盘分析', 'Redis 大 key', 'AI 工具调用', 'MCP 服务端',
  '资源监控', '表设计器', 'ER 图', '结构同步', '慢查询', '场景链互通',
]

const platformStats = [
  { value: String(COUNTS.dataSources), label: '种数据库', hint: '关系型到时序' },
  { value: String(COUNTS.aiTools), label: 'AI 工具', hint: '危险操作走审批' },
  { value: String(COUNTS.automationTemplates), label: '自动化模板', hint: '开箱就能排' },
  { value: '可选', label: 'MCP 服务端', hint: '按权限开放调用' },
  { value: String(COUNTS.platforms), label: '个平台', hint: 'Mac · Win · Linux' },
  { value: '0', label: '账号要注册', hint: '打开就能用' },
]

const featureCards = [
  {
    variant: 'zero',
    title: '连接管得住',
    desc: `${COUNTS.dataSources} 种数据库加上 SSH、Docker、FTP，连接列表里一起找。密码用主密码加密存本地，分组、收藏、标签、回收站都有，导入导出也方便。`,
    link: '/guide/connections',
  },
  {
    variant: 'workspace',
    title: '自动化能串流水线',
    desc: '任务、编辑器、历史、日历、模板、健康，加上运行中心和告警中心。流水线能串行也能编排，失败了能从失败那一步继续。',
    link: '/guide/schedule',
  },
  {
    variant: 'audit',
    title: 'AI 能动手',
    desc: `AI 不只是聊天：${COUNTS.aiTools} 个工具能查表、跑查询、操作终端和文件、画图。生成的 SQL 先在编辑器检查，工具调用里的危险操作走审批。`,
    link: '/guide/ai',
  },
]

const platformGroups = [
  {
    code: 'DB',
    title: '数据库',
    desc: `MySQL、PostgreSQL、SQLite、Redis、MongoDB 等 ${COUNTS.dataSources} 种数据库一个连接列表管完。查数据、改表、ER 图、结构同步、慢查询都在手边，结果网格用 Canvas 绘制。`,
    link: '/guide/query',
    tags: ['MySQL · PostgreSQL', 'Redis · MongoDB', '表设计器 · ER 图', '结构与数据同步', '慢查询分析'],
  },
  {
    code: 'SSH',
    title: '服务器与文件',
    desc: '终端、SFTP 文件管理、传输面板在一个窗口。本地文件直接拖进服务器目录上传，隧道、跳板、密钥登录都支持，FTP、Telnet、串口也在。',
    link: '/guide/ssh-sftp',
    tags: ['终端 · 本地终端', 'SFTP · 传输面板', 'SSH 隧道', 'FTP / Telnet / 串口'],
  },
  {
    code: 'AUTO',
    title: '自动化',
    desc: `每天晚上扫服务器磁盘、只删标了可放心清的垃圾——这种活排成任务就行。${COUNTS.automationTemplates} 个内置模板，流水线能串行也能编排，关掉应用也能交给系统调度按时跑。`,
    link: '/guide/schedule',
    tags: ['流水线 · DAG 编排', '触发器 · 审批', '运行中心 · 告警', '备份 · 清理 · 巡检'],
  },
  {
    code: 'AI',
    title: 'AI 助手与 MCP（可选）',
    desc: `配上自己的模型接口，AI 可以查表、跑 SQL、操作终端和文件，${COUNTS.aiTools} 个工具。危险操作先弹审批，你点头才执行；也能把能力通过 MCP 按权限开给外部工具。不配模型，其他功能照常。`,
    link: '/guide/ai',
    tags: [`${COUNTS.aiTools} 个工具`, '审批后执行', 'MCP 服务端', '场景链互通'],
  },
  {
    code: 'MON',
    title: '监控与磁盘',
    desc: '本机和 SSH 服务器的 CPU、内存、磁盘、网络一屏看完。磁盘分析用矩形树图看出空间被谁吃了，每个大文件都标明是什么、能不能删。',
    link: '/guide/monitor',
    tags: ['资源监控 · 历史回溯', '磁盘树图', '文件识别四档', 'Redis 大 key'],
  },
]

const scenes = [
  {
    title: '从数据表创建备份草稿',
    steps: '在表上右键选备份，挑一个模板，检查生成的草稿再保存。任务不会自己先跑起来。',
    img: '/images/guide/schedule-template.jpg',
    imgSmall: '/images/guide/schedule-template-640.jpg',
    alt: '自动化模板页截图，演示数据',
    link: '/guide/backup',
    linkText: '看备份教程',
  },
  {
    title: '从监控打开容器详情',
    steps: '资源监控看到哪台机器吃紧，顺手跳到 Docker 看容器状态和日志，不用换软件。',
    img: '/images/guide/docker.jpg',
    imgSmall: '/images/guide/docker-640.jpg',
    alt: 'Docker 容器管理界面截图，演示数据',
    link: '/guide/docker',
    linkText: '看 Docker 教程',
  },
  {
    title: '告警跳到对应终端',
    steps: '智能动态提醒连接离线或磁盘快满时，点开就到对应的 SSH 终端，手动排查。',
    img: '/images/guide/ssh.jpg',
    imgSmall: '/images/guide/ssh-640.jpg',
    alt: 'SSH 终端与文件管理界面截图，演示数据',
    link: '/guide/scene-chain',
    linkText: '看场景链教程',
  },
]

const faqs = [
  {
    q: '下哪个安装包？',
    a: `当前已发布 ${RELEASE.tag}。Mac 分 Apple 芯片和 Intel 两个 dmg，Windows 优先 x64 安装程序，Linux 有 deb 和 AppImage。安装页的选择区按系统列好了直达链接。`,
    link: '/guide/install#choose',
    linkText: '去安装页选包',
  },
  {
    q: 'Mac 提示无法验证开发者，或软件已损坏，怎么办？',
    a: '分情况：新包带临时签名但没做苹果公证，右键打开一次即可；很老的包可能报已损坏，先重新下载最新版。两种情况的步骤都在安装页分开写了。',
    link: '/guide/install',
    linkText: '看安装页的分情况处理',
  },
  {
    q: '主密码忘了怎么办？',
    a: '主密码用来加密本地连接库，忘了没法找回，只能重置连接库重新建连接。设的时候记在靠谱的地方。',
    link: '/guide/faq',
    linkText: '看常见问题里的说明',
  },
  {
    q: '怎么更新？',
    a: '有新版时应用里会提示，确认后它自己下载、验签名、安装，重启生效。也可以在设置页手动检查。更新不动本地连接库。',
    link: '/guide/install',
    linkText: '看更新说明',
  },
  {
    q: 'AI 功能要自己配模型吗？',
    a: `要配自己的模型接口，不配也能正常用其他功能。配好后 ${COUNTS.aiTools} 个工具可以查表、跑 SQL、操作终端，危险操作先弹审批，你点头才执行。`,
    link: '/guide/ai',
    linkText: '看 AI 助手教程',
  },
  {
    q: '智能动态会把数据发出去吗？',
    a: '不会。智能动态是本地统计学习，不调用大模型，预测的依据和置信度都写在卡片上。',
    link: '/guide/home-feed',
    linkText: '看智能动态教程',
  },
  {
    q: '要钱吗？要注册账号吗？',
    a: '免费开源，MIT 许可证，不用注册。连接配置保存在本地，密码用主密码加密。',
    link: '/guide/faq',
    linkText: '看常见问题',
  },
]

// 教程目录过滤：无脚本时全部可见，有脚本时按输入过滤
const guideQuery = ref('')
const filteredGroups = computed(() => {
  const q = guideQuery.value.trim().toLowerCase()
  if (!q) return GUIDE_GROUPS
  return GUIDE_GROUPS.map((group) => ({
    ...group,
    links: group.links.filter(
      (item) =>
        item.label.toLowerCase().includes(q) ||
        item.desc.toLowerCase().includes(q) ||
        group.title.toLowerCase().includes(q),
    ),
  })).filter((group) => group.links.length > 0)
})

// GSAP 滚动动效：动态 import + 空闲加载，只做位移类装饰动画，
// 不隐藏正文与链接；reduced-motion 不启动（见 composables/useHomeGsap）。
const homeRoot = ref<HTMLElement | null>(null)
let destroyGsap: (() => void) | undefined

onMounted(() => {
  destroyGsap = initHomeGsap(homeRoot.value)
})

onUnmounted(() => {
  destroyGsap?.()
})
</script>

<template>
  <div class="Layout lumen-home-page">
    <div ref="homeRoot" class="home">
      <div class="lm-skip-links">
        <a href="#main-content">跳到主要内容</a>
        <a href="#guides">跳到功能</a>
        <a href="#faq">跳到常见问题</a>
      </div>

      <header class="lm-header">
        <div class="lm-container">
          <HomeNav />
        </div>
      </header>

      <main id="main-content" tabindex="-1">
        <!-- 首屏：价值句 + 下载 + 产品实图 -->
        <section class="hero-stage">
          <div class="hero-decor" aria-hidden="true">
            <div class="hero-aurora">
              <span class="hero-aurora__orb hero-aurora__orb--1" />
              <span class="hero-aurora__orb hero-aurora__orb--2" />
              <span class="hero-aurora__orb hero-aurora__orb--3" />
            </div>
            <span class="lm-decor-orb lm-decor-orb--1" />
            <span class="lm-decor-orb lm-decor-orb--2" />
            <div class="hero-light-pillar" />
            <div class="dither-field">
              <HeroDither />
            </div>
            <div class="hero-dither-shade" />
            <div class="hero-film-grain" />
          </div>

          <div class="lm-container hero-inner">
            <p class="hero-kicker">LmDesk · 免费开源的桌面工作台</p>
            <h1 class="hero-title">
              <span class="hero-title__line"><span class="hero-title__text">查数据库，管服务器</span></span>
              <span class="hero-title__line hero-title__line--accent"><span class="hero-title__text">在一个窗口里完成</span></span>
            </h1>
            <HeroTypewriter :lines="heroSubtitleLines" @complete="completeHeroTypewriter" />
            <div class="hero-cta-stack">
              <HeroCtaGlow :href="chooseHref" label="选择安装包" />
              <a class="hero-ghost-link" :href="installHref">
                首次安装指南 <span aria-hidden="true">→</span>
              </a>
            </div>
            <p class="hero-meta">
              <span>macOS · Windows · Linux</span>
              <span aria-hidden="true">｜</span><span>无需注册</span>
              <span aria-hidden="true">｜</span><span>MIT 开源</span>
              <span aria-hidden="true">｜</span><span>已发布 {{ RELEASE.tag }}</span>
            </p>

            <figure class="hero-shot">
              <a
                :href="withBase('/images/guide/mysql.jpg')"
                target="_blank"
                rel="noreferrer"
                aria-label="放大查看 MySQL 查询界面截图"
              >
                <img
                  :src="withBase('/images/guide/mysql.jpg')"
                  :srcset="`${withBase('/images/guide/mysql-640.jpg')} 640w, ${withBase('/images/guide/mysql.jpg')} 1280w`"
                  sizes="(max-width: 760px) 92vw, 1080px"
                  width="1280"
                  height="800"
                  alt="LmDesk MySQL 查询界面：左侧连接树与库表，右侧 SQL 编辑器和结果网格，演示数据"
                  fetchpriority="high"
                />
              </a>
              <figcaption>MySQL 查询界面，演示数据。点图可放大。</figcaption>
            </figure>

            <div class="client-strip" aria-label="支持的数据源与连接">
              <span v-for="tag in techStack" :key="tag" class="client-strip__item">{{ tag }}</span>
            </div>
          </div>
        </section>

        <!-- 01 核心优势：三卡层叠版式 -->
        <section class="lm-shell section-security-intro" aria-labelledby="advantage-title">
          <div class="security-copy">
            <div class="security-kicker lm-reveal">
              <span>01</span><i aria-hidden="true" /><strong>核心优势</strong>
            </div>
            <h2 id="advantage-title" class="security-title lm-reveal" data-stagger="80">
              不是工具拼凑，<br /><span>而是串起来的完整工作台</span>
            </h2>
          </div>
          <div class="security-aside lm-reveal" data-stagger="160">
            <p>
              数据库、SSH、Docker、自动化、磁盘分析、AI 助手放在一个窗口里，模块之间能互相跳转：
              告警跳终端、表右键建自动化、AI 建议落到任务草稿，不用在几个软件之间来回切。
            </p>
            <div class="security-actions">
              <a :href="withBase('/guide/schedule')">自动化 <span aria-hidden="true">→</span></a>
              <a :href="withBase('/guide/disk')">磁盘分析</a>
            </div>
          </div>
        </section>

        <section class="lm-shell section-security-cards" aria-label="核心优势卡片">
          <article
            v-for="(card, index) in featureCards"
            :key="card.title"
            class="security-card"
            :class="`security-card--${card.variant}`"
            :data-stagger="String(index * 120)"
          >
            <div class="security-card__content">
              <h3>{{ card.title }}</h3>
              <p>{{ card.desc }}</p>
              <a class="card-link" :href="withBase(card.link)">了解更多 →</a>
            </div>

            <div class="security-card__diagram">
              <div v-if="card.variant === 'zero'" class="zero-diagram" aria-hidden="true">
                <span class="pill pill-a">连接分组</span>
                <span class="pill pill-b">收藏标签</span>
                <span class="zero-spine" />
                <span class="zero-flow-dot" />
                <span class="zero-sync-pulse zero-sync-pulse--l" />
                <span class="zero-sync-pulse zero-sync-pulse--r" />
                <span class="pill pill-c">主密码加密 <b>✓</b></span>
                <span class="pill pill-d">回收站 <b>✓</b></span>
                <span class="pill pill-bottom">{{ COUNTS.dataSources }} 种 <b>数据库</b></span>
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
                  <span>{{ COUNTS.automationTemplates }} 个模板</span>
                  <span>触发器</span>
                </div>
                <div class="workspace-box workspace-right">
                  <strong>编排层</strong>
                  <span>流水线</span>
                  <span>DAG 编排</span>
                </div>
                <div class="pollution-badge">关掉应用 <b>也能跑</b></div>
              </div>

              <div v-else class="audit-diagram" aria-hidden="true">
                <span class="audit-line" />
                <span class="audit-scan" />
                <div class="audit-entry active">
                  <em>查表 / SQL</em><strong>查询</strong><span>先在编辑器检查</span><code>SQL</code>
                </div>
                <div class="audit-entry">
                  <em>工具调用</em><strong>动手操作</strong><span>命令 · 读写 · 画图</span><code>Run</code>
                </div>
                <div class="audit-entry ghost">
                  <em>MCP</em><strong>对外开放</strong><span>按权限开放</span><code>+</code>
                </div>
                <div class="ledger-badge">危险操作先审批</div>
              </div>
            </div>
          </article>
        </section>

        <!-- 三个真实场景 -->
        <section id="scenes" class="lm-section" tabindex="-1" aria-labelledby="scenes-title">
          <div class="lm-container">
            <h2 id="scenes-title" class="lm-section__title">三个日常场景</h2>
            <p class="lm-section__lead">模块之间能互相跳转，下面每条都能在教程里照着做。</p>
            <div class="scene-grid">
              <article v-for="scene in scenes" :key="scene.title" class="scene-card">
                <a
                  class="scene-card__img"
                  :href="withBase(scene.img)"
                  target="_blank"
                  rel="noreferrer"
                  :aria-label="`放大查看：${scene.alt}`"
                >
                  <img
                    :src="withBase(scene.imgSmall)"
                    :srcset="`${withBase(scene.imgSmall)} 640w, ${withBase(scene.img)} 1280w`"
                    sizes="(max-width: 760px) 92vw, 400px"
                    width="640"
                    height="400"
                    :alt="scene.alt"
                    loading="lazy"
                  />
                </a>
                <h3>{{ scene.title }}</h3>
                <p>{{ scene.steps }}</p>
                <a class="lm-text-link" :href="withBase(scene.link)">{{ scene.linkText }} →</a>
              </article>
            </div>
          </div>
        </section>

        <!-- 终端窗口区：真实 lmdesk-cli 子命令 -->
        <section class="lm-shell section-cli" aria-labelledby="cli-title">
          <div class="cli-copy lm-reveal">
            <div class="feature-badge">
              <svg viewBox="0 0 24 24" fill="none" aria-hidden="true">
                <path d="m8 9 3 3-3 3M13 16h4M6.5 5h11A2.5 2.5 0 0 1 20 7.5v9a2.5 2.5 0 0 1-2.5 2.5h-11A2.5 2.5 0 0 1 4 16.5v-9A2.5 2.5 0 0 1 6.5 5Z" stroke="currentColor" stroke-width="1.6" />
              </svg>
              Rust + Tauri 2
            </div>
            <h2 id="cli-title">桌面端之外，<br />还有命令行工具。</h2>
            <p>
              随应用提供 <code>lmdesk-cli</code>，列连接、看状态、跑自检都在终端里完成。
              数据全存本地，崩溃有日志，更新走 GitHub Releases 验签安装，当前已发布 {{ RELEASE.tag }}。
            </p>
            <div class="security-actions">
              <a :href="withBase('/guide/install')">看安装与更新 <span aria-hidden="true">→</span></a>
            </div>
          </div>
          <div class="cli-visual">
            <div class="terminal-window">
              <div class="terminal-top" aria-hidden="true">
                <span class="console-pill"><i />LMDESK.CLI</span>
                <span class="terminal-rail" />
                <span class="terminal-dot" /><span class="terminal-dot" /><span class="terminal-dot" />
              </div>
              <div class="terminal-body">
                <div class="terminal-meta">
                  <span>ENGINE: <b>rust + tauri</b></span>
                  <strong>{{ COUNTS.dataSources }} 种数据库</strong>
                </div>
                <div class="terminal-command terminal-command-primary">
                  <span class="terminal-prompt" aria-hidden="true">›</span>
                  <span class="terminal-type">lmdesk-cli list</span>
                </div>
                <ul class="terminal-list">
                  <li class="terminal-event event-one"><i aria-hidden="true" /><span>connections: <b>本地加密存储</b></span></li>
                  <li class="terminal-event event-two"><i aria-hidden="true" /><span>templates: <b>{{ COUNTS.automationTemplates }} 个自动化模板</b></span></li>
                  <li class="terminal-event event-three"><i aria-hidden="true" /><span>ai tools: <b>{{ COUNTS.aiTools }} 个，危险操作走审批</b></span></li>
                </ul>
                <div class="terminal-command">
                  <span class="terminal-prompt" aria-hidden="true">›</span>
                  <span class="terminal-type">lmdesk-cli status</span>
                </div>
                <div class="terminal-command terminal-command-secondary">
                  <span class="terminal-prompt" aria-hidden="true">›</span>
                  <span class="terminal-type">lmdesk-cli doctor</span>
                </div>
                <div class="terminal-ready"><b>READY</b><span>MAC · WINDOWS · LINUX</span></div>
                <div class="terminal-cursor" aria-hidden="true"><span class="terminal-prompt">›</span><i /></div>
              </div>
            </div>
          </div>
        </section>

        <!-- 02 能力矩阵五组 -->
        <section class="lm-shell section-platform" aria-labelledby="platform-title">
          <div class="platform-intro lm-reveal">
            <div class="section-kicker">
              <span>02</span><i aria-hidden="true" /><strong>能力矩阵</strong>
            </div>
            <h2 id="platform-title">不是零散工具堆叠，<br /><span>而是互相串联的能力矩阵</span></h2>
            <p>
              查数据、连服务器、排任务、看监控、问 AI，原本要开五六个软件。
              LmDesk 把它们放进一个窗口，场景之间还能直接跳转。
            </p>
            <a class="platform-intro__link" href="#guides">查看全部教程 <span aria-hidden="true">→</span></a>
          </div>

          <div class="platform-stats" aria-label="关键数字">
            <article v-for="stat in platformStats" :key="stat.label" class="platform-stat">
              <strong class="platform-stat__value">{{ stat.value }}</strong>
              <span class="platform-stat__label">{{ stat.label }}</span>
              <small class="platform-stat__hint">{{ stat.hint }}</small>
            </article>
          </div>

          <div class="platform-grid">
            <article v-for="group in platformGroups" :key="group.code" class="platform-group">
              <div class="platform-group__head">
                <code class="platform-group__code">{{ group.code }}</code>
                <h3>{{ group.title }}</h3>
              </div>
              <p>{{ group.desc }}</p>
              <div class="platform-group__tags" aria-label="包含能力">
                <span v-for="tag in group.tags" :key="tag" class="platform-tag">{{ tag }}</span>
              </div>
              <a class="platform-group__link" :href="withBase(group.link)">深入了解 →</a>
            </article>
          </div>
        </section>

        <!-- feature ticker 跑马灯（纯装饰） -->
        <div class="lm-shell feature-ticker" aria-hidden="true">
          <div class="feature-ticker__track">
            <template v-for="n in 2" :key="n">
              <span v-for="(item, i) in tickerItems" :key="`${n}-${item}`">
                <span>{{ item }}</span><i v-if="i < tickerItems.length - 1" />
              </span>
            </template>
          </div>
        </div>

        <!-- 功能目录：六类 + 全部教程直达 -->
        <section id="guides" class="lm-section lm-section--alt" tabindex="-1" aria-labelledby="guides-title">
          <div class="lm-container">
            <h2 id="guides-title" class="lm-section__title">功能目录</h2>
            <p class="lm-section__lead">
              {{ COUNTS.dataSources }} 种数据库、SSH、Docker、自动化、磁盘分析都在这里。
              AI 与 MCP 是可选项，不配模型也能用其他功能。
            </p>
            <div class="guide-search">
              <label for="guide-search-input">搜索教程</label>
              <input
                id="guide-search-input"
                v-model="guideQuery"
                type="search"
                placeholder="比如：Docker、备份、磁盘"
                autocomplete="off"
              />
            </div>
            <div class="guide-grid">
              <article v-for="group in filteredGroups" :key="group.title" class="guide-card">
                <h3>{{ group.title }}</h3>
                <p>{{ group.desc }}</p>
                <ul>
                  <li v-for="item in group.links" :key="item.link">
                    <a :href="withBase(item.link)">
                      <span class="guide-card__label">{{ item.label }}</span>
                      <span class="guide-card__desc">{{ item.desc }}</span>
                    </a>
                  </li>
                </ul>
              </article>
            </div>
            <p v-if="!filteredGroups.length" class="guide-empty">
              没找到匹配的教程，换个词试试，或者<a :href="installHref">从安装开始</a>。
            </p>
          </div>
        </section>

        <!-- 本地数据 / 审批 / 开源 -->
        <section id="trust" class="lm-section" tabindex="-1" aria-labelledby="trust-title">
          <div class="lm-container">
            <h2 id="trust-title" class="lm-section__title">连接和凭据如何保存</h2>
            <div class="trust-grid">
              <article class="trust-card">
                <h3>本地数据</h3>
                <p>
                  连接配置保存在本地，密码用主密码加密。结果网格用 Canvas 绘制，
                  智能动态是本地统计学习，不调用大模型。
                </p>
                <a class="lm-text-link" :href="withBase('/guide/connections')">看连接与主密码说明 →</a>
              </article>
              <article class="trust-card">
                <h3>AI 与审批</h3>
                <p>
                  生成的 SQL 可先在编辑器检查。启用自选模型后，工具可按权限查询，
                  敏感操作依规则审批，你点头才执行。
                </p>
                <a class="lm-text-link" :href="withBase('/guide/ai')">看 AI 工具与审批 →</a>
              </article>
              <article class="trust-card">
                <h3>开源与更新</h3>
                <p>
                  Rust + Tauri 2 构建，MIT 许可证，源码公开。当前已发布 {{ RELEASE.tag }}，
                  发现新版后可确认更新，更新不动本地连接库。
                </p>
                <p class="trust-links">
                  <a class="lm-text-link" :href="REPO_URL" target="_blank" rel="noreferrer">GitHub 源码</a>
                  <a class="lm-text-link" :href="CHANGELOG_URL" target="_blank" rel="noreferrer">更新记录</a>
                  <a class="lm-text-link" :href="LATEST_RELEASE_URL" target="_blank" rel="noreferrer">最新发布</a>
                </p>
              </article>
            </div>
          </div>
        </section>

        <!-- FAQ -->
        <section id="faq" class="lm-section lm-section--alt" tabindex="-1" aria-labelledby="faq-title">
          <div class="lm-container faq-wrap">
            <h2 id="faq-title" class="lm-section__title">常见问题</h2>
            <div class="faq-list">
              <details v-for="item in faqs" :key="item.q" class="faq-item">
                <summary>{{ item.q }}</summary>
                <p>{{ item.a }}</p>
                <p><a class="lm-text-link" :href="withBase(item.link)">{{ item.linkText }} →</a></p>
              </details>
            </div>
          </div>
        </section>

        <!-- 末尾选包 -->
        <section class="lm-section final-cta" aria-labelledby="final-title">
          <div class="lm-container final-cta__inner">
            <h2 id="final-title">装上 LmDesk，查数据库、管服务器</h2>
            <p>
              当前已发布 {{ RELEASE.tag }}，三端都有安装包。
              第一次用先看安装指南，Mac 首次打开被拦下的分情况处理也写在里面。
            </p>
            <div class="hero-cta-stack final-cta__actions">
              <HeroCtaGlow :href="chooseHref" label="选择安装包" />
              <a class="hero-ghost-link" :href="installHref">
                首次安装指南 <span aria-hidden="true">→</span>
              </a>
            </div>
          </div>
        </section>
      </main>

      <footer class="lm-footer">
        <div class="lm-container lm-footer__inner">
          <p>LmDesk · 免费开源 · Copyright © 2026 xiaoyi0523</p>
          <nav class="lm-footer__links" aria-label="页脚">
            <a :href="REPO_URL" target="_blank" rel="noreferrer">GitHub</a>
            <a :href="LICENSE_URL" target="_blank" rel="noreferrer">MIT 许可证</a>
            <a :href="ISSUES_URL" target="_blank" rel="noreferrer">问题反馈</a>
            <a :href="CHANGELOG_URL" target="_blank" rel="noreferrer">更新日志</a>
            <a href="#guides">文档入口</a>
          </nav>
        </div>
      </footer>
    </div>
  </div>
</template>
