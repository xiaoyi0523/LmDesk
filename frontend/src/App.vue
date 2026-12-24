<template>
  <div class="app" :class="{mac:isMacDesktop}">
    <!-- 顶栏 -->
    <header class="topbar" data-tauri-drag-region>
      <div class="logo"><img class="logo-mark" src="/logo.png" alt="" width="18" height="18">LmDesk</div>
      <nav v-if="breadcrumb.length" class="crumbs">
        <template v-for="(c,i) in breadcrumb" :key="i">
          <span v-if="i" class="crumb-sep">›</span>
          <span class="crumb"><v-icon size="14">{{ c.icon }}</v-icon>{{ $t(c.label) }}</span>
        </template>
      </nav>
      <SceneReturn />
      <SafetyBadge v-if="activeTab && envOf(activeTab.asset)" :asset="activeTab.asset"
        :grant="activeGrant" @request-grant="onRequestGrant" />
      <span class="top-spacer"></span>
      <!-- 服务器指标开关只控制指标面板入口（审计四-22），广播/历史独立显示 -->
      <template v-if="sshTab">
        <button class="ext-btn" :title="$t('终端输入广播')" @click.stop="sshAction('broadcast')"><v-icon size="16">mdi-broadcast</v-icon></button>
        <button class="ext-btn" :title="$t('历史命令')" @click.stop="sshAction('history')"><v-icon size="16">mdi-cloud-clock-outline</v-icon></button>
        <button v-if="settingBool('general/基本/服务器指标')" class="ext-btn" :title="$t('显示服务器面板')" @click.stop="sshAction('server')"><v-icon size="16">mdi-server</v-icon></button>
      </template>
      <div class="top-actions" :class="{'close-left':showWinControls && settingBool('general/基本/关闭按钮位置')}">
        <button class="ext-btn hub-btn" :class="{on:hubOpen}" :title="$t('任务中心 / 操作审计 / 诊断')" @click.stop="toggleHub"><v-icon size="16">mdi-format-list-checks</v-icon></button>
        <button class="transfer-pill" :title="$t('文件传输')" @click.stop="transferPanelOpen.open=!transferPanelOpen.open"><v-icon size="16">mdi-progress-download</v-icon><span v-if="transferActive" class="transfer-badge">{{ transferActive }}</span></button>
        <button class="ext-btn" :title="$t('当前主题：')+(dark?$t('暗色'):$t('亮色'))+$t('，点击切换 · 右键打开主题选择')"
                @click.stop="toggleTheme($event)" @contextmenu.prevent.stop="openThemeMenu($event)">
          <v-icon size="14">mdi-theme-light-dark</v-icon>
        </button>
        <button class="ext-btn" :title="settingBool('general/系统通知/禁止系统通知')?$t('系统通知已禁止，点击恢复'):$t('禁止系统通知')"
                @click.stop="toggleNotifyProhibit"><v-icon size="14">{{ settingBool('general/系统通知/禁止系统通知')?'mdi-bell-off-outline':'mdi-bell-outline' }}</v-icon></button>
        <button class="ext-btn" :title="$t('立即锁屏')" @click.stop="lockNow"><v-icon size="14">mdi-lock-outline</v-icon></button>
        <button class="ext-btn" :title="$t('检查更新')" @click="checkUpdate"><v-icon size="14">mdi-arrow-up-circle-outline</v-icon></button>
        <button class="ext-btn" :title="$t('菜单')" @click.stop="openTopMenu($event)"><v-icon size="14">mdi-dots-vertical</v-icon></button>
        <!-- 桌面壳：Mac 用原生红绿灯，只留置顶；Win/Linux 显示完整窗口按钮；Web 全部隐藏 -->
        <button v-if="showPinBtn" class="win-btn" :title="pinned?$t('取消置顶'):$t('窗口置顶')" :style="pinned?{color:'var(--primary)'}:{}" @click="togglePin"><v-icon size="16">{{ pinned?'mdi-pin':'mdi-pin-outline' }}</v-icon></button>
        <template v-if="showWinControls">
          <button class="win-btn" :title="$t('最小化')" @click="winControl('minimize')"><v-icon size="16">mdi-window-minimize</v-icon></button>
          <button class="win-btn" :title="$t('最大化/还原')" @click="winControl('maximize')"><v-icon size="16">mdi-window-maximize</v-icon></button>
          <button class="win-btn close" :title="$t('关闭窗口')" @click="winControl('close')"><v-icon size="16">mdi-window-close</v-icon></button>
        </template>
      </div>
    </header>
    <TransferPanel :open="transferPanelOpen.open" @close="transferPanelOpen.open=false" />
    <SafetyConfirmHost />
    <LockScreen />
    <div class="main">
      <!-- 左侧图标栏 -->
      <nav class="rail">
        <button v-for="r in rail" :key="r.key" class="rail-btn" :class="{on:railOn(r)}" :title="railTitle(r)" @click="railClick(r)">
          <v-icon size="18" :color="r.key==='favorite'&&railOn(r)?'#E8B93C':undefined">{{ r.key==='favorite'&&railOn(r)?'mdi-star':r.icon }}</v-icon>
        </button>
        <div class="rail-spacer"></div>
        <button class="rail-btn" :title="$t('添加快捷项')" @click.stop="openQuickAddMenu($event)"><v-icon size="18">mdi-plus</v-icon></button>
      </nav>
      <!-- 连接面板 -->
      <aside v-if="route==='home' && showAssets" class="asset-panel lm-card" :class="{'ai-panel':panelMode==='ai','monitor-panel':panelMode==='monitor'||panelMode==='schedule'}">
        <component v-if="panelMode==='ai'" :is="aiPanelComp" panel :assets="allFlatAssets" />
        <MonitorPanel v-if="panelMode==='monitor'" :assets="allFlatAssets" @open="openMonitor" />
        <SchedulePanel v-if="panelMode==='schedule'" :assets="allFlatAssets" @open="openSchedule" @toast="showToast" />
        <div v-if="panelMode!=='ai' && panelMode!=='monitor' && panelMode!=='schedule'" class="asset-head">
          <span class="asset-title">{{ $t(panelMode==='quick' ? $t('快捷命令') : $t('连接列表')) }}</span>
          <div class="asset-tools">
            <button class="tool-btn" :class="{on:searching}" :title="$t('搜索')" @click="toggleSearch"><v-icon size="16">mdi-magnify</v-icon></button>
            <button class="tool-btn" :title="$t('定位到选中项')" @click="assetTool(locateCurrent)"><v-icon size="16">mdi-crosshairs-gps</v-icon></button>
            <button class="tool-btn" :title="(anyCollapsed||navMode)?$t('点击全部展开'):$t('点击全部收缩')" @click="assetTool(toggleAllGroups)"><v-icon size="16">{{ (anyCollapsed||navMode)?'mdi-expand-all':'mdi-collapse-all' }}</v-icon></button>
            <button class="tool-btn" :class="{on:showEmptyGroups}" :title="showEmptyGroups?$t('点击隐藏空目录'):$t('点击显示空目录')" @click="assetTool(()=>showEmptyGroups=!showEmptyGroups)"><v-icon size="16">mdi-folder-eye-outline</v-icon></button>
            <button class="tool-btn" :class="{on:navMode}" :title="$t('导航模式（仅显示文件夹）')" @click="assetTool(()=>navMode=!navMode)"><v-icon size="16">mdi-file-tree</v-icon></button>
            <button class="tool-btn" :title="panelMode==='quick'?$t('创建快捷命令'):$t('创建连接')" @click.stop="panelMode==='quick'?openQuickCmdForm():openCreateMenu($event)"><v-icon size="16">mdi-link-plus</v-icon></button>
          </div>
        </div>
        <div v-if="searching && panelMode!=='ai' && panelMode!=='monitor' && panelMode!=='schedule'" class="asset-search"><v-icon size="15">mdi-magnify</v-icon><input ref="searchInput" v-model="keyword" :placeholder="panelMode==='quick'?$t('搜索快捷命令...'):$t('搜索连接...')" @keydown.esc="toggleSearch"></div>
        <div v-if="panelMode==='assets' && (healthFilter!=='all'||onlyFavorite||activeTag||envFilter)" class="asset-filter">
          <button v-for="f in healthFilters" :key="f.key" class="filter-chip" :class="{on:healthFilter===f.key}"
                  :title="$t('按健康状态筛选：')+f.label" @click="healthFilter=f.key">
            <span v-if="f.key!=='all'" class="health-dot" :class="f.key"></span>{{ f.label }}<span class="muted">{{ healthCounts[f.key] }}</span></button>
          <button class="filter-chip" :class="{on:onlyFavorite}" @click="onlyFavorite=!onlyFavorite">
            <v-icon size="13" :color="onlyFavorite?'#E8B93C':undefined">{{ onlyFavorite?'mdi-star':'mdi-star-outline' }}</v-icon>{{ $t('只看收藏') }}</button>
          <button v-for="e in envFilters" :key="e.v" class="filter-chip" :class="{on:envFilter===e.v}"
                  :title="$t('按环境筛选：')+e.label" @click="envFilter=envFilter===e.v?'':e.v">
            <v-icon size="13">mdi-earth</v-icon>{{ e.label }}<span class="muted">{{ e.count }}</span></button>
          <button v-for="t in allTags" :key="t.name" class="filter-chip" :class="{on:activeTag===t.name}"
                  :style="activeTag===t.name?{background:t.color+'26',color:t.color,borderColor:t.color+'88'}:{}"
                  @click="activeTag=activeTag===t.name?'':t.name">
            <span class="tag-dot" :style="{background:t.color}"></span>{{ $t(t.name) }}<span class="muted">{{ t.count }}</span></button>
        </div>
        <div v-if="panelMode==='quick'" class="asset-tree" @contextmenu.prevent="openQuickCmdMenu($event,null)">
          <div v-if="!filteredQuickCmds.length" class="asset-empty quick-empty">{{ $t('暂无数据，在此鼠标右键可创建快捷命令') }}</div>
          <div v-for="q in filteredQuickCmds" :key="q.id" class="asset-row quick-row" :title="q.command+$t('（点击复制）')"
               @click="copyQuickCmd(q)" @contextmenu.prevent.stop="openQuickCmdMenu($event,q)">
            <v-icon size="18">mdi-console-line</v-icon><span class="asset-name">{{ q.name }}</span>
          </div>
        </div>
        <div v-else-if="panelMode==='assets'" ref="treeEl" class="asset-tree" @scroll.passive="onTreeScroll" @contextmenu.prevent="openAssetMenu($event,null)">
          <div v-if="assetsLoading && !filteredGroups.length" class="asset-state" role="status">
            <span class="spinner"></span>{{ $t('正在加载连接…') }} </div>
          <div v-else-if="!filteredGroups.length" class="asset-empty">
            <template v-if="keyword.trim() || onlyFavorite || activeTag || envFilter || healthFilter!=='all' || category==='favorite'"> {{ $t('未找到匹配当前筛选的连接') }}<br>
              <button class="lm-btn" style="margin-top:10px" @click="keyword='';onlyFavorite=false;activeTag='';envFilter='';healthFilter='all';category='all'">{{ $t('清除筛选') }}</button>
            </template>
            <template v-else>{{ $t('暂无数据，在此鼠标右键可创建连接') }}</template>
          </div>
          <!-- 虚拟滚动：只渲染可视区行，千条连接也不卡；行高固定见样式 -->
          <div v-else :style="{height:treeTotalH+'px',position:'relative'}">
            <div :style="{transform:`translateY(${treeOffsetY}px)`}">
              <template v-for="row in visibleRows" :key="row.key">
                <div v-if="row.kind==='group'" class="group-row" :style="{height:row.h+'px'}" @click="collapsed[row.name]=!collapsed[row.name]" @contextmenu.prevent.stop="openAssetMenu($event,null,row.name)">
                  <v-icon size="15">{{ collapsed[row.name]?'mdi-chevron-right':'mdi-chevron-down' }}</v-icon>
                  <v-icon size="18" color="#E8B93C">mdi-folder</v-icon><span class="asset-name">{{ $t(row.name) }}</span>
                </div>
                <div v-else-if="row.kind==='tnode'" class="tnode-row" :style="{height:row.h+'px',paddingLeft:(8+row.depth*20)+'px'}" :class="{on:row.current}"
                     @click="dbNav(row.assetId,row.nav||{})" @dblclick="dbNav(row.assetId,{...(row.nav||{}),dbl:true})"
                     @contextmenu.prevent.stop="row.menu==='db'?openDbMenu($event,row):(row.menu==='cat'||row.pinnable)?openCatMenu($event,{assetId:row.assetId,db:row.db,cat:{label:row.catLabel}}):openTnodeMenu($event,row)">
                  <v-icon v-if="row.hasChildren" size="15" @click.stop="dbNav(row.assetId,{...(row.nav||{}),toggle:row.key})">{{ row.expanded?'mdi-chevron-down':'mdi-chevron-right' }}</v-icon>
                  <span v-else class="tnode-sp"></span>
                  <span v-if="row.dot" class="tnode-dot" :style="{background:row.dot}"></span>
                  <v-icon size="17" :color="row.color">{{ row.icon }}</v-icon><span class="asset-name">{{ row.label }}</span>
                  <span v-if="row.count!=null" class="cat-cnt" :class="{on:row.countOn}">{{ row.count }}</span>
                  <button v-if="row.pinnable" class="fav-btn obj-pin" :class="{on:row.pinned}" :title="row.pinned?$t('取消置顶'):$t('点击置顶')"
                          @click.stop="pinTreeObj(row)">
                    <v-icon size="14" :color="row.pinned?'var(--primary)':undefined">{{ row.pinned?'mdi-pin':'mdi-pin-outline' }}</v-icon>
                  </button>
                </div>
                <div v-else-if="row.kind==='db'" class="db-row" :style="{height:row.h+'px'}" :class="{on:row.current,catcur:row.catCurrent}"
                     @click="dbNav(row.assetId,{db:row.db})" @dblclick="dbNav(row.assetId,{db:row.db})"
                     @contextmenu.prevent.stop="openDbMenu($event,row)">
                  <v-icon size="15" @click.stop="toggleDbExpand(row)">{{ row.expanded?'mdi-chevron-down':'mdi-chevron-right' }}</v-icon>
                  <v-icon size="18" color="#5B9E46">mdi-database</v-icon><span class="asset-name">{{ row.db }}</span>
                </div>
                <div v-else-if="row.kind==='cat'" class="cat-row" :style="{height:row.h+'px'}" :class="{on:row.current}"
                     @click="dbNav(row.assetId,{db:row.db,cat:row.cat.label})"
                     @contextmenu.prevent.stop="openCatMenu($event,row)">
                  <v-icon v-if="row.expandable" size="15" @click.stop="toggleCatExpand(row)">{{ row.expanded?'mdi-chevron-down':'mdi-chevron-right' }}</v-icon>
                  <span v-else class="tnode-sp"></span>
                  <v-icon size="17" :color="row.cat.color">{{ row.cat.icon }}</v-icon><span class="asset-name">{{ row.cat.label }}</span>
                  <span class="cat-cnt" :class="{on:row.current}">{{ row.cat.count }}</span>
                </div>
                <div v-else-if="row.kind==='obj'" class="obj-row" :style="{height:row.h+'px'}" :class="{on:row.current,pinned:row.pinned}"
                     @click="dbNav(row.assetId,{db:row.db,cat:row.cat,table:row.name,objKind:row.objKind})"
                     @dblclick="dbNav(row.assetId,{db:row.db,cat:row.cat,table:row.name,objKind:row.objKind,dbl:true})"
                     @contextmenu.prevent.stop="openCatMenu($event,{assetId:row.assetId,db:row.db,cat:{label:row.cat}})">
                  <span class="tnode-sp"></span>
                  <v-icon size="16" :color="row.color">{{ row.icon }}</v-icon><span class="asset-name">{{ row.name }}</span>
                  <button class="fav-btn obj-pin" :class="{on:row.pinned}" :title="row.pinned?$t('取消置顶'):$t('点击置顶')"
                          @click.stop="pinTreeObj(row)">
                    <v-icon size="14" :color="row.pinned?'var(--primary)':undefined">{{ row.pinned?'mdi-pin':'mdi-pin-outline' }}</v-icon>
                  </button>
                </div>
                <div v-else class="asset-row" :style="{height:row.h+'px'}" :class="{on:activeTab?.assetId===row.asset.id && !(assetTreeExpandable(row.asset)&&dbTrees[row.asset.id]?.expanded),expanded:assetTreeExpandable(row.asset)&&!!dbTrees[row.asset.id]?.expanded,'has-chev':assetTreeExpandable(row.asset)}"
                     @click="onAssetRowClick(row.asset)" @dblclick="openAsset(row.asset,true)"
                     :title="rowTitle(row.asset)"
                     @mouseenter="prefetchView(row.asset)" @contextmenu.prevent.stop="openAssetMenu($event,row.asset)">
                  <v-icon v-if="assetTreeExpandable(row.asset)" size="15" class="asset-chev" @click.stop="toggleAssetExpand(row.asset)">{{ dbTrees[row.asset.id]?.expanded?'mdi-chevron-down':'mdi-chevron-right' }}</v-icon>
                  <v-icon size="18" :color="typeColor[row.asset.type]||'#888'">{{ typeIcon[row.asset.type]||'mdi-database' }}</v-icon>
                  <span class="asset-name" :class="{bold:assetTreeExpandable(row.asset)&&!!dbTrees[row.asset.id]?.expanded}" :title="rowTitle(row.asset)">{{ $t(row.asset.name) }}</span>
                  <span v-if="envOf(row.asset)==='生产'" class="env-chip">{{ $t('生产') }}</span>
                  <button v-if="assetTreeExpandable(row.asset)&&dbTrees[row.asset.id]?.expanded" class="fav-btn db-more" :title="$t('更多')" @click.stop="assetMore($event,row.asset)"><v-icon size="15">mdi-dots-horizontal</v-icon></button>
                  <span v-if="settingBool('appearance/界面/显示连接延迟') && healthRecord(row.asset.id)?.latency_ms!=null" class="ping">{{ healthRecord(row.asset.id).latency_ms }}ms</span>
                  <button class="fav-btn" :class="{on:row.asset.favorite}" :title="row.asset.favorite?$t('取消收藏'):$t('收藏')"
                          @click.stop="toggleFavorite(row.asset)">
                    <v-icon size="15" :color="row.asset.favorite?'#E8B93C':undefined">{{ row.asset.favorite?'mdi-star':'mdi-star-outline' }}</v-icon></button>
                </div>
              </template>
            </div>
          </div>
        </div>
      </aside>
      <!-- 内容区 -->
      <section class="content lm-card" :class="{plain:route!=='home'}">
        <template v-if="route==='home'">
          <div class="tabs-bar" :class="{multiline:settingBool('general/标签/多行标签'),shrink:settingBool('general/标签/自动缩略标签')}">
            <button v-if="settingBool('general/基本/智能动态首页')" class="tab list-tab" :class="{on:!activeTab&&feedOpen}" @click="openFeed"><v-icon size="14">mdi-home-outline</v-icon>{{ $t('首页') }}</button>
            <button class="tab list-tab" :class="{on:(!activeTab&&!feedOpen&&!scheduleOpen)||activeTab?.hidden}" @click="scheduleOpen=false;listTabClick()"><v-icon size="14">mdi-format-list-bulleted</v-icon>{{ $t('列表') }}<span class="tab-chev" :title="$t('最近视图')" @click.stop="openRecentViews($event)"><v-icon size="14">mdi-chevron-down</v-icon></span></button>
            <button class="tab list-tab" :class="{on:!activeTab&&scheduleOpen}" @click="openSchedule()"><v-icon size="14">mdi-clock-outline</v-icon>{{ $t('自动化') }}</button>
            <button v-for="t in tabs" v-show="!t.hidden" :key="t.assetId" class="tab" :class="{on:activeTab?.assetId===t.assetId,flash:t.flash}" :title="t.label||$t(t.asset.name)" @click="activateTab(t)" @mousedown.middle.prevent="middleCloseTab(t)">
              <v-icon size="15" :color="typeColor[t.asset.type]||'#888'">{{ typeIcon[t.asset.type]||'mdi-database' }}</v-icon>
              <span class="tab-title">{{ t.label||$t(t.asset.name) }}</span>
              <span class="tab-close" :title="$t('关闭')" @click.stop="closeTab(t)"><v-icon size="13">mdi-close</v-icon></span>
            </button>
          </div>
          <div v-if="activeTab && claimOf(activeTab.assetId)" class="claim-banner" role="status">
            <v-icon size="15">mdi-lock-outline</v-icon>
            <span>{{ $t('此连接已被 CLI 认领（进程 {0}），界面为只读镜像', [claimOf(activeTab.assetId).pid || '-']) }}</span>
            <button class="lm-btn" @click="releaseClaimUi(activeTab.assetId)">{{ $t('释放认领') }}</button>
          </div>
          <div class="content-body" :class="{'claim-readonly': activeTab && claimOf(activeTab.assetId)}">
            <!-- A01: 按标签 assetId 强制隔离实例；KeepAlive 包在 template v-if 内，避免打断 v-else-if -->
            <template v-if="activeTab && activeView">
              <KeepAlive :max="12">
                <component :is="activeView" :key="'tab:'+activeTab.assetId" :asset="activeTab.asset" />
              </KeepAlive>
            </template>
            <div v-else-if="activeTab" class="placeholder">{{ $t('{0} 视图组件尚未还原', [activeTab.asset.name]) }}</div>
            <ScheduleView v-else-if="scheduleOpen" :assets="allFlatAssets" :initial-task-id="scheduleTaskId" :initial-draft="scheduleDraft" @toast="showToast" />
            <HomeFeed v-else-if="feedOpen && settingBool('general/基本/智能动态首页')" :assets="allFlatAssets" @open="onFeedOpen" @quick="onFeedQuick" />
            <div v-else class="home-empty">
              <div class="shortcuts">
                <div v-for="s in shortcuts" :key="s.label" class="sc-row"><span class="sc-label">{{ s.label }}</span>
                  <span class="sc-keys"><kbd v-for="k in s.keys" :key="k" class="key">{{ k }}</kbd></span></div>
              </div>
            </div>
          </div>
        </template>
        <component v-else-if="routeComponent" :is="routeComponent" preview />
        <div v-else class="placeholder">{{ $t('{0} 页面组件尚未还原', [route]) }}</div>
      </section>
    </div>
    <!-- 右键/顶栏菜单（Transition 负责进出场；顶栏入口再次点击可关闭） -->
    <Transition name="lm-menu">
      <div v-if="menu" :key="menu.kind||'ctx'" class="lm-menu" :style="{left:menu.x+'px',top:menu.y+'px',minWidth:(menu.width||200)+'px',width:menu.width?menu.width+'px':undefined,transformOrigin:menu.origin||'top left'}" @click.stop>
        <template v-for="(m,i) in menu.items" :key="i">
          <div v-if="m.sep" class="sep"></div>
          <div v-else class="mi" :class="{disabled:m.disabled}" :title="m.disabled&&m.reason?$t(m.reason):undefined" @mouseenter="m.submenu?openSubmenu(m,$event):submenu=null" @click="menuClick(m)">
            <v-icon v-if="m.icon" size="15">{{ m.icon }}</v-icon>{{ m.label }}
            <span v-if="m.hotkey" class="mi-hotkey">{{ menuHotkey(m.hotkey) }}</span>
            <span v-if="m.submenu" class="sub">›</span>
          </div>
        </template>
      </div>
    </Transition>
    <Transition name="lm-menu">
      <div v-if="submenu" class="lm-menu" :style="{left:submenu.x+'px',top:submenu.y+'px',minWidth:(submenu.width||200)+'px',width:(submenu.width||200)+'px'}" @click.stop>
        <template v-for="(s,i) in submenu.items" :key="i">
          <div v-if="s==='—'" class="sep"></div>
          <div v-else class="mi" @click="submenuClick(s)">
            <v-icon v-if="!noIconSub.includes(s)" size="15" :color="typeColor[s]||'#888'">{{ submenuIcon(s) }}</v-icon>{{ s }}</div>
        </template>
      </div>
    </Transition>

    <Transition name="lm-pop"><div v-if="unlockOpen" class="lm-mask">
      <div class="lm-dialog">
        <h3>{{ vaultExists ? $t('解锁连接库') : $t('创建连接库') }}</h3>
        <p class="muted">{{ vaultExists ? $t('请输入创建时设置的主密码') : $t('首次使用将以此主密码创建加密连接库') }}</p>
        <input v-model="masterPassword" type="password" class="lm-input" :class="{invalid:unlockErr}" :placeholder="$t('主密码')" autocomplete="current-password" @input="unlockErr=''" @keyup.enter="doUnlock">
        <p v-if="unlockErr" class="lm-err" role="alert">{{ unlockErr }}</p>
        <p v-if="vaultExists" class="muted" style="font-size:12px;margin:0">
          <button type="button" class="lm-btn ghost" style="padding:0;height:auto;min-width:0" :disabled="unlockBusy" @click="resetVault">{{ $t('忘记主密码？重置连接库') }}</button>
        </p>
        <div class="lm-actions">
          <button class="lm-btn" :disabled="unlockBusy" @click="unlockOpen=false">{{ $t('稍后') }}</button>
          <button class="lm-btn primary" :disabled="unlockBusy" @click="doUnlock">{{ unlockBusy ? $t('解锁中…') : (vaultExists ? $t('解锁') : $t('创建并解锁')) }}</button>
        </div>
      </div>
    </div></Transition>
    <AssetConfigEditor v-if="editorState" :kind="editorState.kind" :type-label="editorState.typeLabel"
      :initial="editorState.initial" :group="editorState.group" :ssh-assets="sshAssetOptions"
      @close="editorState=null" @save="saveFromEditor" />
    <!-- 目录（参考实现：请输入目录名称 小弹窗） -->
    <Transition name="lm-pop"><div v-if="dirDialogOpen" class="lm-mask" @click.self="dirDialogOpen=false">
      <div class="lm-dialog dir-dialog">
        <h3>{{ $t('请输入目录名称') }}</h3>
        <input ref="dirNameInput" v-model="dirName" class="lm-input" :placeholder="$t('目录名称')" @keyup.enter="createDirectory">
        <div class="lm-actions">
          <button class="lm-btn" @click="dirDialogOpen=false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="!dirName.trim()" @click="createDirectory">{{ $t('确定') }}</button>
        </div>
      </div>
    </div></Transition>
    <!-- 批量导入（参考实现右键更多：通过文本批量导入SSH / 批量创建 Docker 连接） -->
    <Transition name="lm-pop"><div v-if="batchDialog" class="lm-mask" @click.self="batchDialog=null">
      <div class="lm-dialog wide">
        <h3>{{ batchDialog.title }}</h3>
        <p class="muted" style="font-size:12px">{{ batchDialog.hint }}</p>
        <textarea v-model="batchText" class="lm-input batch-text" rows="8" :placeholder="batchDialog.ph"></textarea>
        <p v-if="batchErr" class="lm-err" role="alert">{{ batchErr }}</p>
        <div class="lm-actions">
          <button class="lm-btn" @click="batchDialog=null">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="!batchText.trim()||batchBusy" @click="doBatchCreate">{{ batchBusy?$t('创建中…'):$t('确定') }}</button>
        </div>
      </div>
    </div></Transition>
    <!-- 添加快捷连接（参考实现：请选择资产 选择器） -->
    <Transition name="lm-pop"><div v-if="quickPickOpen" class="quick-pick">
      <div class="qp-head">{{ $t('请选择连接') }}</div>
      <div class="qp-card">
        <div class="qp-search"><input v-model="quickPickKw" :placeholder="$t('搜索连接...')"><v-icon size="15">mdi-magnify</v-icon></div>
        <div class="qp-list">
          <label v-for="a in quickPickList" :key="a.id" class="qp-item" :class="{on:quickPickSel.includes(a.id)}">
            <input type="checkbox" :checked="quickPickSel.includes(a.id)" @change="toggleQuickPick(a.id)">
            <v-icon size="17" :color="typeColor[a.type]||'#888'">{{ typeIcon[a.type]||'mdi-database' }}</v-icon>
            <span class="qp-name">{{ a.name }}</span><span class="qp-host">{{ a.host }}</span>
          </label>
          <div v-if="!quickPickList.length" class="qp-empty">{{ $t('暂无连接') }}</div>
        </div>
      </div>
      <div class="qp-foot"><span>{{ $t('已选择: {0} 个', [quickPickSel.length]) }}</span>
        <button class="qp-ok" :disabled="!quickPickSel.length" @click="confirmQuickPick">{{ $t('确定') }}</button></div>
    </div></Transition>
    <component v-if="dialogComp" :is="dialogComp" preview @close="onDialogClose" @imported="loadRealAssets" @changed="()=>loadRealAssets(keyword||null)" />
    <component v-if="searchComp" :is="searchComp" preview @close="searchComp=null" @select="onSearchSelect" />
    <component v-if="historyComp" :is="historyComp" preview @close="historyComp=null" @select="onHistorySelect" />
    <TunnelManager v-if="tunnelOpen" @close="tunnelOpen=false" />
    <LmDialog v-if="queryHistoryOpen" :title="$t('查询历史')" :width="980" preview @close="queryHistoryOpen=false">
      <div style="height:min(66vh,620px)"><QueryHistory @fill-sql="onHistoryFill" /></div>
    </LmDialog>
    <SyncDialog v-if="syncAsset" :source-asset="syncAsset" :assets="allFlatAssets" @close="syncAsset=null" />
    <LmDialog v-model="hubOpen" :title="$t('任务与诊断')" :width="980">
      <RoadmapHub :asset="activeTab?.asset || null" :assets="allFlatAssets" :tabs="tabs" :initial-tab="hubTab" @open-asset="(a)=>{hubOpen=false;openAsset(a,true)}" @toast="showToast" />
    </LmDialog>
    <LocalServiceScan v-if="scanOpen" :existing="groups.flatMap(g=>g.assets)" @close="scanOpen=false" @imported="onScanImported" />
    <Transition name="lm-pop"><div v-if="tagEditAsset" class="lm-mask">
      <div class="lm-dialog wide">
        <h3>{{ $t('编辑标签 · {0}', [tagEditAsset.name]) }}</h3>
        <div class="tag-edit-list">
          <span v-for="(t,i) in tagDraft" :key="t.name" class="asset-tag big"
                :style="{background:t.color+'26',color:t.color,borderColor:t.color+'66'}">{{ t.name }}
            <button class="tag-x" :title="$t('移除标签')" @click="tagDraft.splice(i,1)"><v-icon size="13">mdi-close</v-icon></button></span>
          <span v-if="!tagDraft.length" class="muted">{{ $t('暂无标签，在下方添加') }}</span>
        </div>
        <div style="display:flex;gap:8px;align-items:center">
          <input v-model="newTagName" class="lm-input" :placeholder="$t('新标签名，如 生产 / 核心')" maxlength="16" @keyup.enter="addTagDraft">
          <button class="lm-btn" :disabled="!newTagName.trim()" @click="addTagDraft">{{ $t('添加') }}</button>
        </div>
        <div style="display:flex;gap:7px;align-items:center">
          <span class="muted" style="font-size:12px">{{ $t('颜色') }}</span>
          <button v-for="c in TAG_COLORS" :key="c" class="color-dot" :class="{on:newTagColor===c}"
                  :style="{background:c}" :title="c" @click="newTagColor=c"></button>
        </div>
        <div v-if="tagSuggestions.length" style="display:flex;gap:6px;flex-wrap:wrap;align-items:center">
          <span class="muted" style="font-size:12px">{{ $t('已有标签：') }}</span>
          <button v-for="t in tagSuggestions" :key="t.name" class="asset-tag big" style="cursor:pointer"
                  :style="{background:t.color+'26',color:t.color,borderColor:t.color+'66'}"
                  @click="tagDraft.push({name:t.name,color:t.color})">{{ t.name }}</button>
        </div>
        <div v-if="allTags.length" class="tag-global">
          <span class="muted" style="font-size:12px">{{ $t('全部标签（全局改名/删除）：') }}</span>
          <span v-for="t in allTags" :key="t.name" class="asset-tag big"
                :style="{background:t.color+'26',color:t.color,borderColor:t.color+'66'}">
            {{ t.name }} · {{ t.count }}
            <button class="tag-x" :title="$t('全局改名')" @click="renameTagGlobal(t)"><v-icon size="12">mdi-pencil-outline</v-icon></button>
            <button class="tag-x" :title="$t('全局删除')" @click="deleteTagGlobal(t)"><v-icon size="12">mdi-delete-outline</v-icon></button>
          </span>
        </div>
        <p v-if="tagErr" class="lm-err" role="alert">{{ tagErr }}</p>
        <div class="lm-actions">
          <button class="lm-btn" :disabled="tagSaving" @click="tagEditAsset=null">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="tagSaving" @click="saveTags">{{ tagSaving?$t('保存中…'):$t('保存标签') }}</button>
        </div>
      </div>
    </div></Transition>
    <Transition name="lm-pop"><div v-if="quickCmdFormOpen" class="lm-mask">
      <div class="lm-dialog">
        <h3>{{ quickCmdForm.id ? $t('编辑快捷命令') : $t('创建快捷命令') }}</h3>
        <label>{{ $t('名称') }}<input ref="quickNameInput" v-model="quickCmdForm.name" class="lm-input" :placeholder="$t('如：查看磁盘占用')"></label>
        <label>{{ $t('命令') }}<input v-model="quickCmdForm.command" class="lm-input" :placeholder="$t('如：df -h')" @keyup.enter="saveQuickCmd"></label>
        <p class="muted" style="font-size:12px">{{ $t('保存在本机浏览器存储；点击快捷命令复制到剪贴板，在终端粘贴执行。') }}</p>
        <div class="lm-actions">
          <button class="lm-btn" @click="quickCmdFormOpen=false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" :disabled="!quickCmdForm.name.trim()||!quickCmdForm.command.trim()" @click="saveQuickCmd">{{ $t('保存') }}</button>
        </div>
      </div>
    </div></Transition>
    <!-- 问题反馈（参考实现帮助子菜单：提交您的问题或建议 表单） -->
    <Transition name="lm-pop"><div v-if="feedbackOpen" class="lm-mask" @click.self="feedbackOpen=false">
      <div class="lm-dialog wide feedback-dialog">
        <h3 class="feedback-title">{{ $t('提交您的问题或建议') }}</h3>
        <p class="muted" style="font-size:12px;text-align:center">{{ $t('您在使用过程中遇到的任何问题，请务必告诉我们') }}</p>
        <label>{{ $t('联系邮箱(用于接收后续通知)*') }}<input v-model="feedbackEmail" class="lm-input" placeholder="you@example.com"></label>
        <label>{{ $t('问题内容*') }}<textarea v-model="feedbackText" class="lm-input" rows="6" :placeholder="$t('请描述问题或建议')"></textarea></label>
        <div class="feedback-contact"><span>{{ $t('官方客服微信') }}</span><span class="muted">{{ $t('官方邮箱: support@lmdesk.cn') }}</span></div>
        <div class="lm-actions">
          <button class="lm-btn" @click="feedbackOpen=false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" @click="submitFeedback">{{ $t('提交') }}</button>
        </div>
      </div>
    </div></Transition>
    <Transition name="lm-pop"><div v-if="confirmBox" class="lm-mask">
      <div class="lm-dialog">
        <h3>{{ confirmBox.title }}</h3>
        <p class="muted">{{ confirmBox.msg }}</p>
        <div class="lm-actions">
          <button class="lm-btn" @click="confirmBox=null">{{ $t('取消') }}</button>
          <button class="lm-btn" :class="{danger:!confirmBox.plain}" @click="confirmBox.ok();confirmBox=null">{{ $t('确定') }}</button>
        </div>
      </div>
    </div></Transition>
    <!-- 关闭窗口询问（关闭行为=每次询问时后端 emit close-behavior-ask） -->
    <Transition name="lm-pop"><div v-if="closeAskOpen" class="lm-mask">
      <div class="lm-dialog">
        <h3>{{ $t('关闭 LmDesk') }}</h3>
        <p class="muted">{{ $t('最小化到托盘或销毁窗口后，SSH 隧道、MCP 服务和连接健康巡检会继续在后台运行。销毁窗口更省内存，从托盘打开时页面会重新加载，后端连接不中断。') }}</p>
        <label v-if="closeAskTrayOk" class="close-ask-opt"><input v-model="closeAskChoice" type="radio" value="tray">{{ $t('最小化到托盘（后台常驻）') }}</label>
        <label v-if="closeAskTrayOk" class="close-ask-opt"><input v-model="closeAskChoice" type="radio" value="destroy">{{ $t('销毁窗口（后端常驻）') }}</label>
        <label class="close-ask-opt"><input v-model="closeAskChoice" type="radio" value="quit">{{ $t('彻底退出') }}</label>
        <label class="close-ask-opt"><input v-model="closeAskRemember" type="checkbox">{{ $t('记住选择（下次不再询问）') }}</label>
        <div class="lm-actions">
          <button class="lm-btn" @click="closeAskOpen=false">{{ $t('取消') }}</button>
          <button class="lm-btn primary" @click="confirmCloseAsk">{{ $t('确定') }}</button>
        </div>
      </div>
    </div></Transition>
    <!-- 健康状态悬停提示（样式复用 Tooltip 组件的 tooltip-element/body/arrow） -->
    <div v-if="healthTip" class="tooltip-element" :style="{left:healthTip.x+'px',top:healthTip.y+'px',transform:'translateY(-50%)'}">
      <div class="tooltip-body health-tip-body">{{ healthTip.text }}</div>
      <div class="tooltip-arrow right"></div>
    </div>
    <!-- MCP ssh_exec 审批（后端 emit mcp-approval-request） -->
    <Transition name="lm-pop"><div v-if="mcpApproval" class="lm-mask">
      <div class="lm-dialog">
        <h3>{{ mcpApproval.title }}</h3>
        <pre class="mono" style="white-space:pre-wrap;word-break:break-all">{{ mcpApproval.detail }}</pre>
        <p class="muted">{{ $t('120 秒内未确认将自动拒绝') }}</p>
        <div class="lm-actions">
          <button class="lm-btn" @click="decideMcpApproval(false)">{{ $t('拒绝') }}</button>
          <button class="lm-btn primary" @click="decideMcpApproval(true)">{{ $t('允许执行') }}</button>
        </div>
      </div>
    </div></Transition>
    <div v-if="toast" class="lm-toast">{{ toast }}
      <button v-if="toastAction" class="lm-toast-act" @click="runToastAction">{{ toastAction.label }}</button>
    </div>
  </div>
