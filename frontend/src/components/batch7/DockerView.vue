<template>
  <div class="docker-view">
    <div v-if="errMsg" class="err-bar">{{ errMsg }}
      <ConnFailureNextSteps :asset="props.asset" :error="errMsg" /></div>

    <DockerAdvancedPanel v-if="showAdvanced" :asset="asset" />
    <!-- 分类列表 -->
    <template v-else-if="mode === 'list'">
      <div class="toolbar">
        <button class="tb-btn teal" @click="refreshAll"><v-icon size="15">mdi-table-refresh</v-icon>{{ $t('刷新') }}</button>
        <button class="tb-btn" @click="showAdvanced=!showAdvanced"><v-icon size="15">mdi-cog-outline</v-icon>{{ $t('高级管理') }}</button>
        <template v-if="tab === 'containers'">
          <button class="tb-btn blue" @click="pullOpen = true"><v-icon size="15">mdi-download-box-outline</v-icon>{{ $t('拉取镜像') }}</button>
        </template>
        <template v-else-if="tab === 'images'">
          <button class="tb-btn green" :disabled="!selectedImage" @click="selectedImage && openPush(selectedImage)"><v-icon size="15">mdi-upload-box-outline</v-icon>{{ $t('推送镜像') }}</button>
          <button class="tb-btn blue" @click="pullOpen = true"><v-icon size="15">mdi-download-box-outline</v-icon>{{ $t('拉取镜像') }}</button>
          <button class="tb-btn red" @click="pruneOpen = true"><v-icon size="15">mdi-close-circle-outline</v-icon>{{ $t('清除未使用') }}</button>
        </template>
        <span v-if="selectedCount" class="tb-chip">{{ $t('已选择 {0} 个项目', [selectedCount]) }}</span>
        <span v-if="notice" class="tb-chip ok">{{ notice }}</span>
        <span class="spacer"></span>
        <input v-model="filter" class="lm-input filter-input" :placeholder="filterPlaceholder">
      </div>

      <div class="grid-wrap cg-host" @contextmenu.prevent="openMenu($event, tab, null)">
        <CanvasGrid :key="tab" :columns="dockerGridCols" :rows="dockerGridRows" :row-height="38" :header-height="34"
          :cell-pad="8" fit-width sort-icon-mode="always" :sort-key="sortKey || undefined" :sort-dir="sortDir"
          :selected-indexes="dockerSelIdx"
          @sort="({key}) => sortBy(key)"
          @row-click="onDockerRowClick" @row-dblclick="onDockerRowDblClick"
          @row-contextmenu="(r, i, e) => openMenu(e, tab, r)" />
      </div>
    </template>

    <!-- 容器详情 -->
    <div v-else-if="mode === 'detail' && selected" class="detail-page">
      <div class="detail-head">
        <div>
          <div class="detail-name">{{ selected.name }}</div>
          <div class="muted mono detail-id"><v-icon size="13">mdi-content-copy</v-icon> {{ selected.id }}</div>
        </div>
        <span class="spacer"></span>
        <span v-if="notice" class="notice">{{ notice }}</span>
        <span class="detail-actions">
          <button class="lm-icon-btn" :title="$t('停止')" :disabled="selected.state !== 'running'" @click="act(selected, 'stop')"><v-icon size="16" color="#D64545">mdi-stop-circle-outline</v-icon></button>
          <button class="lm-icon-btn" :title="selected.state === 'paused' ? $t('恢复') : $t('暂停')" :disabled="selected.state !== 'running' && selected.state !== 'paused'" @click="act(selected, selected.state === 'paused' ? 'unpause' : 'pause')"><v-icon size="16">mdi-pause</v-icon></button>
          <button class="lm-icon-btn" :title="$t('启动')" :disabled="selected.state === 'running'" @click="act(selected, 'start')"><v-icon size="16" color="#2E9E5B">mdi-play</v-icon></button>
          <button class="lm-icon-btn" :title="$t('重启')" @click="act(selected, 'restart')"><v-icon size="16" color="#E8A13C">mdi-restart</v-icon></button>
          <button class="lm-icon-btn" :title="$t('容器日志')" @click="openLog(selected)"><v-icon size="16" color="#2E9E8B">mdi-text-box-outline</v-icon></button>
          <button class="lm-icon-btn" :title="$t('容器控制台')" @click="openConsole(selected)"><v-icon size="16" color="#3671E8">mdi-console</v-icon></button>
          <button class="lm-icon-btn" :title="$t('删除')" @click="askRemove(selected)"><v-icon size="16" color="#D64545">mdi-delete-outline</v-icon></button>
          <button v-if="isAbnormalContainer(selected)" class="lm-btn ghost sm-btn" :title="$t('诊断')" @click="diagnoseContainer(selected)"><v-icon size="14">mdi-creation-outline</v-icon>{{ $t('诊断') }}</button>
          <button v-for="a in containerSceneActions" :key="a.key" class="lm-btn ghost sm-btn"
            :title="$t(a.label)" @click="dispatchSceneIntent(a.intent)">
            <v-icon size="14">{{ a.icon }}</v-icon>{{ $t(a.label) }}</button>
        </span>
      </div>
      <div class="seg-row">
        <div class="lm-seg">
          <button v-for="t in detailTabs.slice(0, 3)" :key="t.key" :class="{ on: detailTab === t.key }" @click="detailTab = t.key">{{ t.label }}</button>
          <button v-if="detailTab === 'log'" class="on">{{ $t('容器日志') }}</button>
          <button v-if="detailTab === 'console'" class="on">{{ $t('容器控制台') }}</button>
        </div>
      </div>
      <div class="detail-scroll">
        <template v-if="detailTab === 'summary'">
          <div class="info-cols">
            <div class="info-card">
              <div v-for="item in detailLeft" :key="item.label" class="info-row"><span>{{ item.label }}</span><span class="mono muted">{{ item.value }}</span></div>
            </div>
            <div class="info-card">
              <div v-for="item in detailRight" :key="item.label" class="info-row"><span>{{ item.label }}</span>
                <a v-if="item.link" class="img-link mono" @click="ctxActionImage(selected)">{{ item.value }} <v-icon size="13">mdi-chevron-right</v-icon></a>
                <span v-else class="mono muted">{{ item.value }}</span></div>
            </div>
          </div>
          <template v-for="sec in detailSections" :key="sec.label">
            <div class="sec-label">{{ sec.label }}</div>
            <div class="sec-box" :class="{ empty: !sec.value }">{{ sec.value || $t('暂无数据') }}</div>
          </template>
        </template>
        <div v-else-if="detailTab === 'trend'" class="trend">
          <div class="trend-chart">
            <div class="trend-title">CPU <b>{{ real ? (statsInfo ? statsInfo.cpuPct + '%' : '-') : selected.cpu }}</b>
              <button v-if="real" class="lm-btn sm-btn" :disabled="statsLoading" @click="loadStats()"><v-icon size="13">mdi-refresh</v-icon>{{ statsLoading ? $t('拉取中…') : $t('刷新 stats') }}</button></div>
            <div v-if="(real ? cpuHist : cpuTrend).length" class="bars"><i v-for="(v, i) in (real ? cpuHist : cpuTrend)" :key="i" :style="{ height: Math.min(100, v) + '%' }" :title="v + '%'"></i></div>
            <div v-else class="muted small">{{ statsErr || $t('暂无采样，点刷新 stats 拉取') }}</div>
          </div>
          <div class="trend-chart">
            <div class="trend-title">{{ $t('内存') }} <b>{{ real ? (statsInfo ? fmtBytes(statsInfo.memUsed) + ' / ' + fmtBytes(statsInfo.memLimit) : '-') : selected.mem }}</b>
              <span v-if="real && statsInfo">{{ $t('· 网络累计 ↓{0} ↑{1}', [fmtBytes(statsInfo.netRx), fmtBytes(statsInfo.netTx)]) }}</span></div>
            <div v-if="(real ? memHist : memTrend).length" class="bars mem"><i v-for="(v, i) in (real ? memHist : memTrend)" :key="i" :style="{ height: Math.min(100, v) + '%' }" :title="v + '%'"></i></div>
            <div v-else class="muted small">{{ $t('暂无采样') }}</div>
          </div>
          <div v-if="statsErr && cpuHist.length" class="stats-err">{{ statsErr }}</div>
        </div>
        <pre v-else-if="detailTab === 'inspect'" class="inspect mono"><span v-for="(tok, ti) in inspectTokens" :key="ti" :class="tok.cls || undefined">{{ tok.text }}</span></pre>
        <div v-else-if="detailTab === 'log'" class="log-view">
          <div class="log-tools">
            <input v-model="logFilter" class="lm-input log-filter" :placeholder="$t('过滤日志')">
            <label><input type="checkbox" v-model="logWrap"> {{ $t('允许换行') }}</label>
            <label><input type="checkbox" v-model="logFollow" @change="toggleLogFollow"> {{ $t('实时跟随') }}</label>
            <label><input type="checkbox" v-model="logStdout"> stdout</label>
            <label><input type="checkbox" v-model="logStderr"> stderr</label>
            <input v-model.number="logTail" type="number" class="lm-input mono" style="width:76px" :title="$t('tail 行数')">
            <input v-model="logSince" class="lm-input mono" style="width:150px" :placeholder="$t('since（如 2026-01-01T00:00:00）')">
            <label><input type="checkbox" v-model="logTime"> {{ $t('追加时间') }}</label>
            <label><input type="checkbox" v-model="logLineNo"> {{ $t('显示行号') }}</label>
            <button class="lm-btn sm-btn" @click="downloadLogs"><v-icon size="13">mdi-download</v-icon>{{ $t('下载日志') }}</button>
            <button class="lm-btn sm-btn" @click="askAiLogs"><v-icon size="13">mdi-creation-outline</v-icon>{{ $t('问 AI 分析日志') }}</button>
            <button v-if="logSel" class="lm-btn sm-btn" @click="explainLogSel"><v-icon size="13">mdi-auto-fix</v-icon>{{ $t('解释选中日志') }}</button>
          </div>
          <div class="log-body mono" :class="{ wrap: logWrap }" @mouseup="logSel = String(window.getSelection() || '').trim()">
            <div v-for="(l, i) in filteredLogs" :key="i" class="log-row">
              <span v-if="logLineNo" class="log-linenum">{{ i + 1 }}</span>
              <span :class="{ err: l.includes('ERROR') || l.includes('WARN') }">{{ l }}</span>
            </div>
          </div>
        </div>
        <div v-show="detailTab === 'console'" class="console-view">
          <div class="log-tools">
            <span class="muted">Shell</span>
            <select v-model="shellCmd" class="lm-input shell-sel" :title="$t('exec shell（连接时生效）')"><option>/bin/sh</option><option>/bin/bash</option></select>
            <input v-model="consoleUser" class="lm-input user-input" :placeholder="$t('用户名或 UID')" :title="$t('exec 用户（连接时生效）')">
            <label><input type="checkbox" v-model="privileged"> {{ $t('特权模式') }}</label>
            <template v-if="real">
              <button v-if="!execConnected" class="lm-btn primary sm-btn" :disabled="execConnecting" @click="connectConsole">{{ execConnecting ? $t('连接中…') : $t('连接') }}</button>
              <button v-else class="lm-btn sm-btn" @click="disconnectExec">{{ $t('断开') }}</button>
              <span class="muted">{{ execConnected ? $t('已连接（docker exec）') : $t('未连接') }}</span>
            </template>
            <button v-else class="lm-btn primary sm-btn" @click="connectConsole">{{ $t('连接') }}</button>
          </div>
          <div v-if="real" ref="execHost" class="exec-host"></div>
          <div v-else class="log-body mono">
            <div v-for="(l, i) in consoleLines" :key="i">{{ l }}</div>
            <div class="console-line"><span class="prompt">/app #</span><input v-model="consoleCmd" class="mono" @keyup.enter="runConsole"></div>
          </div>
        </div>
      </div>
    </div>

    <!-- 镜像详情 -->
    <div v-else-if="mode === 'image' && selectedImage" class="detail-page">
      <div class="detail-head">
        <div>
          <div class="detail-name">{{ selectedImage.repo }}:{{ selectedImage.tag }}</div>
          <div class="muted mono detail-id">{{ selectedImage.fullId || ('sha256:' + selectedImage.id) }}</div>
        </div>
        <span class="spacer"></span>
        <span v-if="notice" class="notice">{{ notice }}</span>
        <span class="detail-actions">
          <button class="lm-icon-btn" :title="$t('启动容器')" @click="openCreateContainer(selectedImage)"><v-icon size="16" color="#2E9E5B">mdi-play</v-icon></button>
          <button class="lm-icon-btn" :title="$t('添加新标签')" @click="openTag"><v-icon size="16">mdi-tag-outline</v-icon></button>
          <button class="lm-icon-btn" title="Push" @click="openPush(selectedImage)"><v-icon size="16">mdi-upload-box-outline</v-icon></button>
          <button class="lm-icon-btn" title="Pull" @click="repullImage(selectedImage)"><v-icon size="16">mdi-download-box-outline</v-icon></button>
          <button class="lm-icon-btn" :title="$t('导出镜像')" @click="openExport(selectedImage)"><v-icon size="16">mdi-export</v-icon></button>
          <button class="lm-icon-btn" :title="$t('删除')" @click="removeImage(selectedImage)"><v-icon size="16" color="#D64545">mdi-delete-outline</v-icon></button>
        </span>
      </div>
      <div class="detail-scroll">
        <div class="info-cols">
          <div class="info-card"><div v-for="item in imageLeft" :key="item.label" class="info-row"><span>{{ item.label }}</span><span class="mono muted">{{ item.value }}</span></div></div>
          <div class="info-card"><div v-for="item in imageRight" :key="item.label" class="info-row"><span>{{ item.label }}</span><span class="mono muted">{{ item.value }}</span></div></div>
        </div>
        <template v-for="sec in imageSections" :key="sec.label">
          <div class="sec-label">{{ sec.label }}</div>
          <div class="sec-box" :class="{ empty: !sec.value }">{{ sec.value || $t('暂无数据') }}</div>
        </template>
      </div>
    </div>

    <!-- 右键菜单 -->
    <div v-if="ctxMenu" class="lm-menu" :style="{ left: ctxMenu.x + 'px', top: ctxMenu.y + 'px' }" @click.stop>
      <template v-for="(m, i) in ctxMenu.items" :key="i">
        <div v-if="m.sep" class="menu-sep"></div>
        <div v-else class="mi" :class="{ disabled: m.disabled }" @click="!m.disabled && ctxAction(m.action)">
          <v-icon v-if="m.icon" size="15">{{ m.icon }}</v-icon><span>{{ m.label }}</span>
          <span v-if="m.hotkey" class="mi-hotkey">{{ m.hotkey }}</span>
        </div>
      </template>
    </div>

    <LmDialog v-model="confirmOpen" :title="confirmTitle" :width="420">
      <p class="confirm-text">{{ confirmText }}</p>
      <template #footer>
        <button class="lm-btn" @click="confirmOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn" :class="{ danger: confirmDanger, primary: !confirmDanger }" @click="doConfirm">{{ $t('确定') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="pullOpen" :title="$t('拉取镜像')" :width="460">
      <label class="dlg-label">{{ $t('镜像名称') }}<input v-model="pullName" class="lm-input mono" placeholder="nginx:latest" @keyup.enter="doPull"></label>
      <label class="dlg-label">{{ $t('自定义仓库') }}<input v-model="pullRegistry" class="lm-input mono" :placeholder="$t('可选，如 registry.example.com')"></label>
      <template #footer>
        <button class="lm-btn" @click="pullOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="!pullName.trim() || busy" @click="doPull">{{ busy ? $t('拉取中…') : $t('拉取镜像') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="renameDlg.open" :title="$t('重命名容器')" :width="420">
      <label class="dlg-label">{{ $t('新名称') }}<input v-model="renameDlg.name" class="lm-input mono" @keyup.enter="doRenameContainer"></label>
      <template #footer>
        <button class="lm-btn" @click="renameDlg.open = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="!renameDlg.name.trim() || busy" @click="doRenameContainer">{{ busy ? $t('重命名中…') : $t('确定') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="nameDlg.open" :title="nameDlg.title" :width="420">
      <input v-model="nameDlg.name" class="lm-input mono" :placeholder="nameDlg.kind === 'network' ? 'my-net' : 'my-vol'" @keyup.enter="doCreateNamed">
      <template #footer>
        <button class="lm-btn" @click="nameDlg.open = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="!nameDlg.name.trim() || busy" @click="doCreateNamed">{{ busy ? $t('创建中…') : $t('创建') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="pruneOpen" :title="$t('确认删除未使用镜像')" :width="420">
      <p class="confirm-text">{{ $t('请确认是否删除所有未使用镜像') }}</p>
      <template #footer>
        <button class="lm-btn" @click="pruneOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn danger" :disabled="busy" @click="doPruneImages">{{ $t('确定') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="pruneVolOpen" :title="$t('确认清除未使用数据卷')" :width="440">
      <p class="confirm-text">{{ $t('清除未被任何容器使用的数据卷（卷内数据一并删除）') }}</p>
      <label class="chk-line"><input type="checkbox" v-model="pruneVolAll"> {{ $t('包含命名卷（不勾选仅清匿名卷）') }}</label>
      <template #footer>
        <button class="lm-btn" @click="pruneVolOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn danger" :disabled="busy" @click="doPruneVolumes">{{ $t('确定') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="formDlg.open" :title="formDlg.title" :width="formDlg.kind === 'create' ? 520 : 460">
      <div class="form-grid">
        <template v-if="formDlg.kind === 'commit'">
          <label>{{ $t('仓库名') }}<input v-model="formDlg.repo" class="lm-input mono" placeholder="myrepo/web"></label>
          <label>{{ $t('标签') }}<input v-model="formDlg.tag" class="lm-input mono" placeholder="latest"></label>
          <label>{{ $t('提交说明') }}<input v-model="formDlg.comment" class="lm-input" :placeholder="$t('可选')"></label>
          <label>{{ $t('作者') }}<input v-model="formDlg.author" class="lm-input" :placeholder="$t('可选')"></label>
          <label class="chk-line"><input type="checkbox" v-model="formDlg.pause"> {{ $t('提交时暂停容器') }}</label>
        </template>
        <template v-else-if="formDlg.kind === 'tag'">
          <label>{{ $t('新仓库名') }}<input v-model="formDlg.repo" class="lm-input mono" placeholder="myrepo/nginx"></label>
          <label>{{ $t('新标签') }}<input v-model="formDlg.tag" class="lm-input mono" placeholder="v2"></label>
        </template>
        <template v-else-if="formDlg.kind === 'push'">
          <label>{{ $t('镜像（仓库:标签）') }}<input v-model="formDlg.image" class="lm-input mono"></label>
          <label>{{ $t('仓库地址（可选）') }}<input v-model="formDlg.server" class="lm-input mono" placeholder="registry.example.com"></label>
          <label>{{ $t('用户名（可选）') }}<input v-model="formDlg.username" class="lm-input mono" autocomplete="off"></label>
          <label>{{ $t('密码 / Token（可选）') }}<input v-model="formDlg.password" type="password" class="lm-input mono" autocomplete="new-password"></label>
          <p class="muted small">{{ $t('不填认证则用 daemon 本机已登录凭证（docker login）。') }}</p>
        </template>
        <template v-else-if="formDlg.kind === 'export' || formDlg.kind === 'import'">
          <label>{{ formDlg.kind === 'export' ? $t('导出 tar 路径') : $t('导入 tar 路径') }}
            <span class="path-row"><input v-model="formDlg.path" class="lm-input mono" placeholder="/path/to/image.tar">
            <button class="lm-btn" @click="pickTarPath">{{ $t('选择…') }}</button></span></label>
        </template>
        <template v-else-if="formDlg.kind === 'create'">
          <label>{{ $t('镜像') }}<input v-model="formDlg.image" class="lm-input mono"></label>
          <label>{{ $t('容器名称（可选）') }}<input v-model="formDlg.name" class="lm-input mono" placeholder="web-2"></label>
          <label>{{ $t('端口映射（每行一条，宿主:容器[/udp]）') }}<textarea v-model="formDlg.ports" class="lm-input mono" rows="2" placeholder="8080:80"></textarea></label>
          <label>{{ $t('环境变量（每行 KEY=value）') }}<textarea v-model="formDlg.env" class="lm-input mono" rows="2" placeholder="TZ=Asia/Shanghai"></textarea></label>
          <label>{{ $t('卷挂载（每行 卷名或宿主路径:容器路径[:ro]）') }}<textarea v-model="formDlg.volumes" class="lm-input mono" rows="2" placeholder="data:/data:ro"></textarea></label>
          <label>{{ $t('启动命令（可选，空格拆分，支持引号）') }}<input v-model="formDlg.command" class="lm-input mono" placeholder="nginx -g 'daemon off;'"></label>
          <label>{{ $t('重启策略') }}<select v-model="formDlg.restart" class="lm-input">
            <option value="no">no</option><option value="always">always</option>
            <option value="unless-stopped">unless-stopped</option><option value="on-failure">on-failure</option>
          </select></label>
        </template>
      </div>
      <template #footer>
        <button class="lm-btn" @click="formDlg.open = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" :disabled="busy" @click="submitFormDlg">{{ busy ? $t('执行中…') : $t('确定') }}</button>
      </template>
    </LmDialog>
    <LmDialog v-model="volDlg.open" :title="$t('数据卷文件 · ') + volDlg.name" :width="560">
      <div class="vol-path mono muted">{{ volDlg.mountpoint || volDlg.name }}{{ volDlg.path ? '/' + volDlg.path : '' }}<span v-if="volDlg.via"> · {{ volDlg.via }}</span></div>
      <div v-if="volDlg.err" class="stats-err">{{ volDlg.err }}</div>
      <table v-else class="dv-table vol-table"><thead><tr><th>{{ $t('名称') }}</th><th style="width:90px">{{ $t('类型') }}</th><th style="width:110px">{{ $t('大小') }}</th><th>{{ $t('下一步') }}</th></tr></thead>
        <tbody>
          <tr v-if="volDlg.path" @click="browseVolume(volDlg.path.split('/').slice(0, -1).join('/'))"><td class="name-cell">..</td><td>{{ $t('目录') }}</td><td>-</td></tr>
          <tr v-for="e in volDlg.entries" :key="e.name" @click="e.dir && browseVolume(volDlg.path ? volDlg.path + '/' + e.name : e.name)">
            <td class="name-cell"><v-icon size="15" color="#2496ED">{{ e.dir ? 'mdi-folder-outline' : 'mdi-file-outline' }}</v-icon>{{ e.name }}</td>
            <td>{{ e.dir ? $t('目录') : $t('文件') }}</td><td>{{ e.size == null ? '-' : fmtBytes(e.size) }}</td>
            <td @click.stop>
              <button class="lm-btn ghost sm-btn" :title="$t('在同主机 SSH 文件浏览器只读打开')"
                @click="openVolumeInFiles(e)">{{ $t('文件浏览器只读打开') }}</button>
              <button v-if="!e.dir && (e.size || 0) > 100 * 1024 * 1024"
                class="lm-btn ghost sm-btn" :title="$t('大文件走传输面板下载')"
                @click="volumeToTransfer(e)">{{ $t('走传输面板') }}</button>
            </td>
          </tr>
          <tr v-if="!volDlg.entries.length && !volDlg.loading"><td colspan="4" class="empty">{{ $t('此目录为空') }}</td></tr>
          <tr v-if="volDlg.loading"><td colspan="4" class="empty">{{ $t('加载中…') }}</td></tr>
        </tbody></table>
      <template #footer><button class="lm-btn" @click="volDlg.open = false">{{ $t('关闭') }}</button></template>
    </LmDialog>
    <div v-if="composeOpen" class="compose-overlay">
      <div class="compose-head"><span>{{ $t('编辑 Docker-Compose 文件') }}</span><span class="spacer"></span>
        <button class="lm-icon-btn" :title="$t('关闭')" @click="composeOpen = false"><v-icon size="16">mdi-close</v-icon></button></div>
      <div class="compose-body"><DockerComposeEditor :asset="asset" /></div>
    </div>
  </div>
</template>

<script setup>
import { friendlyError } from '../../utils/errors.js'
import { jsonTokens } from '../../utils/json-highlight.js'
import { ref, computed, onMounted, onUnmounted, watch, nextTick } from 'vue'
import { Terminal } from '@xterm/xterm'
import { FitAddon } from '@xterm/addon-fit'
import '@xterm/xterm/css/xterm.css'
import LmDialog from '../shared/LmDialog.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import { useActiveInterval } from '../shared/use-active-interval.js'
import DockerAdvancedPanel from './DockerAdvancedPanel.vue'
import { isReal, rawOf } from '../../api/real.js'
import { dockerStats, dockerExecOpen, dockerExecWrite,
  dockerExecResize, dockerExecClose, onEvent, dockerRenameContainer } from '../../api/tauri.js'
import DockerComposeEditor from './DockerComposeEditor.vue'
import { dockerLogsStream, dockerTaskCancel, onDockerLogLine } from '../../api/remote-ext.js'
import { t as $t } from '../../locales/index.js'
import { useAsyncRequest } from '../../composables/use-async-request.js'
import { createLineTracker, confirmTerminalCommand } from '../safety/safety-runtime.js'
import { useDockerData } from './docker-data.js'
import { useDockerActions } from './docker-actions.js'
import { useDockerForms } from './docker-forms.js'
import { useDockerDetail } from './docker-detail.js'
import { useDockerMenus } from './docker-menus.js'
import { useDockerGrid } from './docker-grid.js'
import { mockDockerLists } from './docker-mock.js'
import { parseStats } from './docker-stats.js'
import { emitDockerState } from './docker-state.js'
import ConnFailureNextSteps from '../shared/ConnFailureNextSteps.vue'
import { runAiAction } from '../ai-inline/ai-inline.js'; import { isAbnormalContainer } from '../ai-inline/ai-rules.js'
import { dockerContainerActions } from '../../scene-actions2.js'
import { dispatchSceneIntent, takePendingIntent, markIntentConsumed } from '../../app-intent.js'
import { loadAssets } from '../../api/tools.js'

const props = defineProps({ asset: Object, preview: Boolean })
const real = computed(() => isReal(props.asset))
const eff = computed(() => props.asset?.type === 'Docker'
  ? { name: $t(props.asset.name), host: props.asset.host || rawOf(props.asset).host || '-', port: props.asset.port || rawOf(props.asset).port || 2375 }
  : { name: $t('容器主机 Docker'), host: '192.168.1.21', port: 2375 })
const errMsg = ref(''); const busy = ref(false)
function fail(e) { errMsg.value = $t('错误：') + friendlyError(e); notice.value = '' }
function sim(label) { notice.value = label + $t('（模拟）') }
// 数据映射与全量加载见 docker-data.js（调用在列表状态定义之后）
const showAdvanced = ref(false)
const tab = ref('containers'); const filter = ref(''); const stateFilter = ref(''); const notice = ref('')
const checked = ref(new Set()); const selected = ref(null); const selectedImage = ref(null)
const detailTab = ref('summary')
const detailTabs = [
  { key: 'summary', label: $t('摘要') }, { key: 'trend', label: $t('趋势') }, { key: 'inspect', label: $t('检查') },
  { key: 'log', label: $t('容器日志') }, { key: 'console', label: $t('容器控制台') },
]
const { containerList, imageList, networks, volumes } = mockDockerLists(real.value)
const { fmtBytes, loadAll } = useDockerData({ props, real, busy, errMsg, containerList, imageList, networks, volumes, selected, selectedImage })
const filteredContainers = computed(() => containerList.value.filter(c =>
  (!filter.value || (c.name + c.image).toLowerCase().includes(filter.value.toLowerCase())) &&
  (!stateFilter.value || c.state === stateFilter.value)))
const filteredImages = computed(() => imageList.value.filter(i => !filter.value || (i.repo + ':' + i.tag).toLowerCase().includes(filter.value.toLowerCase())))
const filteredNetworks = computed(() => networks.value.filter(n => !filter.value || n.name.includes(filter.value)))
const filteredVolumes = computed(() => volumes.value.filter(v => !filter.value || v.name.includes(filter.value)))
const upRate = ref('1.2'); const downRate = ref('3.8'); const upPct = ref(24); const downPct = ref(52)
function relatedCount(im) { return containerList.value.filter(c => c.image === im.repo + ':' + im.tag).map(c => c.name).join(', ') || '-' }
async function refreshAll() {
  if (real.value) { await loadAll(); if (selected.value) loadStats(); if (!errMsg.value) notice.value = $t('已刷新（') + new Date().toLocaleTimeString() + '）'; return }
  notice.value = $t('已刷新（') + new Date().toLocaleTimeString() + '）'
}
function toggleCheck(id) { const s = new Set(checked.value); s.has(id) ? s.delete(id) : s.add(id); checked.value = s }

const { confirmOpen, confirmTitle, confirmText, confirmDanger, doConfirm, act, batchAction, askRemove, pullOpen, pullName, pullRegistry, doPull, repullImage, removeImage, inspectNetwork, nameDlg, doCreateNamed, addNetwork, removeNetwork, addVolume, removeVolume } = useDockerActions({ props, real, errMsg, busy, notice, checked, containerList, imageList, networks, volumes, selected, selectedImage, loadAll, fail })
const { pruneOpen, pruneVolOpen, pruneVolAll, composeOpen, formDlg, volDlg, openCommit, openTag, openPush, openExport, openImport, openCreateContainer, pickTarPath, submitFormDlg, doPruneImages, doPruneVolumes, browseVolume, openVolumeBrowse } = useDockerForms({ props, real, errMsg, busy, notice, selected, selectedImage, loadAll, fail, sim, fmtBytes, tab })
// Docker 快捷键消费（utils/hotkeys.js docker 组）
function onDockerHotkey(e) {
  const c = selected.value
  switch (e.detail) {
    case 'dockerRefresh': refreshAll(); break
    case 'dockerTerminal': if (c) openConsole(c); break
    case 'dockerLogs': if (c) openLog(c); break
    case 'dockerStart': if (c && c.state !== 'running') act(c, 'start'); break
    case 'dockerStop': if (c && c.state === 'running') act(c, 'stop'); break
    case 'dockerRemove': if (c) askRemove(c); break
  }
}


// 详情（摘要/分区见 docker-detail.js，调用在 stats 定义之后）

// 日志 / 控制台
const logSel = ref(''); const logFilter = ref(''); const logWrap = ref(false); const logAuto = ref(false); const logTime = ref(false); const logLineNo = ref(true)
const logFollow = ref(false); const logStdout = ref(true); const logStderr = ref(true)
const logTail = ref(200); const logSince = ref('')
let logTaskId = null, logUnlisten = null, lastLogTs = ''
const logReq = useAsyncRequest() // 日志订阅序号/取消走统一层
const logs = ref(real.value ? [] : [
  '2026/12/20 13:10:01 [notice] 1#1: start worker processes',
  '192.168.1.55 - - [20/Dec/2026:13:10:12] "GET /api/orders HTTP/1.1" 200 1284',
  '192.168.1.55 - - [20/Dec/2026:13:10:14] "POST /api/pay HTTP/1.1" 200 512',
  'WARN upstream response time 1.24s, request: GET /api/report',
  '192.168.1.60 - - [20/Dec/2026:13:11:02] "GET /static/app.js HTTP/1.1" 304 0',
  'ERROR connect() failed (111: Connection refused) while connecting to upstream',
  '192.168.1.55 - - [20/Dec/2026:13:11:30] "GET /api/users/5001 HTTP/1.1" 200 2048',
])
const filteredLogs = computed(() => logs.value.filter(l => !logFilter.value || l.toLowerCase().includes(logFilter.value.toLowerCase())))
// 日志加载单一入口：openLog 只切页签，由 watch(detailTab) 统一触发
// loadLogs；已在日志页签时 watch 不触发，才由 openLog 直接加载。
// 并发调用靠序号收敛：只有最新一次能订阅/写日志，旧的自清理监听器，
// 不再出现双订阅、监听器被覆盖泄漏。
async function loadLogs(c) {
  if (!real.value || !c) return
  const token = logReq.begin()
  await stopLogFollow()
  if (token.stale()) return
  errMsg.value = ''
  logs.value = []
  const taskId = 'docker-log-' + Date.now() + '-' + token.seq
  logTaskId = taskId
  const unlisten = await onDockerLogLine((p) => {
    if (p.task_id !== taskId || token.stale()) return
    logs.value.push((p.kind === 'stderr' ? '[stderr] ' : '') + p.line)
    if (logs.value.length > 5000) logs.value.splice(0, logs.value.length - 5000)
  })
  if (token.stale()) { unlisten?.(); return }
  logUnlisten = unlisten
  try {
    const since = logSince.value.trim()
      ? Math.floor(new Date(logSince.value.trim()).getTime() / 1000) || 0 : 0
    const ts = await dockerLogsStream(rawOf(props.asset), taskId, c.id, {
      follow: logFollow.value, stdout: logStdout.value, stderr: logStderr.value,
      since, until: 0, tail: String(logTail.value || 200), keyword: '',
    })
    if (token.stale()) return
    lastLogTs = ts
    if (!logs.value.length) logs.value = [$t('（无日志）')]
  } catch (e) {
    if (token.stale()) return
    // 断线续接：follow 中断后以最后时间戳 since 重连一次
    if (logFollow.value && lastLogTs) {
      logSince.value = lastLogTs
      notice.value = $t('日志流中断，正在按最后时间戳续接…')
      return loadLogs(c)
    }
    fail(e)
  } finally {
    if (!token.stale() && !logFollow.value) {
      logUnlisten?.(); logUnlisten = null; logTaskId = null
    }
  }
}
async function stopLogFollow() {
  const id = logTaskId; logTaskId = null
  const unlisten = logUnlisten; logUnlisten = null
  unlisten?.()
  if (id) { try { await dockerTaskCancel(id) } catch {} }
}
// 离开日志页签/切连接/卸载：失效在途加载并清理订阅与后端任务
function cleanupLogs() { logReq.invalidate(); stopLogFollow() }
function toggleLogFollow() {
  if (selected.value) loadLogs(selected.value)
}
function openLog(c) {
  selected.value = c
  if (detailTab.value === 'log') loadLogs(c)
  else detailTab.value = 'log' // watch 统一加载，不再双触发
}
watch(detailTab, (t) => {
  if (t === 'log' && selected.value) loadLogs(selected.value)
  else if (t !== 'log') cleanupLogs()
  if (t === 'console' && real.value) nextTick(ensureExecTerm)
  if (t === 'trend' && real.value && selected.value && !statsInfo.value) loadStats()
})
function downloadLogs() {
  const blob = new Blob([logs.value.join('\n')], { type: 'text/plain;charset=utf-8' })
  const a = document.createElement('a')
  a.href = URL.createObjectURL(blob); a.download = (selected.value?.name || 'container') + '.log'; a.click()
  URL.revokeObjectURL(a.href); notice.value = $t('日志已下载')
}
// ---- docker stats（真数据）：CPU% 按官方公式，内存扣 page cache ----
const statsInfo = ref(null); const statsLoading = ref(false); const statsErr = ref('')
const cpuHist = ref([]); const memHist = ref([])
const statsReq = useAsyncRequest()
async function loadStats(c = selected.value) {
  if (!real.value || !c) return
  const token = statsReq.begin()
  statsLoading.value = true
  try {
    const s = await dockerStats(rawOf(props.asset), c.id)
    if (token.stale()) return // 已切容器，丢弃旧结果
    const info = parseStats(typeof s === 'string' ? JSON.parse(s) : s)
    if (selected.value?.id !== c.id) { cpuHist.value = []; memHist.value = [] }
    statsInfo.value = info; statsErr.value = ''
    cpuHist.value = [...cpuHist.value, info.cpuPct].slice(-30)
    memHist.value = [...memHist.value, info.memPct].slice(-30)
    const row = containerList.value.find(x => x.id === c.id)
    if (row) { row.cpu = info.cpuPct + '%'; row.mem = fmtBytes(info.memUsed) }
    if (selected.value?.id === c.id) { selected.value.cpu = info.cpuPct + '%'; selected.value.mem = fmtBytes(info.memUsed) }
  } catch (e) {
    if (!token.stale()) statsErr.value = $t('stats 拉取失败：') + friendlyError(e)
  } finally { if (!token.stale()) statsLoading.value = false }
}
watch(() => selected.value?.id, (id, old) => {
  if (id !== old) { statsInfo.value = null; cpuHist.value = []; memHist.value = []; statsErr.value = '' }
  if (execSession && execForId && execForId !== id) closeExec()
})

// ---- 容器控制台：真模式 xterm + docker exec 事件流 ----
const shellCmd = ref('/bin/sh'); const consoleUser = ref(''); const privileged = ref(false)
const consoleLines = ref([]); const consoleCmd = ref('')
const execHost = ref(null); const execConnected = ref(false); const execConnecting = ref(false)
let execTerm = null, execFit = null, execRo = null, execSession = '', execForId = '', execUnlisten = null, execPending = []
function execTermTheme() {
  const dark = document.documentElement.dataset.theme === 'dark'
  return dark
    ? { background: 'rgba(0,0,0,0)', foreground: '#E0E0E0', cursor: '#919292', selectionBackground: '#6297E0', black: '#000000', red: '#8C1A10', green: '#4AA22F', yellow: '#99972F', blue: '#0037DA', magenta: '#A42AAD', cyan: '#48A3B0', white: '#C0BFBF', brightBlack: '#666566', brightRed: '#D32D1F', brightGreen: '#63D33F', brightYellow: '#E6E34B', brightBlue: '#5B75FF', brightMagenta: '#D239DE', brightCyan: '#67E2E3', brightWhite: '#E6E5E6' }
    : { background: 'rgba(0,0,0,0)', foreground: '#000000', cursor: '#929291', selectionBackground: '#6297E0', black: '#000000', red: '#8C1A10', green: '#4AA22F', yellow: '#99972F', blue: '#0037DA', magenta: '#A42AAD', cyan: '#48A3B0', white: '#5A5A5A', brightBlack: '#666566', brightRed: '#ED1C24', brightGreen: '#63D33F', brightYellow: '#C3C003', brightBlue: '#0065FF', brightMagenta: '#D239DE', brightCyan: '#67E2E3', brightWhite: '#000000' }
}
function applyExecTermTheme() {
  if (!execTerm) return
  execTerm.options.theme = execTermTheme()
  try { execTerm.refresh(0, execTerm.rows - 1) } catch {}
}
function ensureExecTerm() {
  if (execTerm || !execHost.value) { try { execFit?.fit() } catch {}; applyExecTermTheme(); return }
  execTerm = new Terminal({ cursorBlink: true, fontSize: 13, fontFamily: '"JetBrainsMono",ui-monospace,Menlo,Consolas,monospace', lineHeight: 1.25, scrollback: 5000,
    allowTransparency: true, theme: execTermTheme() })
  execFit = new FitAddon(); execTerm.loadAddon(execFit)
  execTerm.open(execHost.value); execFit.fit()
  const execTracker = createLineTracker(); let execPending = false
  execTerm.onData(async d => {
    if (!execSession || execPending) return
    const submitted = execTracker.feed(d)
    if (d === '\r' && submitted?.trim()) {
      execPending = true
      const ok = await confirmTerminalCommand(rawOf(props.asset), submitted.trim())
      execPending = false
      if (!ok) { dockerExecWrite(execSession, '\x03').catch(() => {}); return }
    }
    dockerExecWrite(execSession, d).catch(e => { errMsg.value = $t('控制台发送失败：') + friendlyError(e) })
  })
  execTerm.onResize(({ cols, rows }) => { if (execSession) dockerExecResize(execSession, cols, rows).catch(() => {}) })
  execRo = new ResizeObserver(() => { try { execFit.fit() } catch {} }); execRo.observe(execHost.value)
}
async function connectExec() {
  if (execConnecting.value || execConnected.value || !selected.value) return
  await nextTick(); ensureExecTerm()
  execConnecting.value = true
  try {
    if (!execUnlisten) execUnlisten = await onEvent('docker-exec-data', p => {
      if (p.session_id === execSession) execTerm?.write(p.data)
      else if (!execSession) execPending.push(p) // open 返回前到达的事件先缓冲
    })
    execTerm?.writeln($t('\x1b[36mLmDesk Docker exec\x1b[0m  正在连接容器 ') + selected.value.name + ' …')
    execForId = selected.value.id
    execSession = await dockerExecOpen(rawOf(props.asset), selected.value.id, execTerm?.cols || 80, execTerm?.rows || 24, shellCmd.value, consoleUser.value.trim(), privileged.value)
    execPending.filter(p => p.session_id === execSession).forEach(p => execTerm?.write(p.data)); execPending = []
    execConnected.value = true; execTerm?.focus()
  } catch (e) {
    execSession = ''; execConnected.value = false
    execTerm?.writeln($t('\r\n\x1b[31m连接失败：') + friendlyError(e) + '\x1b[0m')
    errMsg.value = $t('容器控制台连接失败：') + friendlyError(e)
  } finally { execConnecting.value = false }
}
function closeExec() {
  const id = execSession; execSession = ''; execForId = ''; execConnected.value = false
  if (id) dockerExecClose(id).catch(() => {})
}
function disconnectExec() { closeExec(); execTerm?.writeln($t('\r\n\x1b[33m连接已断开\x1b[0m')) }
function openConsole(c) {
  selected.value = c; detailTab.value = 'console'
  if (real.value) { if (!execConnected.value) connectExec(); else nextTick(() => { ensureExecTerm(); execTerm?.focus() }) }
  else connectConsole()
}
function connectConsole() {
  if (real.value) { connectExec(); return }
  consoleLines.value = [$t('已连接 ') + (selected.value?.name || '') + $t(' 控制台（') + shellCmd.value + (privileged.value ? $t('，特权模式') : '') + '）']
}
function runConsole() {
  const c = consoleCmd.value.trim(); if (!c) return
  consoleLines.value.push('/app # ' + c)
  consoleLines.value.push(c === 'ls' ? 'app  config.yaml  logs  package.json' : c === 'pwd' ? '/app' : c.startsWith('echo ') ? c.slice(5) : 'sh: ' + c.split(' ')[0] + $t(': not found（模拟）'))
  consoleCmd.value = ''
}

let tick = 0
function initReal() {
  containerList.value = []; imageList.value = []; networks.value = []; volumes.value = []
  selected.value = null; selectedImage.value = null; checked.value = new Set(); logs.value = []
  loadAll(false).then(() => { if (!selected.value) selected.value = containerList.value[0] || null; if (selected.value) loadStats() })
}
watch(() => props.asset?.raw?.id, (id, old) => { if (id !== old) { closeExec(); cleanupLogs() } if (real.value && id !== old) initReal() })

// ---- 一比一形态：分类列表 / 容器详情 / 镜像详情 + 面板分类树同步 ----
const mode = ref('list') // list | detail | image
watch(mode, (m) => { if (m !== 'detail') cleanupLogs() })
const containersExpanded = ref(true)
const imagesExpanded = ref(false)
const volumesExpanded = ref(false)
const networksExpanded = ref(false)
const catExpanded = { containers: containersExpanded, images: imagesExpanded, volumes: volumesExpanded, networks: networksExpanded }
const ctxMenu = ref(null)
const sortKey = ref(''); const sortDir = ref(1)
function sortBy(key) { if (sortKey.value === key) sortDir.value = -sortDir.value; else { sortKey.value = key; sortDir.value = 1 } }
function sorted(list) {
  if (!sortKey.value) return list
  return [...list].sort((a, b) => String(a[sortKey.value] ?? '').localeCompare(String(b[sortKey.value] ?? ''), 'zh', { numeric: true }) * sortDir.value)
}
const catLabel = { containers: 'Containers', images: 'Images', volumes: 'Volumes', networks: 'Networks' }
const filterPlaceholder = computed(() => ({ containers: $t('筛选(Ctrl+F)'), images: $t('根据镜像名筛选(Ctrl+F)'), volumes: $t('根据卷名筛选(Ctrl+F)'), networks: $t('根据Network名称筛选(Ctrl+F)') }[tab.value] || $t('筛选(Ctrl+F)')))
const selectedCount = computed(() => tab.value === 'containers' ? checked.value.size
  : tab.value === 'images' ? (selectedImage.value ? 1 : 0) : (selRow.value ? 1 : 0))
const selRow = ref(null)
function rowClick(e, kind, row) {
  if (kind === 'containers') {
    if (e.ctrlKey || e.metaKey) toggleCheck(row.id)
    else checked.value = new Set([row.id])
    selected.value = row; if (real.value) loadStats(row)
  } else if (kind === 'images') selectedImage.value = row
  else selRow.value = row
}
function openContainerDetail(c) { selected.value = c; checked.value = new Set([c.id]); detailTab.value = 'summary'; mode.value = 'detail'; if (real.value) loadStats(c) }
function openImageDetail(im) { selectedImage.value = im; mode.value = 'image' }
function backToList() { mode.value = 'list'; if (detailTab.value === 'log' || detailTab.value === 'console') detailTab.value = 'summary' }
const renameDlg = ref({ open: false, name: '' })
async function doRenameContainer() {
  const c = selected.value; const name = renameDlg.value.name.trim()
  if (!c || !name || busy.value) return
  if (!/^[a-zA-Z0-9][a-zA-Z0-9_.-]+$/.test(name)) {
    errMsg.value = $t('错误：容器名称无效（须以字母/数字开头，仅含字母、数字、_ . -，至少 2 字符）'); return
  }
  if (name === c.name) { renameDlg.value.open = false; return }
  if (!real.value) {
    if (containerList.value.some(x => x !== c && x.name === name)) {
      errMsg.value = $t('错误：容器名称 ') + name + $t(' 已被占用（模拟）'); return
    }
    renameDlg.value.open = false
    c.name = name; errMsg.value = ''; notice.value = $t('已重命名容器为 ') + name + $t('（模拟）'); return
  }
  busy.value = true; errMsg.value = ''
  try {
    await dockerRenameContainer(rawOf(props.asset), c.id, name)
    renameDlg.value.open = false
    await loadAll()
    notice.value = $t('已重命名容器为 ') + name
  } catch (e) {
    errMsg.value = $t('错误：重命名容器失败，') + friendlyError(e)
  } finally { busy.value = false }
}
function batchOrOne(action) {
  const targets = containerList.value.filter(c => checked.value.has(c.id))
  if (targets.length > 1 && ['start', 'stop', 'restart', 'pause'].includes(action)) { batchAction(action); return }
  if (selected.value) act(selected.value, action)
}
const { openMenu, ctxAction, menus: dockerMenus } = useDockerMenus({ asset: props.asset, logs, ctxMenu, selected, selectedImage, tab, mode, imageList, refreshAll, openContainerDetail, openCommit, openLog, openConsole, renameDlg, act, batchOrOne, askRemove, composeOpen, openCreateContainer, openTag, openPush, repullImage, pullOpen, openExport, openImport, removeImage, addVolume, openVolumeBrowse, pruneVolOpen, removeVolume, addNetwork, inspectNetwork, removeNetwork, rowClick })
const { cpuTrend, memTrend, inspectJson, detailLeft, detailRight, detailSections, imageLeft, imageRight, imageSections } = useDockerDetail({ selected, selectedImage, real, statsInfo, fmtBytes, relatedCount })
const inspectTokens = computed(() => jsonTokens(inspectJson.value))
// 分类树节点右键菜单（与列表右键同一动作分发）
function emitState() {
  emitDockerState({ props, eff, containerList, imageList, volumes, networks, tab, mode,
    containersExpanded, catExpanded, selected, selectedImage, selRow, catMenu, dockerMenus, catLabel })
}
const catMenu = [{ label: $t('刷新'), icon: 'mdi-refresh', action: 'refresh' }]
function onDbNav(e) {
  const d = e.detail; if (!d || String(d.assetId) !== String(props.asset?.id)) return
  if (typeof d.action === 'string' && d.action.startsWith('tnodeMenu:')) {
    // 树节点右键：先选中该节点，再走与列表右键完全相同的动作分发
    let row = null
    if (d.dockerContainer) {
      const c = containerList.value.find(x => x.id === d.dockerContainer || x.name === d.dockerContainer)
      if (c) { selected.value = c; checked.value = new Set([c.id]); row = c }
    } else if (d.dockerImage) {
      const im = imageList.value.find(x => x.id === d.dockerImage || (x.repo + ':' + x.tag) === d.dockerImage)
      if (im) { selectedImage.value = im; row = im }
    } else if (d.dockerVolume) {
      const v = volumes.value.find(x => x.name === d.dockerVolume)
      if (v) { tab.value = 'volumes'; selRow.value = v; row = v }
    } else if (d.dockerNetwork) {
      const n = networks.value.find(x => x.id === d.dockerNetwork || x.name === d.dockerNetwork)
      if (n) { tab.value = 'networks'; selRow.value = n; row = n }
    }
    ctxMenu.value = { row }
    ctxAction(d.action.slice('tnodeMenu:'.length))
  }
  else if (d.action === 'backToList') backToList()
  else if (typeof d.toggle === 'string' && d.toggle.startsWith('cat-')) {
    const key = d.toggle.slice(4)
    const exp = catExpanded[key]
    if (exp) exp.value = !exp.value
  }
  else if (d.dockerContainer) {
    const c = containerList.value.find(x => x.id === d.dockerContainer || x.name === d.dockerContainer)
    if (c) openContainerDetail(c)
  }
  else if (d.dockerImage) {
    const im = imageList.value.find(x => x.id === d.dockerImage || (x.repo + ':' + x.tag) === d.dockerImage)
    if (im) openImageDetail(im)
  }
  else if (d.dockerVolume) {
    const v = volumes.value.find(x => x.name === d.dockerVolume)
    if (v) { tab.value = 'volumes'; mode.value = 'list'; filter.value = ''; selRow.value = v }
  }
  else if (d.dockerNetwork) {
    const n = networks.value.find(x => x.id === d.dockerNetwork || x.name === d.dockerNetwork)
    if (n) { tab.value = 'networks'; mode.value = 'list'; filter.value = ''; selRow.value = n }
  }
  else if (d.dockerCat) { tab.value = d.dockerCat; mode.value = 'list'; filter.value = '' }
}
function onViewKey(e) {
  const inInput = /INPUT|TEXTAREA|SELECT/.test(document.activeElement?.tagName || '')
  if (e.key === 'Escape') ctxMenu.value = null
  else if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'f' && mode.value === 'list') { e.preventDefault(); document.querySelector('.filter-input')?.focus() }
  else if (e.key === 'F5') { e.preventDefault(); refreshAll() }
  else if (inInput) return
  else if (e.key === 'Enter' && mode.value === 'list' && tab.value === 'containers' && selected.value) openContainerDetail(selected.value)
  else if (e.key === 'Backspace' && mode.value === 'list' && tab.value === 'containers' && selected.value) askRemove(selected.value)
  else if (e.key === 'F2' && selected.value) renameDlg.value = { open: true, name: selected.value.name }
  else if (e.ctrlKey && e.shiftKey) {
    const k = e.key.toLowerCase(), c = selected.value
    if (!c) return
    if (k === 'l') { mode.value = 'detail'; openLog(c) }
    else if (k === 't') { mode.value = 'detail'; openConsole(c) }
    else if (k === 'i') ctxActionImage(c)
    else if (k === 'e') act(c, c.state === 'paused' ? 'unpause' : 'pause')
    else if (k === 'r') act(c, 'restart')
    else if (k === 'q') act(c, 'start')
    else if (k === 'w') act(c, 'stop')
  }
}
function ctxActionImage(c) { tab.value = 'images'; selectedImage.value = imageList.value.find(i => i.repo + ':' + i.tag === c.image) || null; mode.value = 'list' }
function onDocClick() { ctxMenu.value = null }
watch([tab, mode, selected, selectedImage, selRow, containerList, imageList, volumes, networks, containersExpanded, imagesExpanded, volumesExpanded, networksExpanded], emitState, { deep: true })
onMounted(() => { addEventListener('lmdesk:db-nav', onDbNav); addEventListener('keydown', onViewKey); addEventListener('click', onDocClick); addEventListener('lmdesk:theme', applyExecTermTheme); emitState() })
onUnmounted(() => { removeEventListener('lmdesk:db-nav', onDbNav); removeEventListener('keydown', onViewKey); removeEventListener('click', onDocClick); removeEventListener('lmdesk:theme', applyExecTermTheme) })

onMounted(() => {
  addEventListener('lmdesk:hotkey', onDockerHotkey)
  if (real.value) initReal()
  else selected.value = containerList.value[1] || containerList.value[0]
})
/* P11：日志自动拉取/模拟速率只在页签激活且应用可见时跑 */
useActiveInterval(() => {
    tick++
    if (real.value) {
      if (logAuto.value && detailTab.value === 'log' && selected.value && tick % 3 === 0) loadLogs(selected.value)
      return
    }
    upPct.value = 15 + Math.round(Math.random() * 30); downPct.value = 35 + Math.round(Math.random() * 40)
    upRate.value = (upPct.value / 20).toFixed(1); downRate.value = (downPct.value / 14).toFixed(1)
}, 2000)
onUnmounted(() => { removeEventListener('lmdesk:hotkey', onDockerHotkey); closeExec(); cleanupLogs(); if (execUnlisten) execUnlisten(); execRo?.disconnect(); execTerm?.dispose() })
// ---- 阶段 2 Docker 互跳 ----
const containerSceneActions = computed(() => selected.value
  ? dockerContainerActions({ asset: props.asset, container: selected.value,
      logs: logs.value.join('\n') }) : [])
function diagnoseContainer(c) {
  runAiAction('docker.diagnose', { container: c, asset: props.asset, objectName: c.name,
    selection: c.status, evidence: [{ label: $t('镜像'), value: c.image }, { label: $t('状态'), value: c.status },
      ...(logs.value.length && selected.value?.id === c.id
        ? [{ label: $t('日志尾部'), value: logs.value.slice(-5).join('\n') }] : [])] })
}
function explainLogSel() {
  if (logSel.value) runAiAction('generic.analyze', { text: logSel.value, asset: props.asset,
    objectName: selected.value?.name || '', selection: logSel.value,
    evidence: [{ label: $t('选中日志'), value: logSel.value.slice(0, 300) }] })
}
function askAiLogs() {
  const a = containerSceneActions.value.find(x => x.key === 'ask-ai-logs')
  if (a) dispatchSceneIntent(a.intent)
}
async function openVolumeInFiles(e) {
  const sub = volDlg.value.path ? volDlg.value.path + '/' + e.name : e.name
  const hostPath = (volDlg.value.mountpoint || '') + '/' + sub
  const assets = await loadAssets().catch(() => [])
  const ssh = assets.find(a => a.kind === 'ssh'
    && a.host && a.host === (props.asset?.host || rawOf(props.asset).host))
  if (!ssh) {
    errMsg.value = $t('没有同主机（{0}）的 SSH 连接，无法在文件浏览器打开卷路径 {1}；请先添加该主机的 SSH 连接',
      [props.asset?.host || '-', hostPath])
    return
  }
  volDlg.value.open = false
  dispatchSceneIntent({ kind: 'open-files', mode: 'execute',
    source: { module: 'docker-volume', label: $t('数据卷 {0}', [volDlg.value.name]) },
    target: { assetId: ssh.id, path: e.dir ? hostPath
      : hostPath.split('/').slice(0, -1).join('/') },
    payload: { readOnly: true, highlightPath: hostPath } })
}
function volumeToTransfer(e) {
  const sub = volDlg.value.path ? volDlg.value.path + '/' + e.name : e.name
  const hostPath = (volDlg.value.mountpoint || '') + '/' + sub
  dispatchSceneIntent({ kind: 'open-transfer', mode: 'execute',
    source: { module: 'docker-volume', label: $t('数据卷 {0}', [volDlg.value.name]) },
    target: { assetId: props.asset?.raw?.id ?? props.asset?.id },
    payload: { volumePath: hostPath, note: $t('大文件 {0} 请经同主机 SSH/SFTP 传输下载', [hostPath]) } })
  notice.value = $t('已打开传输面板：大文件 {0} 请经同主机 SSH/SFTP 下载', [hostPath])
}
// 监控/搜索跳入：open-conn 带 containerId 定位容器详情/日志
function applyDockerIntent(intent) {
  const cid = intent?.target?.containerId
  if (!cid) return false
  const c = containerList.value.find(x => String(x.id) === String(cid)
    || x.name === cid || String(x.id).startsWith(String(cid)))
  if (!c) {
    errMsg.value = $t('容器 {0} 不存在或已删除，停留在容器列表', [cid])
    tab.value = 'containers'; mode.value = 'list'
    return true
  }
  if (intent.payload?.containerTab === 'log') { mode.value = 'detail'; openLog(c) }
  else openContainerDetail(c)
  return true
}
function onDockerIntent(e) {
  const intent = e.detail?.intent
  if (!intent || String(intent.target?.assetId)
      !== String(props.asset?.raw?.id ?? props.asset?.id)) return
  if (applyDockerIntent(intent)) e.detail.ack?.()
}
onMounted(() => {
  addEventListener('lmdesk:intent', onDockerIntent)
  const pending = takePendingIntent({ kinds: ['open-conn'],
    assetId: props.asset?.raw?.id ?? props.asset?.id })
  if (pending?.target?.containerId && markIntentConsumed(pending.id))
    nextTick(() => applyDockerIntent(pending))
})
onUnmounted(() => removeEventListener('lmdesk:intent', onDockerIntent))
// ---- Canvas 列表网格（列定义见 docker-grid.js） ----
const { dockerGridRows, dockerSelIdx, dockerGridCols, onDockerRowClick, onDockerRowDblClick } = useDockerGrid({ sorted, tab, filteredContainers, filteredImages, filteredVolumes, filteredNetworks, checked, selectedImage, selRow, relatedCount, openMenu, ctxActionImage, rowClick, openContainerDetail, openImageDetail, openVolumeBrowse, inspectNetwork, diagnoseContainer })

</script>
<style scoped src="./docker-view.css"></style>
