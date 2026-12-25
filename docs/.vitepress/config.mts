import { defineConfig } from 'vitepress'

export default defineConfig({
  lang: 'zh-CN',
  title: 'LmDesk',
  description: 'LmDesk 使用教程：数据库、SSH、Docker、自动化、磁盘分析、智能动态',
  base: '/LmDesk/',
  cleanUrls: true,
  sitemap: { hostname: 'https://xiaoyi0523.github.io/LmDesk' },
  head: [
    ['meta', { name: 'keywords', content: 'LmDesk,数据库客户端,MySQL客户端,PostgreSQL,Redis,MongoDB,SSH客户端,Docker管理,自动化,磁盘分析,Navicat替代,DataGrip替代,开源数据库工具' }],
    ['meta', { name: 'author', content: 'xiaoyi0523' }],
    ['meta', { name: 'robots', content: 'index,follow' }],
    ['meta', { property: 'og:type', content: 'website' }],
    ['meta', { property: 'og:site_name', content: 'LmDesk' }],
    ['meta', { property: 'og:title', content: 'LmDesk - 免费开源数据库与服务器客户端' }],
    ['meta', { property: 'og:description', content: '数据库、SSH、Docker、自动化、磁盘分析、AI 助手放一个窗口里。免费开源，Mac Windows Linux 都能装。' }],
    ['meta', { property: 'og:url', content: 'https://xiaoyi0523.github.io/LmDesk/' }],
    ['meta', { property: 'og:image', content: 'https://xiaoyi0523.github.io/LmDesk/images/guide/home.jpg' }],
    ['meta', { name: 'twitter:card', content: 'summary_large_image' }],
    ['meta', { name: 'twitter:title', content: 'LmDesk - 免费开源数据库与服务器客户端' }],
    ['meta', { name: 'twitter:description', content: '数据库、SSH、Docker、自动化、磁盘分析、AI 助手放一个窗口里。' }],
    ['meta', { name: 'twitter:image', content: 'https://xiaoyi0523.github.io/LmDesk/images/guide/home.jpg' }],
    ['link', { rel: 'canonical', href: 'https://xiaoyi0523.github.io/LmDesk/' }],
    ['script', { type: 'application/ld+json' }, JSON.stringify({"@context":"https://schema.org","@type":"SoftwareApplication","name":"LmDesk","applicationCategory":"DeveloperApplication","operatingSystem":"macOS, Windows, Linux","offers":{"@type":"Offer","price":"0","priceCurrency":"CNY"},"description":"免费开源数据库与服务器客户端：MySQL、PostgreSQL、Redis、MongoDB、SSH、Docker、自动化、磁盘分析、AI 助手。","url":"https://xiaoyi0523.github.io/LmDesk/","downloadUrl":"https://github.com/xiaoyi0523/LmDesk/releases","license":"https://opensource.org/licenses/MIT"})]
  ],
  srcExclude: ['打包防复发.md', '签名与公证.md', '自动更新与崩溃日志.md', '发版验收.md', 'images/**'],
  themeConfig: {
    logo: '/logo.png',
    nav: [
      { text: '教程', link: '/guide/install' },
      { text: '下载', link: 'https://github.com/xiaoyi0523/LmDesk/releases' },
      { text: 'GitHub', link: 'https://github.com/xiaoyi0523/LmDesk' }
    ],
    sidebar: [
      {
        text: '上手',
        items: [
          { text: '安装', link: '/guide/install' },
          { text: '连接数据源', link: '/guide/connections' },
          { text: '查数据', link: '/guide/query' }
        ]
      },
      {
        text: '服务器',
        items: [
          { text: 'SSH 和文件传输', link: '/guide/ssh-sftp' },
          { text: 'Docker', link: '/guide/docker' },
          { text: '资源监控', link: '/guide/monitor' }
        ]
      },
      {
        text: '自动化',
        items: [
          { text: '自动化', link: '/guide/schedule' },
          { text: '无人值守 Worker', link: '/guide/unattended-worker' },
          { text: '磁盘分析', link: '/guide/disk' },
          { text: '智能动态首页', link: '/guide/home-feed' },
          { text: '场景链互通', link: '/guide/scene-chain' },
          { text: '备份', link: '/guide/backup' }
        ]
      },
      {
        text: 'AI',
        items: [
          { text: 'AI 助手', link: '/guide/ai' },
          { text: 'MCP 服务端', link: '/guide/mcp' }
        ]
      },
      {
        text: '其他',
        items: [
          { text: '设置', link: '/guide/settings' },
          { text: '快捷键', link: '/guide/shortcuts' },
          { text: '常见问题', link: '/guide/faq' }
        ]
      }
    ],
    search: { provider: 'local' },
    outline: { label: '本页内容' },
    docFooter: { prev: '上一篇', next: '下一篇' },
    footer: { message: 'MIT 许可证', copyright: 'LmDesk' }
  }
})