</template>
<script setup>
import { ref, reactive, computed, shallowRef, watch, nextTick } from 'vue'
import { assetGroups, typeIcon, typeColor } from './mock/data.js'
import { inTauriEnv, onEvent, invoke } from './api/tauri.js'
import LmDialog from './components/shared/LmDialog.vue'
import TransferPanel from './components/shared/TransferPanel.vue'
import SceneReturn from './components/shared/SceneReturn.vue'
import SafetyConfirmHost from './components/safety/SafetyConfirmHost.vue'
import LockScreen from './components/shared/LockScreen.vue'
import { transferPanelOpen } from './api/transfers.js'
import AssetConfigEditor from './components/shared/AssetConfigEditor.vue'
// 隧道/查询历史/同步弹窗懒加载，不进首屏包
import { defineAsyncComponent } from 'vue'
const TunnelManager = defineAsyncComponent(() => import('./components/shared/TunnelManager.vue'))
const QueryHistory = defineAsyncComponent(() => import('./components/shared/QueryHistory.vue'))
const SyncDialog = defineAsyncComponent(() => import('./components/shared/SyncDialog.vue'))
const LocalServiceScan = defineAsyncComponent(() => import('./components/shared/LocalServiceScan.vue'))
const MonitorPanel = defineAsyncComponent(() => import('./components/monitor/MonitorPanel.vue'))
const HomeFeed = defineAsyncComponent(() => import('./components/home/HomeFeed.vue'))
const SchedulePanel = defineAsyncComponent(() => import('./components/schedule/SchedulePanel.vue'))
const ScheduleView = defineAsyncComponent(() => import('./components/schedule/ScheduleView.vue'))
const SafetyBadge = defineAsyncComponent(() => import('./components/safety/SafetyBadge.vue'))
const RoadmapHub = defineAsyncComponent(() => import('./components/roadmap-hub/RoadmapHub.vue'))
import { assetEnvOf as envOf } from './components/safety/safety.js'
import { grantFor, requestGrant } from './api/write-guard.js'
import { useAppTheme } from './app-theme.js'
import { useAppAssets } from './app-assets.js'
import { useAppRail } from './app-rail.js'
import { useAppFilters } from './app-filters.js'
import { useAppTree } from './app-tree.js'
import { useAppTabs } from './app-tabs.js'
import { useAppMenus } from './app-menus.js'
import { useAppActions } from './app-actions.js'
import { useAppLifecycle } from './app-lifecycle.js'
import { withBuiltinLocalTerminal } from './builtin-assets.js'
import { settingBool, getAppSetting } from './api/app-settings.js'
import { setNotifyProhibited, notifyProhibited } from './api/system-notify.js'
import { hashHome, hashSchedule, setAppHash } from './app-route.js'
import { claimOf, releaseClaim } from './api/cli-claim.js'
import { friendlyError } from './utils/errors.js'
import { t as $t } from './locales/index.js'
import { healthRecord, checkAssetHealth } from './api/health.js'
import { installIntentRouter } from './app-intent-router.js'
import { monitorState, syncSources } from './api/monitor-store.js'

