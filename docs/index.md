---
layout: home
hero:
  name: LmDesk
  text: 数据库、服务器、自动化放一个窗口里
  tagline: 免费开源，Mac、Windows、Linux 都能装。连接存本地，不用注册账号，打开就能用。
  image:
    src: /images/guide/home.jpg
    alt: 智能动态首页
  actions:
    - theme: brand
      text: 先看安装
      link: /guide/install
    - theme: alt
      text: 去下载
      link: https://github.com/xiaoyi0523/LmDesk/releases
features:
  - icon: 🗄️
    title: 连接管得住
    details: MySQL、PostgreSQL、Redis、MongoDB 等十几种数据源，加上 SSH、Docker、FTP，连接列表里一起找。密码用主密码加密存本地。
    link: /guide/connections
    linkText: 连接数据源
  - icon: ⏰
    title: 自动化能串流水线，也能编排
    details: 每天晚上十一点半扫服务器磁盘，只删标了可放心清的垃圾。这种活可以排成自动化任务，删之前有上限，删完有记录。关掉应用也能交给系统调度按时跑，机器睡着了则等醒来再说。
    link: /guide/schedule
    linkText: 自动化
  - icon: 🧠
    title: 首页会自己看情况
    details: 智能动态在本地学你的使用习惯，磁盘快满、连接打满这类事提前说，预测写清依据和置信度。没调用大模型，数据不出本机。
    link: /guide/home-feed
    linkText: 智能动态首页
  - icon: 🤖
    title: AI 能动手
    details: 配上自己的模型接口，AI 可以查表、跑 SQL、操作终端和文件。危险操作先弹审批，你点头才执行。
    link: /guide/ai
    linkText: AI 助手
---

<div class="lm-section">
  <h2>长什么样</h2>
  <p class="lm-sub">下面都是软件里的真实界面。点任意一张，跳到对应的教程。</p>
  <div class="lm-shots">
    <a class="lm-shot" href="./guide/schedule">
      <img src="/images/guide/schedule-list.jpg" alt="自动化" />
      <div class="lm-cap"><b>自动化</b><span>任务、编辑器、历史、日历、模板、健康，加上运行中心和告警中心。流水线能串行也能并行编排，失败了能从失败那一步继续。</span></div>
    </a>
    <a class="lm-shot" href="./guide/disk">
      <img src="/images/guide/disk-treemap.jpg" alt="磁盘分析" />
      <div class="lm-cap"><b>磁盘分析</b><span>矩形树图一眼看出空间被谁吃了。每个大文件都会标明是什么、能不能删，认不出来就标未识别，不乱判。</span></div>
    </a>
    <a class="lm-shot" href="./guide/monitor">
      <img src="/images/guide/monitor-overview.jpg" alt="资源监控" />
      <div class="lm-cap"><b>资源监控</b><span>本机和 SSH 服务器的 CPU、内存、磁盘、网络一屏看完，历史曲线能回溯，进程列表实时刷新。</span></div>
    </a>
    <a class="lm-shot" href="./guide/query">
      <img src="/images/guide/mysql.jpg" alt="查数据" />
      <div class="lm-cap"><b>查数据</b><span>结果网格走 Canvas 绘制，一万行滚动也不卡。表设计器、ER 图、结构同步、慢查询都在手边。</span></div>
    </a>
    <a class="lm-shot" href="./guide/ssh-sftp">
      <img src="/images/guide/ssh.jpg" alt="SSH 和文件传输" />
      <div class="lm-cap"><b>SSH 和文件传输</b><span>终端、文件管理、传输面板在一个窗口。本地文件直接拖进服务器目录就能上传。</span></div>
    </a>
    <a class="lm-shot" href="./guide/ai">
      <img src="/images/guide/ai-chat.jpg" alt="AI 助手" />
      <div class="lm-cap"><b>AI 助手</b><span>33 个工具全集：查表、跑查询、终端命令、文件读写、画图。危险操作走审批，不会自作主张。</span></div>
    </a>
  </div>
</div>

<div class="lm-section">
  <h2>几个数字</h2>
  <p class="lm-sub">不堆参数，就这几样是日常真用得上的。</p>
  <div class="lm-stats">
    <div class="lm-stat"><b>13+</b><span>种数据源</span></div>
    <div class="lm-stat"><b>33</b><span>个 AI 工具</span></div>
    <div class="lm-stat"><b>14</b><span>个自动化模板</span></div>
    <div class="lm-stat"><b>0</b><span>账号要注册</span></div>
  </div>
</div>

<div class="lm-cta">
  <div class="lm-cta-inner">
    <h2>装上试试</h2>
    <p>三端都有安装包，装好之后自动更新。第一次用先看安装那篇，Mac 提示软件已损坏的解决办法也写在里面。</p>
    <a href="./guide/install">看安装教程</a>
  </div>
</div>
