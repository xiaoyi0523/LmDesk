<script setup lang="ts">
import { computed, onMounted, onUnmounted, ref } from 'vue'
import { withBase } from 'vitepress'
import HomeNav from './components/HomeNav.vue'
import HeroDither from './components/HeroDither.vue'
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
// 正文、标题、真实链接默认可见；动效只作用于装饰层，脚本失败也能走完下载路径。

const chooseHref = withBase('/guide/install#choose')
const installHref = withBase('/guide/install')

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

// GSAP 只在空闲且可见时动态加载，动画只作用于装饰光斑，不隐藏任何正文和链接
const homeRoot = ref<HTMLElement | null>(null)
let killDecor: (() => void) | undefined
let motionQuery: MediaQueryList | null = null
let decorGeneration = 0

async function startDecor() {
  const gen = ++decorGeneration
  if (window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
  const load = async () => {
    if (gen !== decorGeneration || document.visibilityState !== 'visible') return
    try {
      const { gsap } = await import('gsap')
      if (gen !== decorGeneration || !homeRoot.value) return
      const orbs = homeRoot.value.querySelectorAll('.lm-decor-orb')
      if (!orbs.length) return
      const tween = gsap.fromTo(
        orbs,
        { opacity: 0, scale: 0.92 },
        { opacity: 1, scale: 1, duration: 0.28, ease: 'power2.out', stagger: 0.06, clearProps: 'transform,opacity' },
      )
      killDecor = () => {
        tween.kill()
        gsap.set(orbs, { clearProps: 'transform,opacity' })
      }
    } catch {
      /* 装饰动画加载失败不影响内容 */
    }
  }
  if ('requestIdleCallback' in window) window.requestIdleCallback(() => void load(), { timeout: 1500 })
  else window.setTimeout(() => void load(), 200)
}

function onMotionChange(event: MediaQueryListEvent) {
  if (event.matches) {
    decorGeneration++
    killDecor?.()
    killDecor = undefined
  } else {
    void startDecor()
  }
}

onMounted(() => {
  motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)')
  motionQuery.addEventListener?.('change', onMotionChange)
  void startDecor()
})

onUnmounted(() => {
  decorGeneration++
  motionQuery?.removeEventListener?.('change', onMotionChange)
  killDecor?.()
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
            <span class="lm-decor-orb lm-decor-orb--1" />
            <span class="lm-decor-orb lm-decor-orb--2" />
            <div class="dither-field">
              <HeroDither />
            </div>
            <div class="hero-dither-shade" />
          </div>

          <div class="lm-container hero-inner">
            <p class="hero-kicker">LmDesk · 免费开源的桌面工作台</p>
            <h1 class="hero-title">查数据库，管服务器<br />在一个窗口里完成</h1>
            <p class="hero-subtitle">
              从表格创建备份任务，从监控打开容器详情。SQL、SSH、SFTP 和 Docker 共用一个工作台。
            </p>
            <div class="hero-cta">
              <a class="lm-btn lm-btn--primary" :href="chooseHref">选择安装包</a>
              <a class="lm-btn lm-btn--ghost" :href="installHref">首次安装指南</a>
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
          </div>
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
            <div class="cli-note">
              <h3>命令行工具</h3>
              <p>
                随应用提供 <code>lmdesk-cli</code>，常用子命令是真实存在的这几个：
              </p>
              <pre aria-label="lmdesk-cli 真实子命令示例"><code>lmdesk-cli list      # 列出连接
lmdesk-cli status    # 查看状态
lmdesk-cli doctor    # 自检</code></pre>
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
            <div class="hero-cta final-cta__actions">
              <a class="lm-btn lm-btn--primary" :href="chooseHref">选择安装包</a>
              <a class="lm-btn lm-btn--ghost" :href="installHref">首次安装指南</a>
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