// 核心共享状态（各 composable 以依赖注入方式共用同一批 ref；
// 后置定义的函数以懒包装传入，避免 const 解构的 TDZ）
const searching = ref(false); const keyword = ref('')
const searchInput = ref(null)
watch(searching,v=>{ if(v) nextTick(()=>searchInput.value?.focus()) })
// 关闭搜索必须清关键词，否则搜索框没了列表还被筛选，看起来像按钮死了
function toggleSearch(){ searching.value=!searching.value; if(!searching.value) keyword.value='' }
// 顶栏一键禁止/恢复系统通知（时长按设置页「禁止时长」）
function toggleNotifyProhibit(){
  const on = !notifyProhibited()
  setNotifyProhibited(on)
  showToast(on ? $t('已禁止系统通知，只进应用内提示') : $t('系统通知已恢复'))
}
// 快捷命令面板里点连接列表工具：先切回连接列表再执行，不做死按钮
function assetTool(fn){ if(panelMode.value==='quick') panelMode.value='assets'; fn() }
const showEmptyGroups = ref(false); const navMode = ref(false)
const collapsed = reactive({})
const realGroups = ref(null)
const mockGroups = ref(JSON.parse(JSON.stringify(assetGroups)).map(g=>({...g,assets:g.assets.map(a=>({favorite:false,tags:[],...a,group:g.name}))})))
const emptyGroups = ref(JSON.parse(localStorage.getItem('lmdesk-empty-groups')||'[]'))
/* 空分组入连接库（审计四-32）：启动后从后端读并合并 localStorage 存量迁移 */
async function syncEmptyGroups(){
  if(!inTauriEnv()) return
  try{
    const { invoke } = await import('./api/tauri.js')
    const remote = await invoke('empty_groups_get')
    const merged = [...new Set([...(Array.isArray(remote)?remote:[]), ...emptyGroups.value])]
    emptyGroups.value = merged
    await invoke('empty_groups_set', { groups: merged })
    localStorage.removeItem('lmdesk-empty-groups')
  }catch{ /* 连接库未解锁时保留本地存量，解锁后下次启动再迁移 */ }
}
const groups = computed(()=>{
  // 桌面端恒注入内置本地终端（真 PTY、不可删；未解锁/连接库为空时也在）
  const base = inTauriEnv() ? withBuiltinLocalTerminal(realGroups.value || []) : mockGroups.value
  const extra = emptyGroups.value.filter(n=>!base.some(g=>g.name===n)).map(name=>({name,assets:[]}))
  return extra.length ? [...base,...extra] : base
})
const tabs = ref([]); const activeTab = ref(null)
async function releaseClaimUi(id){ try{ await releaseClaim(id); showToast($t('已释放 CLI 认领')) }catch(e){ showToast($t('释放失败：')+friendlyError(e)) } }
const menu = ref(null); const submenu = ref(null)
const dialogComp = shallowRef(null); const searchComp = shallowRef(null); const historyComp = shallowRef(null)

