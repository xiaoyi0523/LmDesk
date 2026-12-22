import { defineConfig } from 'vitepress'

export default defineConfig({
  lang: 'zh-CN',
  title: 'LmDesk',
  description: 'LmDesk 使用教程：数据库、SSH、Docker、定时任务、磁盘分析、智能动态',
  base: '/LmDesk/',
  cleanUrls: true,
  srcExclude: ['打包防复发.md', '签名与公证.md', '自动更新与崩溃日志.md', 'images/**'],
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
          { text: '定时任务', link: '/guide/schedule' },
          { text: '磁盘分析', link: '/guide/disk' },
          { text: '智能动态首页', link: '/guide/home-feed' },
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
