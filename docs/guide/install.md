---
description: LmDesk 安装教程：Mac、Windows、Linux 下载哪个包，Mac 首次打开被拦截怎么办，装好后怎么更新。
---

# 安装 LmDesk

LmDesk 是装在自己电脑上的桌面软件，免费开源，不用注册账号，也没有会员。数据库、SSH、Docker、文件传输这些活都在本机操作，连接信息存在本地的加密连接库里，不经过谁的服务器。

这篇只讲三件事：下哪个包、怎么装、第一次打开被系统拦下时怎么办。装好之后建连接看下一篇。

![LmDesk 主界面](/images/guide/main.jpg)

*图：打开后的样子。左侧是连接列表，里面先有一条内置的「本地终端」，点开就能敲命令。*

## 选择安装包 {#choose}

当前已发布 v0.1.6。下面每个链接都直达对应安装包，链接走 GitHub 的 latest 通道，以 [latest 发布页](https://github.com/xiaoyi0523/LmDesk/releases/latest) 实际指向的版本为准；文件名对不上时，去 latest 页按同样的系统和架构后缀选。

### macOS

两个 dmg 并列，按芯片选一个：

- Apple 芯片（M1、M2、M3、M4 等）：[LmDesk_0.1.6_aarch64.dmg](https://github.com/xiaoyi0523/LmDesk/releases/latest/download/LmDesk_0.1.6_aarch64.dmg)
- Intel 芯片：[LmDesk_0.1.6_x64.dmg](https://github.com/xiaoyi0523/LmDesk/releases/latest/download/LmDesk_0.1.6_x64.dmg)

不知道自己是哪种芯片，点屏幕左上角苹果菜单 →「关于本机」，里面写着芯片型号。写 Apple 开头的是 Apple 芯片，写 Intel 的下 x64。下错了要么打不开，要么靠转译跑得慢，没必要将就，重新下对的那个。

Mac 系统版本至少要 11.0，老于这个版本装不上，先升级系统或者换台机器。

### Windows

优先下 x64 安装程序：

- 推荐：[LmDesk_0.1.6_x64-setup.exe](https://github.com/xiaoyi0523/LmDesk/releases/latest/download/LmDesk_0.1.6_x64-setup.exe)
- 需要 MSI 格式时再下这个：[LmDesk_0.1.6_x64_en-US.msi](https://github.com/xiaoyi0523/LmDesk/releases/latest/download/LmDesk_0.1.6_x64_en-US.msi)

目前没有原生 ARM64 包，ARM 设备不要下错架构硬装。

### Linux

都是 amd64 包，按发行版选：

- Debian、Ubuntu：[LmDesk_0.1.6_amd64.deb](https://github.com/xiaoyi0523/LmDesk/releases/latest/download/LmDesk_0.1.6_amd64.deb)
- 不想装进系统：[LmDesk_0.1.6_amd64.AppImage](https://github.com/xiaoyi0523/LmDesk/releases/latest/download/LmDesk_0.1.6_amd64.AppImage)

没有 rpm 包，Fedora 等发行版用 AppImage。

### 在手机上，或者不确定下哪个

LmDesk 没有手机版，不要在手机上直接下载安装包。把下载页链接复制下来，到电脑上打开再选：

```text
https://xiaoyi0523.github.io/LmDesk/guide/install#choose
```

不确定系统或架构时，先看上面各系统的识别方法；还是拿不准就去 [latest 发布页](https://github.com/xiaoyi0523/LmDesk/releases/latest) 对照文件名，别下签名和更新文件（`.sig`、`latest.json` 那些不是安装包）。

## macOS 安装

1. 双击下载好的 `.dmg` 文件。
2. 把 LmDesk 图标拖进「应用程序」文件夹。
3. 关掉 dmg 窗口，从启动台或「应用程序」里打开 LmDesk。

### 第一次打开被拦下

Mac 包带了临时签名（ad-hoc），但没做苹果公证。第一次打开可能弹窗说无法验证开发者。这是系统对没走它审核流程的应用的例行拦截，放行一次就行：

1. 在「应用程序」里找到 LmDesk，不要双击。
2. 右键点它，选「打开」，弹窗里再点一次「打开」。
3. 新版 macOS 右键也过不去的话，打开系统设置 → 隐私与安全性，往下翻，找到被拦截的提示，点「仍要打开」。

放行过一次，之后双击就能开，不会每次都弹。

### 老版本提示「已损坏，无法打开」

很老的安装包没有内置临时签名，从网上下载带着隔离标记，打开会报已损坏、建议移到废纸篓。文件大概率没坏，先别真移。最省事的办法是重新下载最新版。实在不想重下，在终端里去掉隔离标记：

1. 打开「终端」应用。
2. 粘贴下面这行，回车。

```bash
xattr -cr /Applications/LmDesk.app
```

3. 再双击打开 LmDesk。

这条命令只清这个应用身上的隔离标记，不动其他文件。执行完没任何输出就是成功了，终端不吭声很正常。以后重新下载覆盖安装，可能还要再跑一遍。

## Windows 安装

1. 双击 `.exe` 安装包（下的是 `.msi` 就双击 `.msi`）。
2. 弹出 SmartScreen 说 Windows 已保护你的电脑，点「更多信息」，再点「仍要运行」。原因和 Mac 一样，安装包没买代码签名证书，系统先拦一下。
3. 按向导选安装位置，一路下一步，最后点完成。

装完在开始菜单和桌面都能找到。卸载走系统设置里的应用列表，和普通软件一样。Windows 版更新时是静默安装模式，点确认后它自己装，装完提示重启。

## Linux 安装

Debian、Ubuntu 用 `.deb`，双击安装或者用包管理器装。报依赖错误的话跑一句 `sudo apt install -f` 补齐。

不想装进系统就用 AppImage，下载后加执行权限直接跑：

```bash
chmod +x LmDesk*.AppImage
./LmDesk*.AppImage
```

AppImage 打不开，先看是不是缺 FUSE，装一下 `libfuse2` 再试。

## 第一次打开会看到什么

打开后左侧连接列表里已经有一条「本地终端」，这是内置的，跑的是你自己电脑的 shell，不用解锁也能用，查个本地文件、跑个脚本不用再切系统终端。它删不掉，也不用删。

你自己建的连接要先解锁连接库才看得到。第一次建连接时，软件会让你设一个主密码，用它加密连接库；以后每次启动输主密码解锁。主密码忘了没法找回，这件事在连接那篇里细说，设的时候记在靠谱的地方。

桌面端只显示你自己建的真连接，没有演示数据。列表空着是正常的，建一个就有了。

## 更新

LmDesk 接了 GitHub Releases 的自动更新。有新版本时应用里会提示，确认后它自己下载、验签名、安装，重启生效，不用再去网页下包。也可以去设置页的「关于与更新」里手动检查，那里能看到下载进度和更新日志。

更新只换程序本身，连接库在本地数据目录里，不动你的连接。更新下载一直失败，先查网络能不能连上 GitHub。连不上就手动去 Releases 页面下新版覆盖安装，数据一样不会丢。

## 注意事项

- 安装包只从 GitHub Releases 下。别处转发的包谁改过什么说不清，里面存的可是你的服务器密码。
- Mac 下错芯片包、Windows 下错架构，是最常见的「装不上」原因，先对一遍文件名。
- 覆盖安装、自动更新都不会清连接库。真正会清连接库的只有解锁弹窗里的「忘记主密码？重置连接库」，那个按钮别乱点。

## 常见问题

**双击没反应，或者闪退？**
先确认包下对了（芯片、架构）。Mac 上先按上面右键「打开」走一遍。还不行就删掉重新下最新版，老包和新系统不合拍的情况也有。

**打开后连接列表是空的，是不是没装好？**
不是。第一次用本来就是空的，只有一条本地终端。建连接的方法在下一篇。

**更新提示有新版，点了下载一直失败？**
多半是连不上 GitHub。换个网络重试，或者手动下新版覆盖安装，效果一样。

**装好之后第一件事做什么？**
建连接。左下角有新建入口，下一篇一步步讲。