const { dark, isMac, applyThemeSetting, toggleTheme, loadAppearanceSettings, toast, toastAction, showToast, runToastAction,
  confirmBox, closeAskOpen, closeAskChoice, closeAskTrayOk, closeAskRemember, confirmCloseAsk } = useAppTheme()
// 窗口控件按运行环境：Web 无；Mac 桌面仅置顶（Overlay 红绿灯）；Win/Linux 桌面完整按钮
const isDesktop = inTauriEnv()
const isMacDesktop = isDesktop && isMac
const showPinBtn = isDesktop
const showWinControls = isDesktop && !isMac
const { kindType, assetsLoading, loadRealAssets, unlockOpen, masterPassword, unlockErr, unlockBusy,
  vaultExists, doUnlock, resetVault, typeKind, editorState, sshAssetOptions, openAssetForm, saveFromEditor, deleteAsset } =
  useAppAssets({ groups, tabs, activeTab, realGroups, mockGroups, keyword, showToast,
    loadAppearanceSettings, restoreTabs: (...a) => restoreTabs(...a) })
const scheduleOpen = ref(location.hash.startsWith('#/schedule'))
const scheduleTaskId = ref(null)
const scheduleDraft = ref(null)
function openSchedule(taskId, draft){
  activeTab.value=null; feedOpen.value=false; scheduleOpen.value=true
  scheduleTaskId.value = null
  scheduleDraft.value = null
  requestAnimationFrame(()=>{
    scheduleTaskId.value = taskId || null
    scheduleDraft.value = draft || null
  })
  panelMode.value='schedule'; showAssets.value=true; railActive.value='schedule'
  setAppHash(hashSchedule(taskId))
}
function lockNow(){ dispatchEvent(new CustomEvent('lmdesk:lock')) }
const { rail, railActive, railTitle, showAssets, panelMode, category, dbKindTypes, consoleTypes,
  openAiPanel, railClick, railOn, dbTrees, assetTreeExpandable, breadcrumb, sshTab, sshAction, onDbState, dbNav,
  assetMore, toggleAssetExpand, onAssetRowClick, clearAssetTree, toggleDbExpand, toggleCatExpand, openDbMenu, openCatMenu, openTnodeMenu, listTabClick } =
  useAppRail({ activeTab, tabs, groups, menu, submenu,
    openAsset: (...a) => openAsset(...a), openAssetMenu: (...a) => openAssetMenu(...a),
    onSchedule: () => openSchedule() })
