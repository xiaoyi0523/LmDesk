import { fileURLToPath } from 'node:url'
import { defineConfig, type HeadConfig } from 'vitepress'
import {
  CHANGELOG_URL,
  GUIDE_GROUPS,
  LATEST_RELEASE_URL,
  LICENSE_URL,
  RELEASE,
  REPO_URL,
  SITE_BASE,
  SITE_URL,
} from './theme/data/site'

const OG_IMAGE = `${SITE_URL}images/guide/home.jpg`
const OG_IMAGE_ALT = 'LmDesk 智能动态首页界面截图'

function pageUrl(relativePath: string): string {
  if (relativePath === 'index.md') return SITE_URL
  // cleanUrls: guide/install.md -> guide/install
  return SITE_URL + relativePath.replace(/\.md$/, '').replace(/\/index$/, '/')
}

export default defineConfig({
  lang: 'zh-CN',
  title: 'LmDesk',
  description: 'LmDesk 使用教程：数据库、SSH、Docker、自动化、磁盘分析、智能动态',
  base: SITE_BASE,
  cleanUrls: true,
  // hostname 必须带项目目录，否则教程 loc 会丢 /LmDesk/ 前缀
  sitemap: { hostname: SITE_URL },
  // 全局 head 只放通用字段；canonical / og:url / 标题 / 摘要按页在 transformHead 生成
  head: [
    ['link', { rel: 'icon', type: 'image/png', sizes: '32x32', href: `${SITE_BASE}favicon-32.png` }],
    ['link', { rel: 'apple-touch-icon', sizes: '180x180', href: `${SITE_BASE}apple-touch-icon.png` }],
    ['meta', { name: 'theme-color', content: '#05070d' }],
    ['meta', { name: 'author', content: 'xiaoyi0523' }],
    ['meta', { property: 'og:site_name', content: 'LmDesk' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
  ],
  transformHead({ pageData, title, description }) {
    const relativePath = pageData.relativePath
    const head: HeadConfig[] = []
    if (relativePath === '404.md') {
      head.push(['meta', { name: 'robots', content: 'noindex,follow' }])
      return head
    }
    const url = pageUrl(relativePath)
    const isHome = relativePath === 'index.md'
    head.push(
      ['meta', { name: 'robots', content: 'index,follow' }],
      ['link', { rel: 'canonical', href: url }],
      ['meta', { property: 'og:url', content: url }],
      ['meta', { property: 'og:title', content: title }],
      ['meta', { property: 'og:description', content: description }],
      ['meta', { property: 'og:image', content: OG_IMAGE }],
      ['meta', { property: 'og:image:width', content: '1280' }],
      ['meta', { property: 'og:image:height', content: '800' }],
      ['meta', { property: 'og:image:alt', content: OG_IMAGE_ALT }],
      ['meta', { name: 'twitter:title', content: title }],
      ['meta', { name: 'twitter:description', content: description }],
      ['meta', { name: 'twitter:image', content: OG_IMAGE }],
      ['meta', { name: 'twitter:image:alt', content: OG_IMAGE_ALT }],
    )
    const keywords = pageData.frontmatter.keywords
    if (typeof keywords === 'string' && keywords) {
      head.push(['meta', { name: 'keywords', content: keywords }])
    }
    if (isHome) {
      head.push([
        'script',
        { type: 'application/ld+json' },
        JSON.stringify({
          '@context': 'https://schema.org',
          '@type': 'SoftwareApplication',
          name: 'LmDesk',
          applicationCategory: 'DeveloperApplication',
          operatingSystem: 'macOS, Windows, Linux',
          softwareVersion: RELEASE.version,
          offers: { '@type': 'Offer', price: '0', priceCurrency: 'CNY' },
          description,
          url: SITE_URL,
          image: OG_IMAGE,
          logo: `${SITE_URL}logo.png`,
          downloadUrl: LATEST_RELEASE_URL,
          codeRepository: REPO_URL,
          license: LICENSE_URL,
        }),
      ])
    } else if (relativePath.startsWith('guide/')) {
      head.push([
        'script',
        { type: 'application/ld+json' },
        JSON.stringify({
          '@context': 'https://schema.org',
          '@type': 'BreadcrumbList',
          itemListElement: [
            { '@type': 'ListItem', position: 1, name: 'LmDesk', item: SITE_URL },
            { '@type': 'ListItem', position: 2, name: title.replace(/ \| LmDesk$/, ''), item: url },
          ],
        }),
      ])
    }
    return head
  },
  vite: {
    plugins: [
      {
        // 默认主题的 Inter @font-face 不参与排版（系统字体栈），去掉省一次字体 preload
        name: 'lmdesk-drop-inter-font',
        enforce: 'pre' as const,
        resolveId(id: string) {
          if (id.endsWith('styles/fonts.css')) {
            return fileURLToPath(new URL('./theme/empty.css', import.meta.url))
          }
          return null
        },
      },
    ],
  },
  srcExclude: ['打包防复发.md', '签名与公证.md', '自动更新与崩溃日志.md', '发版验收.md', 'images/**'],
  themeConfig: {
    logo: '/logo-64.png',
    nav: [
      { text: '功能场景', link: '/#scenes' },
      { text: '使用教程', link: '/guide/install' },
      { text: '更新记录', link: CHANGELOG_URL },
      { text: 'GitHub', link: REPO_URL },
      { text: '选择安装包', link: '/guide/install#choose' },
    ],
    sidebar: GUIDE_GROUPS.map((group) => ({
      text: group.title,
      items: group.links.map((item) => ({ text: item.label, link: item.link })),
    })),
    search: { provider: 'local' },
    outline: { label: '本页内容' },
    docFooter: { prev: '上一篇', next: '下一篇' },
    footer: {
      message: `免费开源 · <a href="${LICENSE_URL}" target="_blank" rel="noreferrer">MIT 许可证</a>`,
      copyright: 'LmDesk',
    },
  },
})
