---
layout: home
hero:
  name: LmDesk
  text: 数据库、服务器、定时任务放一个窗口里
  tagline: 免费开源，Mac、Windows、Linux 都能装。连接存本地，不用注册账号。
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
  - title: 连接管得住
    details: MySQL、PostgreSQL、Redis、MongoDB 等十几种数据源，加上 SSH、Docker、FTP，连接列表里一起找。密码用主密码加密存本地。
  - title: 定时任务能串流水线
    details: 每天晚上十一点半扫服务器磁盘，只删标了可放心清的垃圾。这种活可以排成定时任务，删之前有上限，删完有记录。
  - title: 首页会自己看情况
    details: 智能动态在本地学你的使用习惯，磁盘快满、连接打满这类事提前说，预测写清依据和置信度。没调用大模型，数据不出本机。
  - title: AI 能动手
    details: 配上自己的模型接口，AI 可以查表、跑 SQL、操作终端和文件。危险操作先弹审批，你点头才执行。
---

## 从哪看起

第一次用，先看[安装](/guide/install)，Mac 提示软件已损坏的解决办法也写在那篇里。装好之后看[连接数据源](/guide/connections)，连上一个库就能开始查了。

已经在用，想把重复的活交出去的，直接看[定时任务](/guide/schedule)。磁盘老是满的，看[磁盘分析](/guide/disk)，它会告诉你每个大文件是什么、能不能删。

![智能动态首页](/images/guide/home.jpg)

首页长这样。卡片可以拖着换，点开能展开成一列慢慢看。