if(scheduleOpen.value){ panelMode.value='schedule'; railActive.value='schedule' }
const { anyCollapsed, onlyFavorite, activeTag, envFilter, cycleSort, density,
  toggleDensity, healthFilter, healthFilters, healthCounts, healthLabel, healthTip,
  checkAllAssets, checkOneAsset, envFilters, allTags, allFlatAssets, filteredGroups, tunnelOpen,
  queryHistoryOpen, syncAsset, scanOpen, onScanImported, toggleFavorite, tagEditAsset, tagDraft,
  newTagName, newTagColor, tagErr, tagSaving, tagSuggestions, openTagEditor, addTagDraft,
  saveTags, onHistoryFill, renameTagGlobal, deleteTagGlobal } =
  useAppFilters({ groups, category, dbKindTypes, consoleTypes, keyword, collapsed, showEmptyGroups,
    emptyGroups, typeKind, showToast, loadRealAssets, openAsset: (...a) => openAsset(...a) })
const { treeEl, treeTotalH, visibleRows, treeOffsetY, onTreeScroll, rowTitle, prefetchView,
  toggleAllGroups, flatRows, pinTreeObj } =
  useAppTree({ density, filteredGroups, navMode, collapsed, dbTrees, healthTip, healthLabel,
    keyword, realGroups, loadRealAssets, groups })
const { quickCmds, filteredQuickCmds, quickCmdFormOpen, quickCmdForm, quickNameInput,
  openQuickCmdForm, saveQuickCmd, copyQuickCmd, openQuickCmdMenu, openAsset, activateTab,
  middleCloseTab, closeTab, restoreTabs, activeView } =
  useAppTabs({ keyword, menu, submenu, panelMode, showAssets, railActive, showToast,
    tabs, activeTab, groups, clearAssetTree })
// 资源监控：面板点数据源 -> 伪连接标签页；hash #/monitor/<sourceId>/<tab>
function openMonitor(source, tab = 'overview'){
  if (!source) return
  panelMode.value = 'monitor'
  showAssets.value = true
  railActive.value = 'monitor'
  openAsset({ id: 'monitor:' + source.id, name: source.name + ' · ' + $t('监控'), type: '资源监控',
    host: source.host || '', monitorSource: source }, { monitorTab: tab || 'overview' })
}
const { bindingsVersion, shortcuts, menuHotkey, closeMenus, clipboard, openAssetMenu, copyAsset,
  pasteClipboard, locateCurrent, checkUpdate, pinned, togglePin, restorePin, openTopMenu, feedbackOpen,
  feedbackEmail, feedbackText, submitFeedback, cleanInvalidData, newWindow, openThemeMenu,
  openQuickAddMenu, openRecentViews,
  transferActive, winControl, noIconSub, submenuIcon, openSubmenu, openCreateMenu } =
  useAppMenus({ menu, submenu, showToast, confirmBox, activeTab, tabs, flatRows, treeEl,
    collapsed, keyword, loadRealAssets, mockGroups, typeKind, navMode, category,
    onlyFavorite, activeTag, envFilter, healthFilter })
const { dirDialogOpen, dirName, dirNameInput, createDirectory, quickPickOpen, quickPickKw,
  quickPickSel, quickPickList, toggleQuickPick, confirmQuickPick, batchDialog, batchText,
  batchErr, batchBusy, doBatchCreate, menuClick, submenuClick, onDialogClose, onSearchSelect,
  openDialog, onHistorySelect, installHotkeys, uninstallHotkeys } =
  useAppActions({ groups, emptyGroups, showEmptyGroups, showToast, openAsset, keyword, loadRealAssets, mockGroups,
    kindType, menu, closeMenus, searching, showAssets, panelMode, openCreateMenu,
    openAiPanel, applyThemeSetting, activeTab, tabs, tunnelOpen, queryHistoryOpen, syncAsset,
    scanOpen, allFlatAssets, confirmBox, deleteAsset, clipboard, copyAsset, pasteClipboard,
    checkOneAsset, checkAllAssets, toggleFavorite, openTagEditor, openQuickCmdForm, copyQuickCmd,
    quickCmds, openAssetForm, typeKind, healthFilter, envFilters, envFilter, allTags, activeTag,
    onlyFavorite, toggleDensity, cycleSort, unlockOpen, dialogComp, searchComp, historyComp,
    rail, railClick, closeTab, bindingsVersion, dbNav, newWindow, winControl, checkUpdate,
    feedbackOpen, cleanInvalidData, togglePin })
// 路线图枢纽（任务/审计/诊断/告警/空间/巡检/AI）与生产临时授权
const hubOpen = ref(false); const hubTab = ref('tasks')
// MCP 审批弹窗 + 自动恢复失败告警
const mcpApproval = ref(null)
async function decideMcpApproval(ok){
  const cur = mcpApproval.value; mcpApproval.value = null
  if(cur) { try{ await invoke('ai_tool_approve', { approvalId: cur.approval_id, approved: ok }) }catch{} }
}
if(inTauriEnv()){
  onEvent('mcp-approval-request', (payload)=>{ mcpApproval.value = payload }).catch(()=>{})
  onEvent('mcp-auto-start-failed', (msg)=>{ showToast(String(msg || $t('MCP 自动恢复失败'))) }).catch(()=>{})
}
function toggleHub(){ hubOpen.value = !hubOpen.value }
function openHub(tab){ hubTab.value = tab || 'tasks'; hubOpen.value = true }
const grantTick = ref(0)
const activeGrant = computed(()=>{ void grantTick.value
  return activeTab.value ? grantFor(activeTab.value.assetId) : null })
async function onRequestGrant(){
  if(!activeTab.value) return
  try{ const g = await requestGrant(activeTab.value.asset)
    if(g){ grantTick.value++; showToast($t('临时写入授权已生效，到期自动回收')) } }
  catch(e){ showToast(String(e?.message || e)) }
}
// 智能动态首页：无激活标签时按设置/路由显示；动作直达连接/监控/枢纽
const feedOpen = ref(getAppSetting('general/基本/启动打开') !== 'list')
function openFeed(){ activeTab.value=null; feedOpen.value=true; scheduleOpen.value=false; railActive.value='home'; setAppHash(hashHome()) }
async function onFeedOpen(it){
  const a = it?.action || {}
  if(a.kind==='conn' && a.target){
    const asset = groups.value.flatMap(g=>g.assets).find(x=>String(x.id)===String(a.target))
    if(asset){ openAsset(asset,true); return }
    showToast($t('连接不存在或连接库未解锁')); return
  }
  if(a.kind==='monitor'){
    // 远程源按 id 在监控源清单里解析（ssh:/docker:），不当本机；
    // 源已不存在如实提示，不打开错误的主机监控。
    syncSources(allFlatAssets.value)
    const src = monitorState.sources.find(s=>s.id===(a.target||'local'))
    if(!src){ showToast($t('监控数据源不存在（连接可能已删除）')); return }
    openMonitor(src, a.tab||'overview'); return
  }
  if(a.kind==='hub'){ openHub(a.target||'tasks'); return }
  if(a.kind==='setting'){
    // 设置深链：直达对应设置页/行（安静时段、模型配置等）
    const { dispatchSceneIntent } = await import('./app-intent.js')
    const { settingIntent, settingTargetForFeedItem } =
      await import('./scene-actions2.js')
    dispatchSceneIntent(settingIntent(settingTargetForFeedItem(it)))
    return }
  feedOpen.value=false; setAppHash('#/list')
}
// 一键处理：安全动作直接执行；危险动作（重试任务）走统一确认弹窗
async function onFeedQuick(it, done){
  const q = it?.quick || {}
  try{
    if(q.kind==='recheck'){
      const asset = groups.value.flatMap(g=>g.assets).find(x=>String(x.id)===String(q.payload || it.asset_id))
      if(!asset){ showToast($t('连接不存在或连接库未解锁')); return }
      const rec = await checkAssetHealth(asset)
      showToast(rec?.status==='online'
        ? $t('「{0}」已恢复在线（{1}ms）', [asset.name, rec.latency_ms ?? '-'])
        : $t('「{0}」仍连不上：{1}', [asset.name, rec?.error || $t('检测失败')]))
      return
    }
    if(q.kind==='disk-scan'){
      // 磁盘分析页挂载即自动扫描，直达即一键扫描；payload 是源 id，
      // 远程源解析不到不回退本机（避免扫错机器）。
      syncSources(allFlatAssets.value)
      const src = monitorState.sources.find(s=>s.id===(q.payload||'local'))
      if(!src){ showToast($t('监控数据源不存在（连接可能已删除）')); return }
      openMonitor(src, 'disk')
      return
    }
    if(q.kind==='retry-task'){
      // 只重试失败目标：先定位最近失败运行，识别不了不整任务重跑
      const { scheduleRuns, scheduleRetryFailed } = await import('./api/schedule.js')
      const runs = await scheduleRuns(q.payload, 4).catch(() => [])
      const run = runs.find(x => ['failed','timeout','partial'].includes(x.status))
      if(!run){ showToast($t('没找到可重试的失败运行，请到运行中心核对')); return }
      await new Promise(resolve=>{
        confirmBox.value = { title:$t('重试失败目标'), plain:false,
          msg:$t('只重试这次运行的失败目标，已成功的目标不重跑。写操作可能重复生效，结果未知的请先核对'),
          ok: async()=>{ try{ await scheduleRetryFailed(run.id); showToast($t('已提交重试失败目标')) }
                         catch(e){ showToast(String(e?.message || e)) } resolve() } }
        const iv=setInterval(()=>{ if(!confirmBox.value){ clearInterval(iv); resolve() } },300)
      })
      return
    }
    onFeedOpen(it)
  } finally { done && done() }
}
// 场景意图路由器（阶段 0）：装配见 app-intent-router.js
installIntentRouter({ groups, allFlatAssets, activeTab, feedOpen,
  scheduleOpen, showToast, openAsset, openMonitor, openSchedule,
  openAiPanel, tunnelOpen, transferPanelOpen, openAssetForm })
const { route, aiPanelComp, routeComponent } =
  useAppLifecycle({ openAiPanel, loadRealAssets, restoreTabs, groups, panelMode, showAssets, confirmBox, allFlatAssets,
    closeMenus, openDialog, showToast, tabs, activeTab, closeAskTrayOk, closeAskChoice,
    closeAskRemember, closeAskOpen, installHotkeys, uninstallHotkeys, onDbState, openAsset,
    loadAppearanceSettings, openMonitor, railActive, restorePin, syncEmptyGroups, feedOpen,
    openSchedule, closeSchedule: () => { scheduleOpen.value=false } })
</script>
<style scoped>
.app{height:100%;display:flex;flex-direction:column}
.topbar{height:40px;flex:none;display:flex;align-items:center;justify-content:space-between;padding:0 0 0 10px}
/* Mac 红绿灯对齐：trafficLightPosition.y=20 即红绿灯中心距顶 20px，与 40px 顶栏中心线重合，
   logo/标题 align-items:center 同线；红绿灯组视觉右缘约 65px（x=12+组宽 52+框内缩 1），
   padding-left 78 留 13px 间距，与红绿灯左侧 13px 内缩对称 */
.app.mac .topbar{padding-left:78px}
.logo{display:flex;align-items:center;gap:6px;font-weight:700;font-size:14px;height:20px}
.logo-mark{width:18px;height:18px;border-radius:4px;object-fit:cover;flex:none;display:block}
.top-actions{display:flex;align-items:center;gap:0}
.transfer-pill{width:59px;height:22px;padding:0;border:1px solid var(--border);border-radius:4px;background:transparent;color:var(--text-2);display:inline-flex;align-items:center;justify-content:center;margin-right:8px}
.transfer-pill:hover{background:var(--hover);position:relative}
.transfer-badge{position:absolute;top:-5px;right:-5px;min-width:15px;height:15px;padding:0 4px;border-radius:8px;background:var(--primary,#3671e8);color:#fff;font-size:10px;line-height:15px;text-align:center}
.ext-btn{width:34px;height:22px;padding:0 8px;border-radius:4px;display:inline-flex;align-items:center;justify-content:center;color:var(--text-2)}
.ext-btn.hub-btn{margin-right:8px}
.ext-btn:hover{background:var(--hover)}
.ext-btn.on{background:var(--active);color:var(--text)}
.win-btn{width:40px;height:39px;display:inline-flex;align-items:center;justify-content:center;color:var(--text-2)}
.win-btn:hover{background:var(--hover)}
.win-btn.close:hover{background:#E81123;color:#fff}
.main{flex:1;min-height:0;display:flex;gap:0;padding:0 6px 10px 0}
.rail{width:40px;flex:none;display:flex;flex-direction:column;align-items:center;padding:4px 0 4px;gap:8px}
.rail-btn:nth-child(3){margin-top:9px}
.rail-btn{width:32px;height:32px;border-radius:8px;flex:none;display:flex;align-items:center;justify-content:center;color:var(--muted)}
.rail-btn:hover{background:var(--hover);color:var(--text)}
.rail-btn.on{background:var(--active);color:var(--text)}
.rail-spacer{flex:1}
.crumbs{display:flex;align-items:center;gap:5px;margin-left:16px;font-size:12px;color:var(--text-2);white-space:nowrap;overflow:hidden}
.crumb{display:inline-flex;align-items:center;gap:4px}.crumb-sep{opacity:.6}
.top-spacer{flex:1}
.asset-panel.ai-panel{width:551px;background:var(--bg);border-color:transparent}
.asset-panel.monitor-panel{width:292px}
.asset-panel{width:247px;flex:none;display:flex;flex-direction:column;overflow:hidden;background:var(--asset-bg);margin-right:5px;padding:4px 2px}
.asset-head{display:flex;align-items:center;height:32px;flex:none;padding:0 5px 0 2px}
.asset-title{font-weight:700;font-size:13px;line-height:20px;height:20px;white-space:nowrap;margin-right:auto;padding-left:6px;color:var(--text)}
.asset-tools{display:flex}
.tool-btn{width:28px;height:28px;border-radius:50%;display:inline-flex;align-items:center;justify-content:center;color:var(--text-2)}
.tool-btn:hover{background:var(--hover)}
.tool-btn.on{background:var(--active);color:var(--text)}
.tool-btn:disabled{opacity:.35;cursor:default;background:transparent}
.asset-search{display:flex;align-items:center;gap:4px;height:24px;margin:0 10px;padding:0 6px;border:1px solid var(--input-border);border-radius:4px;background:var(--input-light-bg);color:var(--muted)}
.asset-search:focus-within{box-shadow:inset 0 0 0 2px var(--input-focus)}
.asset-search input{flex:1;min-width:0;border:none;outline:none;background:transparent;font-size:12px;color:var(--text);padding:0 2px}
.asset-filter{display:flex;gap:6px;padding:6px 8px 2px;overflow-x:auto;scrollbar-width:none}
.asset-filter::-webkit-scrollbar{display:none}
.filter-chip{display:inline-flex;align-items:center;gap:5px;flex:none;padding:3px 9px;border-radius:12px;
  border:1px solid var(--border-soft);background:var(--surface-2);color:var(--muted);font-size:11.5px}
.filter-chip:hover{color:var(--text)}
.filter-chip.on{border-color:var(--primary);color:var(--primary);background:var(--primary-soft)}
.tag-dot{width:8px;height:8px;border-radius:50%;flex:none}
/* 健康状态指示点：配色复用主题变量（success/danger/warning），未知为弱化灰 */
.health-dot{width:8px;height:8px;border-radius:50%;flex:none;background:var(--muted);opacity:.4}
.health-dot.online{background:var(--success);opacity:1}
.health-dot.offline{background:var(--danger);opacity:1}
.health-dot.checking{background:var(--warning);opacity:1;animation:health-blink .9s ease-in-out infinite}
@keyframes health-blink{0%,100%{opacity:1}50%{opacity:.25}}
.asset-row .health-dot{cursor:default}
/* 悬停提示：与 Tooltip 组件同款样式（tooltip-element/body/arrow） */
.health-tip-body{white-space:pre-line}
.lm-icon-btn:disabled{opacity:.55;cursor:not-allowed}
.asset-tag{display:inline-flex;align-items:center;gap:4px;flex:none;padding:0 6px;border-radius:8px;
  border:1px solid;font-size:10.5px;line-height:16px;max-width:76px;overflow:hidden;text-overflow:ellipsis;white-space:nowrap}
.asset-tag.big{padding:2px 9px;font-size:12px;line-height:20px;max-width:none}
.tag-x{display:inline-flex;padding:0;color:inherit}
.fav-btn{display:inline-flex;padding:2px;border-radius:4px;color:var(--muted);opacity:0;flex:none;pointer-events:none}
.asset-row:hover .fav-btn{opacity:1;pointer-events:auto}
.obj-row:hover .obj-pin,.obj-row.pinned .obj-pin{opacity:1;pointer-events:auto}
.fav-btn:hover{background:var(--hover)}
.fav-btn.on{opacity:1;color:var(--primary);pointer-events:auto}
.tag-edit-list{display:flex;gap:7px;flex-wrap:wrap;min-height:26px;align-items:center}
.color-dot{width:20px;height:20px;border-radius:50%;border:2px solid transparent;padding:0}
.color-dot.on{border-color:var(--text);transform:scale(1.12)}
.asset-tree{flex:1;overflow:auto;padding:0 0 10px;scrollbar-width:none}
.asset-tree::-webkit-scrollbar{display:none;width:0;height:0}
.group-row{display:flex;align-items:center;gap:4px;height:30px;padding:0 5px 0 8px;cursor:pointer;font-size:12px;color:var(--text);transition:background-color .2s var(--ease)}
.group-row:hover{background:var(--hover)}
.group-row .count{margin-left:auto;font-size:11.5px}
.asset-row{display:flex;align-items:center;gap:5px;height:30px;padding:0 5px 0 28px;cursor:pointer;font-size:12px;color:var(--text);transition:background-color .2s var(--ease)}
.asset-row:hover{background:var(--hover)}
.asset-row.on{background:var(--tree-selected)}
.asset-name{flex:1;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.asset-name.bold{font-weight:700;color:var(--text)}
/* 仅有展开箭头时收紧左边距；SSH 等无箭头连接勿因 expanded 状态左移 */
.asset-row.has-chev{padding-left:8px}
.asset-chev{flex:none;margin-right:-2px}
.db-more{opacity:1;pointer-events:auto}
.fav-btn:focus-visible{opacity:1;pointer-events:auto;outline:1px solid var(--primary)}
.db-row,.cat-row{display:flex;align-items:center;gap:5px;height:30px;cursor:pointer;font-size:12px;color:var(--text);transition:background-color .2s var(--ease)}
.db-row{padding:0 5px 0 38px}.cat-row{padding:0 8px 0 48px}
.db-row:hover,.cat-row:hover{background:var(--hover)}
.db-row.on{background:var(--tree-selected);font-weight:600}
.db-row.on.catcur{background:transparent}
.cat-row.on{background:var(--tree-selected)}
.obj-row{display:flex;align-items:center;gap:5px;height:30px;padding:0 4px 0 64px;cursor:pointer;font-size:12px;color:var(--text);transition:background-color .2s var(--ease)}
.obj-row:hover{background:var(--hover)}
.obj-row.on{background:var(--tree-selected)}
.obj-row .obj-pin{margin-left:auto}
.cat-cnt{flex:none;min-width:18px;height:16px;padding:0 4px;border-radius:4px;background:var(--surface-2);color:var(--muted);font-size:11px;display:inline-flex;align-items:center;justify-content:center}
.cat-cnt.on{background:var(--primary);color:#fff}
.tnode-row{display:flex;align-items:center;gap:5px;height:30px;padding-right:8px;cursor:pointer;font-size:12px;color:var(--text);transition:background-color .2s var(--ease)}
.tnode-row:hover{background:var(--hover)}
.tnode-row.on{background:var(--tree-selected)}
.tnode-sp{width:15px;flex:none}
.tnode-dot{width:7px;height:7px;border-radius:50%;flex:none}
.ping{font-size:11px}
.env-chip{flex:none;padding:0 6px;border-radius:8px;background:rgba(214,69,69,.14);color:var(--danger,#d64545);font-size:10.5px;line-height:16px;font-weight:600}
.asset-empty{text-align:center;color:var(--text-2);padding:380px 16px 24px;line-height:1.7;font-size:12px}
.quick-row{padding-left:28px}
.asset-state{display:flex;flex-direction:column;align-items:center;gap:10px;padding:56px 16px;color:var(--muted);font-size:12.5px}
.spinner{width:22px;height:22px;border-radius:50%;border:3px solid var(--border-soft);border-top-color:var(--primary);animation:lm-spin .8s linear infinite}
@keyframes lm-spin{to{transform:rotate(360deg)}}
.lm-input.invalid{border-color:var(--danger)}
.lm-input.invalid:focus{border-color:var(--danger);box-shadow:inset 0 0 0 2px var(--danger)}
.field-err{color:var(--danger);font-size:12px;line-height:25px}
.lm-btn:disabled{opacity:.55;cursor:not-allowed}
.content{flex:1;min-width:0;display:flex;flex-direction:column;overflow:hidden;background:var(--tab-bg)}
.content.plain{background:transparent;border:none;border-radius:0}
.tabs-bar{display:flex;align-items:stretch;gap:4px;height:32px;flex:none;padding:0;border-bottom:1px solid var(--border-soft);overflow-x:auto;scrollbar-width:none}
.tab{display:inline-flex;align-items:center;gap:3px;padding:0 10px 0 8px;font-size:12px;color:var(--text-2);border-right:1px solid var(--border-soft);border-bottom:2px solid transparent;white-space:nowrap;min-width:0;transition:background-color .2s var(--ease),color .2s linear}
.tabs-bar .tab:first-child{width:82px;justify-content:flex-start;padding:0 6px 0 13px;gap:2px}
.tab-chev{display:inline-flex;align-items:center;width:22px;height:20px;justify-content:center;margin-left:2px;border-radius:4px}
.tab-chev:hover{background:var(--hover)}
.tab:hover{background:var(--tab-active)}
.tab.on{background:var(--tab-selected);color:var(--text);border-bottom-color:var(--thick-border)}
.tab > .v-icon{flex:none}
.tab-title{min-width:0;overflow:hidden;text-overflow:ellipsis}
.tab-close{display:inline-flex;flex:none;align-items:center;justify-content:center;border-radius:4px;padding:1px;margin-left:3px;color:var(--text-2)}
.tab-close:hover{background:var(--hover);color:var(--text)}
.tab.on .tab-close{color:var(--text)}
.content-body{flex:1;min-height:0;overflow:hidden}
.home-empty{height:100%;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:31px}
.shortcuts{display:flex;flex-direction:column}
.sc-row{display:flex;align-items:center;height:35px;width:400px}
.sc-label{width:200px;flex:none;text-align:right;padding-right:10px;color:#8E8E8E;font-size:14px;line-height:35px}
.sc-keys{display:flex;gap:4px;margin-left:11px}
.sc-keys kbd.key{min-width:20px;height:20px;padding:0 4px;font-size:12px;color:var(--text-2)}
.placeholder{padding:40px;text-align:center;color:var(--muted)}
.lm-mask{position:fixed;inset:0;background:rgba(0,0,0,.32);display:flex;align-items:center;justify-content:center;z-index:200}
.lm-dialog{background:var(--surface);color:var(--text);border-radius:6px;box-shadow:var(--shadow);padding:16px;width:340px;max-width:calc(100vw - 48px);max-height:calc(100vh - 48px);overflow:auto;display:flex;flex-direction:column;gap:12px}
.lm-dialog h3{font-size:15px;font-weight:600}
.lm-dialog.wide{width:420px}
html[data-theme="dark"] .lm-mask{background:rgba(0,0,0,.18)}
.lm-dialog label{display:flex;flex-direction:column;gap:6px;font-size:12px;color:var(--text-2)}
.feedback-dialog{width:640px}
.feedback-title{text-align:center;font-size:20px}
.feedback-contact{display:flex;flex-direction:column;align-items:center;gap:4px;font-size:12px}
.lm-actions{display:flex;align-items:center;gap:8px;justify-content:flex-end;min-height:36px;padding-top:4px}
.close-ask-opt{flex-direction:row !important;align-items:center;gap:7px !important;cursor:pointer;font-size:13px}
.lm-err{color:var(--danger);font-size:12px;white-space:pre-wrap}
.lm-btn.danger{background:var(--danger);color:#fff;border-color:var(--danger)}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65}
.lm-toast{position:fixed;left:50%;bottom:28px;transform:translateX(-50%);background:var(--text);color:var(--bg);
  padding:8px 16px;border-radius:6px;font-size:13px;z-index:300;box-shadow:var(--shadow);max-width:80vw;
  display:flex;align-items:center;gap:12px}
.lm-toast-act{color:inherit;font-weight:700;text-decoration:underline;white-space:nowrap}

.dir-dialog{width:350px}
.batch-text{width:100%;resize:vertical;font-family:var(--mono);font-size:12px;line-height:1.7;padding:8px 10px;box-sizing:border-box}
/* 添加快捷连接选择器（参考实现 400x500 左下浮层） */
.quick-pick{position:fixed;left:36px;bottom:14px;width:400px;max-width:calc(100vw - 72px);height:500px;max-height:calc(100vh - 90px);
  background:var(--surface-2);border-radius:6px;box-shadow:var(--shadow);z-index:210;display:flex;flex-direction:column;padding:14px 16px 8px}
.qp-head{font-size:15px;font-weight:600;padding-bottom:10px}
.qp-card{flex:1;min-height:0;background:var(--surface);border-radius:6px;padding:12px;display:flex;flex-direction:column}
.qp-search{display:flex;align-items:center;gap:6px;height:32px;padding:0 10px;background:var(--input-light-bg);border-radius:4px;color:var(--muted)}
.qp-search input{flex:1;min-width:0;border:none;outline:none;background:transparent;font-size:12.5px;color:var(--text)}
.qp-list{flex:1;min-height:0;overflow:auto;margin-top:8px}
.qp-item{display:flex;align-items:center;gap:8px;height:36px;padding:0 8px;border-radius:4px;cursor:pointer;font-size:12.5px}
.qp-item:hover{background:var(--hover)}
.qp-item.on{background:var(--primary-soft)}
.qp-name{white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.qp-host{color:var(--muted);font-size:11.5px;white-space:nowrap}
.qp-empty{text-align:center;color:var(--muted);padding:40px 0;font-size:12px}
.qp-foot{display:flex;align-items:center;justify-content:space-between;min-height:40px;font-size:12px;color:var(--muted)}
.qp-ok{color:var(--primary);font-size:12.5px;padding:6px 4px;background:none;border:none;cursor:pointer}
.qp-ok:disabled{opacity:.4;cursor:not-allowed}
.top-actions.close-left .win-btn.close{order:-1}
.tabs-bar.multiline{flex-wrap:wrap;height:auto;min-height:32px;overflow-x:visible}
/* 缩略时只裁标题，关闭钮始终可见 */
.tabs-bar.shrink .tab{max-width:180px;overflow:hidden}
.tabs-bar.shrink .tab-title{flex:1 1 auto}
.tab.flash{animation:lm-tab-flash 1s ease-in-out infinite alternate}
@keyframes lm-tab-flash{from{background:transparent}to{background:var(--primary-soft)}}
:root[data-tab-style="square"] .tab{border-radius:0!important}
:root[data-tab-style="round"] .tab{border-radius:6px 6px 0 0}
:root[data-tab-style="underline"] .tab.on{border-bottom:2px solid var(--primary)}
.tag-global{display:flex;gap:6px;flex-wrap:wrap;align-items:center;border-top:1px solid var(--border-soft);padding-top:10px}
.claim-banner{display:flex;align-items:center;gap:8px;padding:6px 12px;background:color-mix(in srgb,var(--primary) 12%,transparent);border-bottom:1px solid var(--border);font-size:12.5px}
.claim-banner .lm-btn{margin-left:auto}
.content-body.claim-readonly{pointer-events:none;user-select:text}
/* 窗口自适应（最小 960x600）：窄窗收缩侧边栏、面包屑省略，内容区优先 */
@media (max-width:1100px){
  .asset-panel{width:208px}
  .asset-panel.monitor-panel{width:236px}
  .asset-panel.ai-panel{width:min(551px,46vw)}
  .crumbs{max-width:38vw}
  .crumb{min-width:0;overflow:hidden;text-overflow:ellipsis}
  .asset-title{overflow:hidden;text-overflow:ellipsis;min-width:0}
  .tool-btn{width:24px;height:24px}
}
@media (max-width:1000px){
  .transfer-pill{display:none}
}
</style>
