<template>
  <div class="redis-view">
    <div v-if="errMsg" class="err-bar">{{ errMsg }}
      <ConnFailureNextSteps :asset="props.asset" :error="errMsg" /></div>

    <!-- 列表（参考实现：工具栏 + 键网格） -->
    <template v-if="mode === 'list'">
      <div class="toolbar">
        <button class="tb-btn teal" @click="refreshKeys"><v-icon size="15">mdi-table-refresh</v-icon>{{ $t('刷新') }}</button>
        <button class="tb-btn blue" @click="searchSettings = false; addOpen = true"><v-icon size="15">mdi-plus</v-icon>{{ $t('添加') }}</button>
        <button class="tb-btn" :title="$t('按内存大小分析大 key')" @click="bigKeysOpen = true"><v-icon size="15">mdi-chart-bar</v-icon>{{ $t('大 key 分析') }}</button>
        <span class="tb-status">{{ statusText }}<span v-if="notice" class="notice"> · {{ notice }}</span></span>
        <span class="spacer"></span>
        <div class="search-wrap">
          <input ref="searchInput" v-model="keyword" class="lm-input search" :placeholder="searchMode === 'fuzzy' ? $t('关键字模糊匹配') : $t('模式匹配,例:*xxx*')" @keyup.enter="doSearch">
          <button class="search-mode" :title="searchMode === 'fuzzy' ? $t('当前模式:关键字模糊匹配，点击切换模式匹配') : $t('当前模式:模式匹配，点击切换关键字模糊匹配')"
                  @click="searchMode = searchMode === 'fuzzy' ? 'pattern' : 'fuzzy'"><v-icon size="14">{{ searchMode === 'fuzzy' ? 'mdi-creation' : 'mdi-asterisk' }}</v-icon></button>
        </div>
        <span class="vline"></span>
        <span class="muted">{{ $t('每页') }}</span>
        <input v-model.number="pageSize" type="number" min="1" class="page-size mono" @change="page = 1">
        <span class="muted">{{ $t('条') }}</span>
        <button class="lm-icon-btn sm" :title="$t('上一页')" :disabled="page <= 1" @click="page--"><v-icon size="15">mdi-chevron-left</v-icon></button>
        <button class="lm-icon-btn sm" :title="$t('下一页')" :disabled="page >= totalPage && !(real && hasMore)" @click="nextPage"><v-icon size="15">mdi-chevron-right</v-icon></button>
        <button class="lm-icon-btn sm" :title="$t('搜索设置：') + (scanMode === 'fast' ? $t('快速搜索') : $t('安全搜索'))" @click.stop="openGear"><v-icon size="16">mdi-cog-outline</v-icon></button>
      </div>
      <div class="grid-wrap cg-host" @contextmenu.prevent="openKeyMenu($event, null)">
        <CanvasGrid :columns="keyGridCols" :rows="pageRows" header-bg="card" :row-height="35" :header-height="27"
          :header-divider-inset="5" :cell-pad="8" :sortable="false" :selected-indexes="keySelIdx"
          :empty-text="loading ? $t('加载中…') : $t('暂无数据')"
          @row-click="(row, i, e) => rowClick(e, row)"
          @row-dblclick="row => row.kind === 'key' && openDetail(row.k)"
          @row-contextmenu="(row, i, e) => openKeyMenu(e, row)" />
        <button v-if="real && hasMore" class="lm-btn load-more" :disabled="loading" @click="loadKeys(false)">{{ $t('加载更多') }}</button>
      </div>
    </template>

    <!-- 键详情（参考实现：双击键开新页签，顶部键名条 + TTL 倒计时 + 刷新/复制/删除） -->
    <template v-else-if="mode === 'detail' && current">
      <div class="detail-top">
        <span class="type-chip" :style="{ background: (typeChip[current.type] || typeChip.none)[0], color: (typeChip[current.type] || typeChip.none)[1] }">{{ current.type }}</span>
        <input v-model="renameTo" class="lm-input mono key-name" @keyup.enter="doRename">
        <button v-if="renameTo !== current.key" class="lm-btn sm-btn" @click="doRename">{{ $t('保存重命名') }}</button>
        <button class="ttl-box mono" :title="$t('设置TTL')" @click="openTtl(current)">{{ ttlCountdown }}</button>
        <span class="detail-actions">
          <button class="lm-icon-btn" :title="$t('刷新')" @click="selectKey(current)"><v-icon size="16" color="#2E9E8B">mdi-refresh</v-icon></button>
          <button class="lm-icon-btn" :title="$t('复制值')" @click="copyText(valueText)"><v-icon size="16" color="#2E9E8B">mdi-content-copy</v-icon></button>
          <button class="lm-icon-btn" :title="$t('删除')" @click="askDelete([current.key])"><v-icon size="16" color="#D64545">mdi-delete-outline</v-icon></button>
        </span>
      </div>
      <div class="detail-meta">
        <span class="muted">TTL：<b>{{ ttlText(current.ttl) }}</b></span>
        <span class="muted">{{ $t('大小 {0}', [current.size]) }}</span>
        <label class="auto-refresh"><input type="checkbox" v-model="autoRefresh"> {{ $t('自动刷新{0}', [autoRefresh ? ':5s' : '']) }}</label>
        <button v-if="collectionHasMore" class="lm-btn sm-btn" @click="loadMoreCollection">{{ $t('加载更多成员') }} ({{ collectionLoaded }}/{{ collectionTotal }})</button>
        <button v-if="exporting" class="lm-btn sm-btn" @click="cancelExport">{{ $t('取消导出') }}</button>
        <span v-if="notice" class="notice">{{ notice }}</span>
      </div>
      <div class="detail-body">
        <template v-if="current.type === 'string'">
          <div class="fmt-row"><span class="muted">{{ $t('值（Blob）') }}</span>
            <select v-model="blobFormat" class="lm-input blob-fmt" @change="loadBlob()">
              <option value="auto">{{ $t('自动识别') }}</option>
              <option v-for="f in BLOB_FORMATS" :key="f.v" :value="f.v">{{ f.label }}</option>
            </select>
            <span v-if="blobDetected" class="muted small">{{ $t('识别为 {0} · {1} 字节', [blobLabel(blobDetected), blobSize]) }}</span>
            <span class="spacer"></span>
            <button class="lm-btn sm-btn" @click="formatBlobText">{{ $t('格式化') }}</button>
            <button class="lm-btn sm-btn" @click="compactBlobText">{{ $t('压缩') }}</button>
          </div>
          <div v-if="blobErr" class="err">{{ blobErr }}</div>
          <textarea v-model="blobText" class="lm-input mono value-editor" spellcheck="false"
                    :placeholder="blobLoading ? $t('正在按格式读取…') : ''"></textarea>
          <div class="muted small">{{ blobHint }}</div>
        </template>
        <template v-else-if="current.type === 'hash'">
          <div class="fmt-row"><span class="muted">{{ $t('字段 Blob') }}</span>
            <select v-model="blobField" class="lm-input blob-fmt">
              <option value="">{{ $t('选择字段') }}</option>
              <option v-for="r in hashRows" :key="r.field" :value="r.field">{{ r.field }}</option>
            </select>
            <button class="lm-btn sm-btn" :disabled="!blobField" @click="openHashBlob">{{ $t('格式查看/编辑') }}</button>
          </div>
          <div class="kv-grid" :style="{height: kvH(hashRows.length)+'px'}">
            <CanvasGrid :columns="hashCols" :rows="hashRows" bordered editable :sortable="false"
              :header-height="30" :row-height="32" :cell-pad="6"
              @cell-edit="onHashEdit" @cell-click="(r,i,e,ci)=>ci===2&&hashRows.splice(i,1)" /></div>
          <button class="lm-btn" @click="hashRows.push({ field: '', value: '' })"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加字段') }}</button>
        </template>
        <template v-else-if="current.type === 'list' || current.type === 'set'">
          <div class="kv-grid" :style="{height: kvH(members.length)+'px'}">
            <CanvasGrid :columns="memberCols" :rows="memberRows" bordered editable :sortable="false"
              :header-height="30" :row-height="32" :cell-pad="6"
              @cell-edit="onMemberEdit" @cell-click="(r,i,e,ci)=>ci===2&&members.splice(i,1)" /></div>
          <button class="lm-btn" @click="members.push('')"><v-icon size="14">mdi-plus</v-icon>{{ current.type === 'list' ? $t('尾部添加') : $t('添加成员') }}</button>
        </template>
        <template v-else-if="current.type === 'stream'">
          <div class="fmt-row"><span class="muted">{{ $t('条目（XRANGE 最近 {0} 条）', [streamCount]) }}</span>
            <span class="stream-tools">
              <input v-model.number="streamCount" type="number" min="1" max="1000" class="lm-input stream-count" :title="$t('读取条数')">
              <button class="lm-btn sm-btn" :disabled="streamLoading" @click="loadStream(current)"><v-icon size="13">mdi-refresh</v-icon>{{ streamLoading ? $t('读取中…') : $t('刷新') }}</button>
            </span></div>
          <div v-if="streamErr" class="err">{{ streamErr }}</div>
          <div class="kv-grid" :style="{height: kvH(streamEntries.length)+'px'}">
            <CanvasGrid :columns="streamCols" :rows="streamEntries" bordered :sortable="false"
              :header-height="30" :row-height="32" :cell-pad="6"
              :empty-text="streamLoading ? $t('读取中…') : $t('暂无条目')"
              @cell-click="(r,i,e,ci)=>ci===2&&deleteStreamEntry(r)" /></div>
          <div class="stream-add">
            <input v-model="streamNewField" class="lm-input mono" :placeholder="$t('字段名')">
            <input v-model="streamNewValue" class="lm-input mono" :placeholder="$t('字段值')" @keyup.enter="addStreamEntry">
            <button class="lm-btn" @click="addStreamEntry"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加条目（XADD）') }}</button>
          </div>
        </template>
        <template v-else-if="current.type === 'zset'">
          <div class="kv-grid" :style="{height: kvH(zsetRows.length)+'px'}">
            <CanvasGrid :columns="zsetCols" :rows="zsetRows" bordered editable :sortable="false"
              :header-height="30" :row-height="32" :cell-pad="6"
              @cell-edit="onZsetEdit" @cell-click="(r,i,e,ci)=>ci===2&&zsetRows.splice(i,1)" /></div>
          <button class="lm-btn" @click="zsetRows.push({ member: '', score: 0 })"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加成员') }}</button>
        </template>
        <template v-else>
          <div v-if="inspectLoading" class="muted">{{ $t('正在读取类型信息（TYPE / OBJECT ENCODING / DUMP）…') }}</div>
          <template v-else-if="inspect">
            <div class="kv-grid" style="height:64px">
              <CanvasGrid :columns="inspectCols" :rows="inspectRows" bordered hide-header :sortable="false"
                :row-height="32" :cell-pad="8" /></div>
            <div v-if="inspect.debug_object" class="mono muted small debug-line">DEBUG OBJECT：{{ inspect.debug_object }}</div>
            <template v-if="inspect.preview !== null && inspect.preview !== undefined">
              <div class="fmt-row"><span class="muted">{{ inspect.preview_command }} {{ $t('预览') }}{{ inspect.editable ? $t('（可编辑，保存走 JSON.SET）') : '' }}</span></div>
              <textarea v-if="inspect.editable" v-model="jsonText" class="lm-input mono value-editor" spellcheck="false"></textarea>
              <pre v-else class="mono preview-box">{{ typeof inspect.preview === 'string' ? inspect.preview : JSON.stringify(inspect.preview, null, 2) }}</pre>
            </template>
            <div v-if="inspect.preview_error" class="err">{{ $t('{0} 读取失败：{1}', [inspect.preview_command, inspect.preview_error]) }}</div>
            <div class="muted small">{{ inspect.edit_hint }}</div>
          </template>
          <div v-else class="muted">{{ $t('模块类型 {0}：点击键后自动读取类型信息', [current.type]) }}</div>
        </template>
      </div>
      <div class="detail-foot">
        <span class="spacer"></span>
        <button class="lm-btn" @click="selectKey(current)">{{ $t('撤销') }}</button>
        <button class="lm-btn primary" @click="saveValue"><v-icon size="14">mdi-content-save-outline</v-icon>{{ $t('保存') }}</button>
      </div>
    </template>

    <!-- 控制台 -->
    <div v-else-if="mode === 'console'" class="console">
      <div class="console-head"><span><v-icon size="15">mdi-console</v-icon> {{ $t('Redis 控制台 · db{0}', [db]) }}</span>
        <button class="lm-icon-btn" :title="$t('清空')" @click="consoleLines = []"><v-icon size="14">mdi-trash-can-outline</v-icon></button>
      </div>
      <div ref="consoleBody" class="console-body mono">
        <div v-for="(l, i) in consoleLines" :key="i" :class="l.kind">{{ l.text }}
          <button v-if="l.kind === 'err'" class="lm-btn ghost sm-btn"
            @click="askAiConsoleError(i)">
            <v-icon size="13">mdi-creation-outline</v-icon>{{ $t('问 AI') }}</button>
        </div>
      </div>
      <div class="console-input">
        <span class="mono prompt">{{ eff.host }}:{{ eff.port }}[{{ db }}]&gt;</span>
        <input v-model="cmd" class="mono" :placeholder="$t('输入命令，如 GET session:9f31ac / TTL lock:pay:10001 / PING')" @keyup.enter="runCmd" @keyup.up="historyUp">
      </div>
    </div>

    <!-- 搜索设置（参考实现齿轮弹层） -->
    <div v-if="searchSettings" class="gear-pop lm-card" @click.stop>
      <div class="gear-head">{{ $t('搜索设置') }}<button class="lm-icon-btn sm" @click="searchSettings = false"><v-icon size="14">mdi-close</v-icon></button></div>
      <div class="gear-body">
        <div class="gear-label">{{ $t('搜索方式') }}</div>
        <div class="gear-radios">
          <label><input type="radio" value="safe" v-model="gearDraft.scanMode"> {{ $t('安全搜索') }}</label>
          <label><input type="radio" value="fast" v-model="gearDraft.scanMode"> {{ $t('快速搜索') }}</label>
        </div>
        <div class="muted small">{{ gearDraft.scanMode === 'fast' ? $t('Lua 扫描更快，但可能阻塞数据库。') : $t('分批扫描，降低对数据库的影响，但搜索速度会更慢。') }}</div>
        <div class="gear-label">{{ $t('最大扫描批次') }}</div>
        <input v-model.number="gearDraft.maxBatches" type="number" min="1" class="lm-input mono">
        <div class="muted small">{{ $t('默认 512，需为正整数。') }}</div>
        <div class="small">{{ $t('最大搜索深度：约 {0}万 个 key', [Math.round((gearDraft.maxBatches || 512) * 5000 / 10000)]) }}</div>
      </div>
      <div class="gear-foot">
        <button class="tb-btn" @click="searchSettings = false">{{ $t('取消') }}</button>
        <button class="tb-btn blue" @click="applyGear">{{ $t('应用') }}</button>
      </div>
    </div>

    <!-- 显示的数据库（参考实现连接行 … 弹层） -->
    <div v-if="dbPop" class="db-pop lm-card" :style="{ left: dbPop.x + 'px', top: dbPop.y + 'px' }" @click.stop>
      <div class="db-pop-title">{{ $t('显示的数据库') }}</div>
      <div class="db-pop-search">
        <div class="search-wrap grow"><v-icon size="14" class="search-ico">mdi-magnify</v-icon>
          <input v-model="dbPopFilter" class="lm-input search" placeholder=""></div>
        <label class="db-all"><input type="checkbox" :checked="visibleDbs.size === dbs.length"
          @change="visibleDbs = $event.target.checked ? new Set(dbs.map(d => d.index)) : new Set([db])"> {{ $t('全部') }}</label>
      </div>
      <div class="db-pop-list">
        <label v-for="d in dbs.filter(d => !dbPopFilter || ('db' + d.index).includes(dbPopFilter))" :key="d.index" class="db-pop-row">
          <input type="checkbox" :checked="visibleDbs.has(d.index)" @change="toggleVisibleDb(d.index)"> db{{ d.index }}
          <span class="muted">{{ d.keys }}</span>
        </label>
      </div>
    </div>

    <!-- 右键菜单 -->
    <div v-if="ctxMenu" class="lm-menu" :style="{ left: ctxMenu.x + 'px', top: ctxMenu.y + 'px' }" @click.stop>
      <template v-for="(m, i) in ctxMenu.items" :key="i">
        <div v-if="m.sep" class="menu-sep"></div>
        <div v-else class="mi" :class="{ disabled: m.disabled }"
          :title="m.disabled && m.reason ? $t(m.reason) : undefined"
          @click="!m.disabled && ctxAction(m.action)">
          <v-icon v-if="m.icon" size="15">{{ m.icon }}</v-icon><span>{{ m.label }}</span>
          <span v-if="m.hotkey" class="mi-hotkey">{{ m.hotkey }}</span>
        </div>
      </template>
    </div>

    <input ref="importFileRef" type="file" accept=".json,application/json" style="display:none" @change="onImportFile">

    <!-- 创建 Key（参考实现弹窗形态） -->
    <LmDialog v-model="addOpen" :title="$t('创建 Key')" :width="700">
      <div class="add-key-row">
        <label class="add-key-label">{{ $t('键') }} <span class="add-key-input"><input v-model="newKey.name" class="lm-input mono" placeholder="">
            <select v-model="newKey.type" class="add-type mono"><option>string</option><option>hash</option><option>list</option><option>set</option><option>zset</option></select></span>
        </label>
      </div>
      <div class="fmt-tabs center"><button class="on">{{ $t('文本') }}</button><button disabled :title="$t('值按文本写入，JSON 请直接粘贴')">JSON</button></div>
      <textarea v-model="newKey.value" class="lm-input mono value-editor add-editor" spellcheck="false"
                :placeholder="newKey.type === 'string' ? '' : newKey.type === 'hash' ? $t('填 JSON 对象，如 {&quot;name&quot;:&quot;张三&quot;}') : $t('每行一个成员')"></textarea>
      <LmField :label="$t('过期时间（秒，-1 永久）')"><input v-model.number="newKey.ttl" type="number" class="lm-input"></LmField>
      <template #footer>
        <button class="tb-btn orange" @click="addOpen = false">{{ $t('关闭') }}</button>
        <button class="tb-btn blue" :disabled="!newKey.name.trim()" @click="doAdd">{{ $t('创建') }}</button>
      </template>
    </LmDialog>

    <LmDialog v-model="hashBlobOpen" :title="$t('字段 Blob · ') + blobField" :width="720">
      <div class="fmt-row"><span class="muted">{{ $t('格式') }}</span>
        <select v-model="blobFormat" class="lm-input blob-fmt" @change="loadBlob(blobField)">
          <option value="auto">{{ $t('自动识别') }}</option>
          <option v-for="f in BLOB_FORMATS" :key="f.v" :value="f.v">{{ f.label }}</option>
        </select>
        <span v-if="blobDetected" class="muted small">{{ $t('识别为 {0} · {1} 字节', [blobLabel(blobDetected), blobSize]) }}</span>
      </div>
      <div v-if="blobErr" class="err">{{ blobErr }}</div>
      <textarea v-model="blobText" class="lm-input mono value-editor" spellcheck="false" rows="14"></textarea>
      <div class="muted small">{{ blobHint }}</div>
      <template #footer>
        <button class="lm-btn" @click="hashBlobOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" @click="saveHashBlob">{{ $t('保存回写') }}</button>
      </template>
    </LmDialog>

    <LmDialog v-model="fillOpen" :title="$t('填充值')" :width="520">
      <LmField :label="$t('键')"><input :value="fillTarget?.key" class="lm-input mono" readonly></LmField>
      <LmField :label="$t('值')"><textarea v-model="fillValue" class="lm-input mono" rows="5"></textarea></LmField>
      <template #footer>
        <button class="lm-btn" @click="fillOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" @click="doFill">{{ $t('确定') }}</button>
      </template>
    </LmDialog>

    <LmDialog v-model="ttlOpen" :title="$t('设置TTL')" :width="440">
      <LmField :label="$t('键')"><input :value="ttlTarget?.key" class="lm-input mono" readonly></LmField>
      <LmField :label="$t('预设')"><div class="ttl-presets">
        <button v-for="p in ttlPresets" :key="p.label" class="lm-btn" :class="{ primary: ttlSeconds === p.value }" @click="ttlSeconds = p.value">{{ p.label }}</button>
      </div></LmField>
      <LmField :label="$t('自定义（秒）')"><input v-model.number="ttlSeconds" type="number" class="lm-input"></LmField>
      <LmField :label="$t('过期时间')"><input v-model="ttlAt" type="datetime-local" class="lm-input"></LmField>
      <div v-if="ttlError" class="err">{{ ttlError }}</div>
      <template #footer>
        <button class="lm-btn" @click="ttlOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn primary" @click="doSetTtl">{{ $t('确定') }}</button>
      </template>
    </LmDialog>

    <RedisBigKeys ref="bigKeysRef" v-model="bigKeysOpen" :real="real" :db="db" :raw-asset="rawAsset" :mock-keys="keys" :asset="props.asset"
      @open-key="openBigKey" @delete-key="deleteBigKey" />

    <LmDialog v-model="deleteOpen" :title="$t('确认是否删除')" :width="420">
      <p class="confirm-text">{{ $t('确认是否删除:') }}{{ deleteTargets.length > 1 ? deleteTargets[0] + $t('等') + deleteTargets.length + $t('项') : deleteTargets[0] }}</p>
      <template #footer>
        <button class="lm-btn" @click="deleteOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn danger" @click="doDelete">{{ $t('删除') }}</button>
      </template>
    </LmDialog>

    <LmDialog v-model="clearOpen" :title="$t('确认是否清空数据库?')" :width="440">
      <p class="confirm-text">{{ $t('此操作将导致数据全部删除，请谨慎操作') }}</p>
      <LmField :label="$t('请输入:\'DB') + db + $t('\',确认删除')"><input v-model="clearText" class="lm-input mono"></LmField>
      <template #footer>
        <button class="lm-btn" @click="clearOpen = false">{{ $t('取消') }}</button>
        <button class="lm-btn danger" :disabled="clearText !== 'DB' + db" @click="doClear">{{ $t('清空 DB{0}', [db]) }}</button>
      </template>
    </LmDialog>
  </div>
</template>

<script setup>
import { friendlyError } from '../../utils/errors.js'
import { ref, reactive, computed, nextTick, onMounted, onUnmounted, watch } from 'vue'
import LmDialog from '../shared/LmDialog.vue'
import LmField from '../shared/LmField.vue'
import CanvasGrid from '../shared/CanvasGrid.vue'
import RedisBigKeys from './RedisBigKeys.vue'
import ConnFailureNextSteps from '../shared/ConnFailureNextSteps.vue'
import { crossModuleMenuItems, redisConsoleErrorIntent } from '../../scene-actions2.js'
import { dispatchSceneIntent } from '../../app-intent.js'
import { redisKeys } from '../../mock/data.js'
import { isReal, rawOf, fmtCell } from '../../api/real.js'
import { redisScan, redisSet, dbExecute, dbMetadata, redisInspectUnknown } from '../../api/tauri.js'
import { redisScanMode } from '../../api/remote-ext.js'
import { t as $t } from '../../locales/index.js'
import { useRedisBlob } from './redis-blob.js'
import { useRedisKeyOps } from './redis-key-ops.js'
import { useRedisDialogs } from './redis-dialogs.js'
import { useRedisConsole } from './redis-console.js'
import { useRedisGrid } from './redis-grid.js'
import { takePendingDbNav, clearPendingDbNav } from '../../api/tools.js'
import { takePendingIntent, markIntentConsumed } from '../../app-intent.js'

const props = defineProps({ asset: Object, preview: Boolean })
const real = computed(() => isReal(props.asset))
const eff = computed(() => props.asset?.type === 'Redis'
  ? { name: $t(props.asset.name), host: props.asset.host || rawOf(props.asset).host || '-', port: props.asset.port || rawOf(props.asset).port || 6379 }
  : { name: $t('缓存 Redis'), host: '192.168.1.12', port: 6379 })
const typeChip = { string:['#E3EEFC','#3671E8'], hash:['#F0E6FA','#8E44AD'], list:['#FBE7E7','#D64545'], set:['#E2F4E9','#2E9E5B'], zset:['#FBF0DC','#C47B12'], stream:['#E3EEFC','#3671E8'], dir:['#FBF0DC','#C47B12'], none:['#EEE','#999'] }

const connected = ref(true)
const errMsg = ref(''); const loading = ref(false)
const cursor = ref(0); const hasMore = ref(false)
const memText = ref($t('128.4 / 512 MB · 连接 23'))
// 真连接当前 DB：raw 的 extra.db / database 决定初始库，切换时克隆 raw 改这两个字段
function initialDb() {
  const r = rawOf(props.asset) || {}
  const v = r.extra?.db ?? r.extra?.db_index ?? parseInt(String(r.database ?? '').replace(/^db/i, ''), 10)
  return Number.isFinite(v) ? v : 0
}
const db = ref(0)
function rawAsset() {
  const r = rawOf(props.asset) || {}
  return { ...r, database: String(db.value), extra: { ...(r.extra || {}), db: db.value } }
}
function fail(e) { errMsg.value = $t('错误：') + friendlyError(e); notice.value = '' }
function sim(label) { notice.value = label + $t('（模拟）') }
// dbExecute 走 Redis 驱动 execute：逐行解析命令（支持引号），故参数需引号转义
/** B14: 保留换行/回车为转义，避免改写未修改字段 */
const q = (s) => '"' + String(s).replace(/\\/g, '\\\\').replace(/"/g, '\\"').replace(/\r/g, '\\r').replace(/\n/g, '\\n') + '"'
const lastQueryTruncated = ref(false)
async function execLines(lines, opts = {}) {
  lastQueryTruncated.value = false
  const res = await dbExecute(rawAsset(), lines.join('\n'), { entrypoint: 'redis', ...opts })
  if (Array.isArray(res) && res.some(r => r?.truncated)) lastQueryTruncated.value = true
  return (res || []).map(r => (r.rows || []).map(row => row[0]))
}
const fmtBytes = (n) => n == null || isNaN(n) ? '-' : n < 1024 ? n + ' B' : n < 1048576 ? (n / 1024).toFixed(1) + ' KB' : (n / 1048576).toFixed(1) + ' MB'
const dbs = ref(Array.from({ length: 16 }, (_, i) => ({ index: i, keys: real.value ? 0 : [12, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0][i] })))
const memPct = ref(real.value ? 0 : 25)
const keys = ref(real.value ? [] : redisKeys.map(k => ({ ...k })).concat([
  { key: 'cache:product:detail:8642', type: 'string', ttl: 1800, size: '6.3 KB' },
  { key: 'user:token:5002', type: 'string', ttl: 7200, size: '512 B' },
  { key: 'order:status:10001', type: 'string', ttl: -1, size: '128 B' },
  { key: 'stats:uv:20261220', type: 'zset', ttl: 90000, size: '64 KB' },
]))
const values = reactive(real.value ? {} : {
  'session:9f31ac': JSON.stringify({ userId: 5001, loginAt: '2026-12-20 12:03:11', ip: '192.168.1.55', device: 'iPhone' }, null, 2),
  'lock:pay:10001': 'worker-3:9f31ac',
  'cache:home:banner': $t('[{"id":1,"title":"冬日大促","img":"/banner/winter.png"},{"id":2,"title":"新人专享","img":"/banner/new.png"}]'),
})
const keyword = ref(''); const searchMode = ref('fuzzy'); const scanMode = ref('fast'); const maxBatches = ref(512)
const searchSettings = ref(false)
const checked = ref(new Set()); const page = ref(1); const pageSize = ref(10000)
const current = ref(null); const renameTo = ref(''); const autoRefresh = ref(false)
// ---- Blob 格式查看/编辑（见 redis-blob.js，调用在 notice 定义之后） ----

const stringValue = ref(''); const hashRows = ref([]); const members = ref([]); const zsetRows = ref([])
const streamEntries = ref([]); const streamCount = ref(50); const streamLoading = ref(false); const streamErr = ref('')
const streamNewField = ref(''); const streamNewValue = ref('')
const inspect = ref(null); const inspectLoading = ref(false); const jsonText = ref('')
async function loadInspect(k) {
  inspect.value = null; inspectLoading.value = true
  try {
    const r = await redisInspectUnknown(rawAsset(), k.key)
    inspect.value = r
    if (r?.editable) jsonText.value = typeof r.preview === 'string' ? r.preview : JSON.stringify(r.preview, null, 2)
    if (r?.memory_bytes != null) k.size = fmtBytes(r.memory_bytes)
  } catch (e) { fail(e) } finally { inspectLoading.value = false }
}
async function addStreamEntry() {
  const k = current.value; if (!k) return
  const f = streamNewField.value.trim()
  if (!f) { notice.value = $t('请填写字段名'); return }
  if (!real.value) {
    streamEntries.value.push({ id: Date.now() + '-0', fields: [[f, streamNewValue.value]] })
    streamNewField.value = ''; streamNewValue.value = ''; notice.value = $t('条目已添加（模拟）'); return
  }
  errMsg.value = ''
  try {
    await execLines(['XADD ' + q(k.key) + ' * ' + q(f) + ' ' + q(streamNewValue.value)])
    streamNewField.value = ''; streamNewValue.value = ''
    notice.value = $t('条目已添加')
    await loadStream(k)
  } catch (e) { fail(e) }
}
async function deleteStreamEntry(e) {
  const k = current.value; if (!k) return
  if (!real.value) { streamEntries.value = streamEntries.value.filter(x => x.id !== e.id); notice.value = $t('条目已删除（模拟）'); return }
  errMsg.value = ''
  try {
    await execLines(['XDEL ' + q(k.key) + ' ' + e.id])
    notice.value = $t('条目已删除')
    await loadStream(k)
  } catch (err) { fail(err) }
}
const exporting = ref(false); const importing = ref(false); const importFileRef = ref(null)
const notice = ref('')
const showConsole = ref(false); const cmd = ref(''); const consoleLines = ref([{ kind: 'sys', text: $t('已连接 Redis 7.2.4 · 输入 PING 测试') }])
const consoleBody = ref(null); const cmdHistory = ref([])

const { BLOB_FORMATS, blobFormat, blobDetected, blobText, blobSize, blobErr, blobLoading, blobField, hashBlobOpen, blobLabel, blobHint, loadBlob, saveBlob, formatBlobText, compactBlobText, openHashBlob, saveHashBlob } = useRedisBlob({ current, real, values, rawAsset, fmtBytes, notice, stringValue, hashRows, selectKeyReal: (...a) => selectKeyReal(...a) })
const scannedKeyword = ref(null)
const filtered = computed(() => {
  if (!keyword.value) return keys.value
  if (real.value && keyword.value === scannedKeyword.value) return keys.value // 已由服务端 SCAN 模式过滤
  if (searchMode.value === 'pattern') {
    const re = new RegExp('^' + keyword.value.replace(/[.+^${}()|[\]\\]/g, '\\$&').replace(/\*/g, '.*').replace(/\?/g, '.') + '$')
    return keys.value.filter(k => re.test(k.key))
  }
  return keys.value.filter(k => k.key.toLowerCase().includes(keyword.value.toLowerCase()))
})
const totalPage = computed(() => Math.max(1, Math.ceil(filtered.value.length / pageSize.value)))
const valueText = computed(() => current.value?.type === 'string' ? stringValue.value
  : current.value?.type === 'stream' ? JSON.stringify(streamEntries.value, null, 2)
  : JSON.stringify(hashRows.value.length ? hashRows.value : members.value.length ? members.value : zsetRows.value))

function ttlText(ttl) {
  if (ttl == null) return $t('未知')
  if (ttl === -2) return $t('不存在')
  if (ttl === -1) return $t('永久')
  if (ttl === 0) return $t('已过期')
  if (ttl < 60) return ttl + $t(' 秒')
  if (ttl < 3600) return Math.floor(ttl / 60) + $t(' 分 ') + (ttl % 60) + $t(' 秒')
  if (ttl < 86400) return Math.floor(ttl / 3600) + $t(' 时 ') + Math.floor((ttl % 3600) / 60) + $t(' 分')
  return Math.floor(ttl / 86400) + $t(' 天 ') + Math.floor((ttl % 86400) / 3600) + $t(' 时')
}
function scanPattern() {
  const kw = keyword.value.trim()
  if (!kw) return '*'
  return searchMode.value === 'pattern' ? kw : '*' + kw + '*'
}
async function loadKeys(reset) {
  if (!real.value || loading.value || !connected.value) return
  loading.value = true; errMsg.value = ''
  try {
    if (reset) scannedKeyword.value = keyword.value
    // 扫描模式真传参：fast=COUNT 1000 无节流，safe=COUNT 100+节流；游标续扫增量渲染
    let next, batch
    if (real.value) {
      const r = await redisScanMode(rawAsset(), scanPattern(), reset ? 0 : cursor.value, scanMode.value)
      next = r.cursor; batch = r.keys
    } else {
      ;[next, batch] = await redisScan(rawAsset(), scanPattern(), reset ? 0 : cursor.value, 512)
    }
    cursor.value = next; hasMore.value = next !== 0
    const fresh = (batch || []).filter(k => reset || !keys.value.some(x => x.key === k))
      .map(k => ({ key: k, type: 'unknown', ttl: null, size: '-' }))
    keys.value = reset ? fresh : keys.value.concat(fresh)
    connected.value = true
    // 类型/TTL/大小无专用批量命令，经 dbExecute 一次批量取（每键 TYPE+TTL+MEMORY USAGE）
    if (fresh.length) {
      try {
        const lines = fresh.flatMap(k => ['TYPE ' + q(k.key), 'TTL ' + q(k.key), 'MEMORY USAGE ' + q(k.key)])
        const rows = await execLines(lines)
        fresh.forEach((k, i) => {
          k.type = fmtCell(rows[i * 3]?.[0]) || 'unknown'
          const t = Number(rows[i * 3 + 1]?.[0]); k.ttl = isNaN(t) ? null : t
          const mv = rows[i * 3 + 2]?.[0]; const m = Number(mv); k.size = mv == null || isNaN(m) ? '-' : fmtBytes(m)
        })
        keys.value = [...keys.value]
      } catch { /* 元信息失败不挡键列表，类型/TTL 保持未知 */ }
    }
    if (reset) { page.value = 1; checked.value = new Set(); current.value = null; mode.value = 'list' }
  } catch (e) { connected.value = false; if (reset) { keys.value = []; current.value = null } fail(e) }
  finally { loading.value = false }
}
async function loadDbs() {
  if (!real.value) return
  try {
    const tree = await dbMetadata(rawAsset())
    const parsed = (tree || []).map(n => {
      const m = String(n.name).match(/^db(\d+)\s*·\s*(\d+)\s*keys/)
      return m ? { index: Number(m[1]), keys: Number(m[2]) } : null
    }).filter(Boolean)
    if (parsed.length) dbs.value = parsed
  } catch (e) { fail(e) }
  try {
    const rows = await execLines(['INFO memory', 'INFO clients'])
    const info = rows.flat().join('\n')
    const used = Number(info.match(/used_memory:(\d+)/)?.[1]); const max = Number(info.match(/maxmemory:(\d+)/)?.[1])
    const clients = info.match(/connected_clients:(\d+)/)?.[1]
    if (!isNaN(used)) {
      memText.value = fmtBytes(used) + (max > 0 ? ' / ' + fmtBytes(max) : '') + (clients ? $t(' · 连接 ') + clients : '')
      memPct.value = max > 0 ? Math.min(100, Math.round(used / max * 100)) : 0
    }
  } catch { memText.value = $t('内存信息未取到') }
}
function doSearch() { page.value = 1; if (real.value) loadKeys(true) }
async function nextPage() {
  if (page.value < totalPage.value) { page.value++; return }
  if (real.value && hasMore.value) { await loadKeys(false); if (page.value < totalPage.value) page.value++ }
}
let mockKeysDb0 = null
function selectDb(i) {
  if (!real.value) { if (db.value === 0) mockKeysDb0 = keys.value; keys.value = i === 0 ? (mockKeysDb0 || keys.value) : [] }
  db.value = i; page.value = 1; checked.value = new Set(); current.value = null; mode.value = 'list'; notice.value = ''
  if (real.value) loadKeys(true)
}
function refreshKeys() {
  if (real.value) { loadKeys(true).then(() => { if (!errMsg.value) notice.value = $t('键列表已刷新（已加载 ') + keys.value.length + $t(' 条）') }); return }
  notice.value = $t('键列表已刷新（') + filtered.value.length + $t(' 条）')
}
function toggleCheck(key) { const s = new Set(checked.value); s.has(key) ? s.delete(key) : s.add(key); checked.value = s }

const keyLoadEpoch = ref(0)
const { selectKeyReal, loadStream, exportData, importData, onImportFile, selectKey, doRename, saveValue, copyText, loadMoreCollection, collectionHasMore, collectionLoaded, collectionTotal, cancelExport } = useRedisKeyOps({ real, rawAsset, q, execLines, hashRows, members, zsetRows, blobFormat, loadBlob, blobErr, stringValue, notice, loadInspect, streamLoading, streamErr, streamEntries, streamCount, fail, exporting, importing, importFileRef, sim, scanPattern, db, loadKeys, loadDbs, current, renameTo, values, errMsg, saveBlob, inspect, jsonText, addStreamEntry, lastQueryTruncated, keyLoadEpoch })

const { addOpen, newKey, doAdd, ttlOpen, ttlTarget, ttlSeconds, ttlAt, ttlError, ttlPresets, openTtl, doSetTtl, deleteOpen, deleteTargets, askDelete, doDelete, clearOpen, clearText, doClear } = useRedisDialogs({ real, errMsg, rawAsset, q, execLines, loadKeys, keys, selectKey, values, notice, fail, checked, current, dbs, db, loadDbs })

// 控制台
const { runCmd, historyUp } = useRedisConsole({ cmd, cmdHistory, consoleLines, real, selectDb, execLines, loadKeys, values, keys, consoleBody })

// ---- 一比一形态：列表 / 键详情 / 控制台 + 面板 db 树同步 ----
const mode = ref('list') // list | detail | console
const bigKeysOpen = ref(false); const bigKeysRef = ref(null); let bigDeleteKey = null
function openBigKey(r) {
  bigKeysOpen.value = false
  openDetail({ key: r.key, type: r.type, ttl: r.ttl, size: r.memory == null ? '-' : fmtBytes(r.memory) })
}
function deleteBigKey(key) { bigDeleteKey = key; askDelete([key]) }
watch(deleteOpen, (v) => {
  if (!v && bigDeleteKey) {
    if (!keys.value.some(k => k.key === bigDeleteKey)) bigKeysRef.value?.removeKey(bigDeleteKey)
    bigDeleteKey = null
  }
})
const visibleDbs = ref(new Set([0, 1, 2, 3]))
const dbPop = ref(null); const dbPopFilter = ref('')
const collapsedDirs = ref(new Set())
const ctxMenu = ref(null)
const fillOpen = ref(false); const fillTarget = ref(null); const fillValue = ref('')
const gearDraft = reactive({ scanMode: 'fast', maxBatches: 512 })
function openGear() { gearDraft.scanMode = scanMode.value; gearDraft.maxBatches = maxBatches.value; searchSettings.value = !searchSettings.value }
function applyGear() {
  if (!Number.isInteger(gearDraft.maxBatches) || gearDraft.maxBatches <= 0) { notice.value = $t('最大扫描批次需为正整数'); return }
  scanMode.value = gearDraft.scanMode; maxBatches.value = gearDraft.maxBatches; searchSettings.value = false
  notice.value = $t('搜索设置已应用：') + (scanMode.value === 'fast' ? $t('快速搜索') : $t('安全搜索')) + $t(' · 批次 ') + maxBatches.value
  if (real.value) loadKeys(true)
}
const displayRows = computed(() => {
  const groups = new Map()
  for (const k of filtered.value) {
    const i = k.key.indexOf(':')
    if (i > 0) { const pre = k.key.slice(0, i); if (!groups.has(pre)) groups.set(pre, []); groups.get(pre).push(k) }
  }
  const rows = []; const emitted = new Set()
  for (const k of filtered.value) {
    const i = k.key.indexOf(':'); const pre = i > 0 ? k.key.slice(0, i) : ''
    const g = pre ? groups.get(pre) : null
    if (g && g.length >= 2) {
      if (emitted.has(pre)) continue
      emitted.add(pre)
      rows.push({ kind: 'dir', name: pre, count: g.length, key: 'dir:' + pre })
      if (!collapsedDirs.value.has(pre)) for (const c of g) rows.push({ kind: 'key', k: c, label: c.key.slice(pre.length + 1), child: true, key: c.key })
    } else rows.push({ kind: 'key', k, label: k.key, key: k.key })
  }
  return rows
})
const totalRows = computed(() => displayRows.value.length)
const pageRows = computed(() => displayRows.value.slice((page.value - 1) * pageSize.value, page.value * pageSize.value))
const statusText = computed(() => keyword.value
  ? $t('已选择 ') + checked.value.size + $t(' 个项，已匹配到 ') + totalRows.value + $t(' 条，第 ') + page.value + $t(' 页')
  : $t('已选择 ') + checked.value.size + $t(' 个项，共 ') + totalRows.value + $t(' 条，共 ') + page.value + '/' + totalPage.value + $t(' 页') + (loading.value ? $t(' · 加载中…') : ''))
function expireAt(k) {
  if (k.ttl == null || k.ttl < 0) return '-'
  const d = new Date(Date.now() + k.ttl * 1000)
  const p2 = (n) => String(n).padStart(2, '0')
  return d.getFullYear() + '-' + p2(d.getMonth() + 1) + '-' + p2(d.getDate()) + ' ' + p2(d.getHours()) + ':' + p2(d.getMinutes())
}
function valuePreview(k) {
  if (k.type !== 'string') return '-'
  const v = current.value?.key === k.key && stringValue.value ? stringValue.value : values[k.key]
  return v ? String(v).replace(/\s+/g, ' ').slice(0, 80) : '-'
}
const ttlCountdown = computed(() => {
  const t = current.value?.ttl
  if (t == null || t < 0) return '--:--:--'
  const p2 = (n) => String(n).padStart(2, '0')
  return p2(Math.floor(t / 3600)) + ':' + p2(Math.floor(t % 3600 / 60)) + ':' + p2(t % 60)
})
let lastClicked = null
function rowClick(e, row) {
  if (row.kind === 'dir') {
    const s = new Set(collapsedDirs.value); s.has(row.name) ? s.delete(row.name) : s.add(row.name); collapsedDirs.value = s; return
  }
  const k = row.k
  if (e.ctrlKey || e.metaKey) toggleCheck(k.key)
  else if (e.shiftKey && lastClicked) {
    const flat = pageRows.value.filter(r => r.kind === 'key').map(r => r.k.key)
    const a = flat.indexOf(lastClicked), b = flat.indexOf(k.key)
    if (a >= 0 && b >= 0) checked.value = new Set(flat.slice(Math.min(a, b), Math.max(a, b) + 1))
  } else checked.value = new Set([k.key])
  lastClicked = k.key; current.value = k; renameTo.value = k.key
}
function openDetail(k) { selectKey(k); checked.value = new Set([k.key]); mode.value = 'detail' }
function backToList() { mode.value = 'list' }
const KEY_MENU = [
  { label: $t('操作'), disabled: true }, { sep: true },
  { label: $t('刷新'), icon: 'mdi-refresh', hotkey: 'F5', action: 'refresh' },
  { label: $t('添加键'), icon: 'mdi-plus-box-outline', action: 'add' },
  { label: $t('删除键'), icon: 'mdi-delete-outline', hotkey: 'Backspace', action: 'delete' },
  { label: $t('复制'), icon: 'mdi-content-copy', hotkey: 'Ctrl+C', action: 'copyRow' },
  { label: $t('复制键'), icon: 'mdi-key-outline', action: 'copyKey' },
  { label: $t('复制值'), icon: 'mdi-text-box-outline', action: 'copyValue' },
  { label: $t('重命名'), icon: 'mdi-pencil-outline', hotkey: 'F2', action: 'rename' },
  { label: $t('填充值'), icon: 'mdi-format-textbox', action: 'fill' },
  { label: $t('导出'), icon: 'mdi-export', action: 'export' },
  { label: $t('导入'), icon: 'mdi-import', action: 'import' },
  { sep: true },
  { label: $t('控制台'), icon: 'mdi-console', action: 'console' },
  { label: $t('清空数据库'), icon: 'mdi-trash-can-outline', action: 'clear' },
]
function openKeyMenu(e, row) {
  if (row?.kind === 'key' && !checked.value.has(row.k.key)) { checked.value = new Set([row.k.key]); current.value = row.k; renameTo.value = row.k.key }
  const k = row?.k || current.value
  const items = [...KEY_MENU]
  if (k) {
    // 阶段 2 键右键跨模块：问 AI/建大 key 巡检/打开监控（禁用说明）
    items.push({ sep: true })
    for (const a of crossModuleMenuItems('key', { asset: props.asset, db: db.value, key: k }))
      items.push({ label: $t(a.label), icon: a.icon,
        action: 'scene:' + a.key, disabled: a.disabled, reason: a.reason })
  }
  ctxMenu.value = { x: Math.min(e.clientX, innerWidth - 240), y: Math.min(e.clientY, innerHeight - 520), k, items }
}
async function ctxAction(action) {
  const k = ctxMenu.value?.k; ctxMenu.value = null
  if (action.startsWith('scene:') && k) {
    const found = crossModuleMenuItems('key',
      { asset: props.asset, db: db.value, key: k })
      .find(a => a.key === action.slice(6))
    if (found && !found.disabled) {
      if (found.submenu) {
        const draft = found.submenu.find(d => d.key === 'bigkey-inspect')
          || found.submenu[0]
        if (draft?.intent) dispatchSceneIntent(draft.intent)
      } else if (found.intent) dispatchSceneIntent(found.intent)
    }
    return
  }
  if (action === 'refresh') refreshKeys()
  else if (action === 'add') addOpen.value = true
  else if (action === 'delete') { if (checked.value.size) askDelete([...checked.value]) }
  else if (action === 'copyRow' && k) copyText([k.key, k.type, k.ttl ?? '-', expireAt(k), k.size, valuePreview(k)].join('\t'))
  else if (action === 'copyKey' && k) copyText(k.key)
  else if (action === 'copyValue' && k) { selectKey(k); await nextTick(); copyText(valueText.value) }
  else if (action === 'rename' && k) { openDetail(k); nextTick(() => document.querySelector('.key-name')?.focus()) }
  else if (action === 'fill' && k) { fillTarget.value = k; fillValue.value = k.type === 'string' ? (values[k.key] || '') : ''; fillOpen.value = true }
  else if (action === 'export') exportData()
  else if (action === 'import') importData()
  else if (action === 'console') { showConsole.value = true; mode.value = 'console' }
  else if (action === 'clear') clearOpen.value = true
}
async function doFill() {
  const k = fillTarget.value; if (!k) return
  if (k.type !== 'string') { notice.value = $t('填充值仅支持 string 类型，当前为 ') + k.type; fillOpen.value = false; return }
  if (real.value) {
    errMsg.value = ''
    try { await redisSet(rawAsset(), k.key, fillValue.value); if (k.ttl > 0) await execLines(['EXPIRE ' + q(k.key) + ' ' + k.ttl]); notice.value = $t('填充成功') }
    catch (e) { fail(e) }
  } else { values[k.key] = fillValue.value; notice.value = $t('填充成功') }
  fillOpen.value = false
  if (current.value?.key === k.key) selectKey(k)
}
function askAiConsoleError(i) {
  const lines = consoleLines.value
  let command = ''
  for (let j = i - 1; j >= 0; j--)
    if (lines[j].kind === 'cmd') { command = lines[j].text; break }
  dispatchSceneIntent(redisConsoleErrorIntent(
    { asset: props.asset, db: db.value, command, error: lines[i].text }))
}
function toggleVisibleDb(i) {
  const s = new Set(visibleDbs.value); s.has(i) ? s.delete(i) : s.add(i); visibleDbs.value = s
}
function emitState() {
  if (!props.asset?.id) return
  const name = eff.value.name
  const label = mode.value === 'detail' && current.value ? '[' + current.value.type + ']' + current.value.key
    : mode.value === 'console' ? $t('控制台') : null
  dispatchEvent(new CustomEvent('lmdesk:db-state', { detail: {
    assetId: props.asset.id, backToList: true, moreAction: 'showDbs',
    treeRows: dbs.value.filter(d => visibleDbs.value.has(d.index) || d.index === db.value).map(d => ({
      key: 'db' + d.index, label: 'db' + d.index, icon: 'mdi-database', color: '#5B9E46', depth: 1,
      count: d.index === db.value && !real.value ? keys.value.length : d.keys, countOn: false,
      current: d.index === db.value, menu: 'db', nav: { redisDb: d.index },
    })),
    breadcrumb: [{ icon: 'mdi-database-outline', label: name }, { icon: 'mdi-database', label: 'db' + db.value },
      ...(mode.value === 'detail' && current.value ? [{ icon: 'mdi-key-outline', label: '[' + current.value.type + ']' + current.value.key }] : []),
      ...(mode.value === 'console' ? [{ icon: 'mdi-console', label: $t('控制台') }] : [])],
    tabLabel: label, tabHidden: mode.value === 'list',
  } }))
}
// 全局搜索键定位（断链修复）：db-nav 的 table=键名，db=库序号。
// 切到目标库后按精确模式扫描，命中打开键详情；键已不存在如实
// 提示并停在列表，不构造假键。
async function locateKey(name, dbRaw) {
  const idx = dbRaw == null || dbRaw === '' ? null
    : parseInt(String(dbRaw).replace(/^db/i, ''), 10)
  keyword.value = String(name).replace(/([*?\[\]\\])/g, '\\$1')
  searchMode.value = 'pattern'
  if (Number.isFinite(idx) && idx !== db.value) selectDb(idx)
  else if (real.value) await loadKeys(true)
  // selectDb 触发的 loadKeys 可能还在跑，等它结束再判定命中
  for (let i = 0; i < 50 && loading.value; i++)
    await new Promise(r => setTimeout(r, 100))
  const hit = keys.value.find(k => k.key === name)
  if (hit) { openDetail(hit); return }
  if (real.value) {
    try {
      const rows = await execLines(['TYPE ' + q(name)])
      const type = fmtCell(rows[0]?.[0])
      if (type && type !== 'none') {
        openDetail({ key: name, type, ttl: null, size: '-' }); return
      }
    } catch (e) { fail(e); return }
  }
  mode.value = 'list'; current.value = null
  notice.value = $t('键「{0}」不存在或已被删除', [name])
}
function onDbNav(e) {
  const d = e.detail; if (!d || String(d.assetId) !== String(props.asset?.id)) return
  if (d.action === 'backToList') backToList()
  else if (d.action === 'showDbs') { dbPop.value = dbPop.value ? null : { x: Math.min(d.x || 200, innerWidth - 280), y: (d.y || 200) + 6 } }
  else if (d.table) { clearPendingDbNav(d.assetId); locateKey(d.table, d.db) }
  else if (d.redisDb != null && d.redisDb !== db.value) selectDb(d.redisDb)
  else if (d.redisDb != null) backToList()
}
function onIntent(e) {
  const intent = e.detail?.intent
  if (!intent || String(intent.target?.assetId) !== String(props.asset?.id)) return
  if ((intent.kind === 'open-table' || intent.kind === 'open-conn')
      && intent.target?.table) {
    locateKey(intent.target.table, intent.target.db)
    e.detail.ack?.()
  }
}
function onViewKey(e) {
  const inInput = /INPUT|TEXTAREA|SELECT/.test(document.activeElement?.tagName || '')
  if (e.key === 'Escape') { ctxMenu.value = null; dbPop.value = null; searchSettings.value = false }
  else if (e.key === 'F5') { e.preventDefault(); refreshKeys() }
  else if (!inInput && e.key === 'Backspace' && mode.value === 'list' && checked.value.size) { e.preventDefault(); askDelete([...checked.value]) }
  else if (!inInput && e.key === 'F2' && current.value) { openDetail(current.value); nextTick(() => document.querySelector('.key-name')?.focus()) }
  else if (!inInput && (e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'c' && current.value && mode.value === 'list') copyText(current.value.key)
}
function onDocClick() { ctxMenu.value = null; dbPop.value = null }
watch([db, mode, current, dbs, visibleDbs, keys], emitState, { deep: true })
onMounted(() => { addEventListener('lmdesk:db-nav', onDbNav); addEventListener('lmdesk:intent', onIntent); addEventListener('keydown', onViewKey); addEventListener('click', onDocClick); emitState()
  const nav = takePendingDbNav(props.asset)
  if (nav?.table) locateKey(nav.table, nav.db)
  const pending = takePendingIntent({ assetId: props.asset?.id, kinds: ['open-table', 'open-conn'] })
  if (pending?.target?.table && markIntentConsumed(pending.id))
    locateKey(pending.target.table, pending.target.db) })
onUnmounted(() => { removeEventListener('lmdesk:db-nav', onDbNav); removeEventListener('lmdesk:intent', onIntent); removeEventListener('keydown', onViewKey); removeEventListener('click', onDocClick) })

let timer = null
function initReal() {
  db.value = initialDb(); keys.value = []; current.value = null
  consoleLines.value = [{ kind: 'sys', text: $t('已连接（真数据）· 输入 PING 测试') }]
  loadDbs(); loadKeys(true)
}
watch(() => props.asset?.raw?.id, (id, old) => { if (real.value && id !== old) initReal() })
onMounted(() => {
  if (real.value) initReal()
  
  let refreshTick = 0
  timer = setInterval(() => {
    keys.value.forEach(k => { if (k.ttl > 0) k.ttl-- })
    // TTL 倒数到 0 即已过期：从列表移除，不留 TTL=0 的僵尸键（全功能测试问题 5）
    const expired = keys.value.filter(k => k.ttl === 0)
    if (expired.length) {
      const gone = new Set(expired.map(k => k.key))
      keys.value = keys.value.filter(k => !gone.has(k.key))
      checked.value = new Set([...checked.value].filter(x => !gone.has(x)))
      for (const key of gone) delete values[key]
      if (current.value && gone.has(current.value.key)) { current.value = null; mode.value = 'list' }
      notice.value = $t('键 {0} 已过期，已从列表移除', [expired.map(k => k.key).join(', ')])
    }
    // C01: 每 5 秒真正重读当前键，而不只改提示文案
    if (autoRefresh.value && current.value && real.value) {
      refreshTick++
      if (refreshTick % 5 === 0) {
        selectKeyReal(current.value).then(() => {
          notice.value = $t('已自动刷新 ') + new Date().toLocaleTimeString()
        }).catch(() => {})
      }
    } else refreshTick = 0
  }, 1000)
})
onUnmounted(() => clearInterval(timer))
// ---- Canvas 键网格与详情小表（列定义见 redis-grid.js） ----
const { keySelIdx, keyGridCols, kvH, hashCols, onHashEdit, memberCols, memberRows, onMemberEdit, streamCols, zsetCols, onZsetEdit, inspectCols, inspectRows } = useRedisGrid({ pageRows, checked, collapsedDirs, typeChip, expireAt, valuePreview, hashRows, current, members, zsetRows, inspect, fmtBytes })

</script>
<style scoped>
.redis-view{height:100%;display:flex;flex-direction:column;min-height:0;font-size:12px;background:var(--surface);color:var(--text);position:relative}
.err-bar{flex:none;padding:7px 12px;color:var(--danger);font-size:12px;white-space:pre-wrap;word-break:break-all;border-bottom:1px solid var(--border-soft)}
.toolbar{flex:none;display:flex;align-items:center;gap:4px;height:40px;padding:0 10px;border-bottom:1px solid var(--border-soft)}
.tb-btn{display:inline-flex;align-items:center;gap:4px;height:28px;padding:0 8px;font-size:12px;border-radius:4px;color:var(--text-2)}
.tb-btn:hover{background:var(--hover)}
.tb-btn.teal{color:#2E9E8B}.tb-btn.blue{color:var(--primary)}.tb-btn.orange{color:#E8A13C}
.tb-btn:disabled{opacity:.5;cursor:not-allowed}
.tb-status{flex:1;text-align:center;color:var(--text-2);font-size:12px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis}
.spacer{flex:1}.notice{color:var(--success)}
.search-wrap{position:relative;display:flex;align-items:center}
.search-wrap.grow{flex:1}
.search-ico{position:absolute;left:7px;color:var(--muted)}
.search{width:180px;height:26px;padding-left:8px;font-size:12px}
.db-pop-search .search{width:100%;padding-left:26px}
.search-mode{position:absolute;right:4px;display:inline-flex;padding:3px;border-radius:4px;color:var(--muted)}
.search-mode:hover{background:var(--hover);color:var(--text)}
.vline{width:1px;height:18px;background:rgba(160,160,160,.5);margin:0 8px;flex:none}
.page-size{width:56px;height:26px;text-align:center;border:1px solid var(--input-border);border-radius:4px;background:var(--input-bg);outline:none;font-size:12px}
.page-size:focus{border:2px solid var(--input-focus)}
.lm-icon-btn.sm{width:24px;height:24px}
.grid-wrap{flex:1;min-height:0;overflow:auto}
.grid-wrap.cg-host{display:flex;flex-direction:column;overflow:hidden}
.grid-wrap.cg-host>*:first-child{flex:1;min-height:0}
.keys-table{width:100%;border-collapse:collapse;font-size:12px}
.keys-table th{text-align:left;height:30px;padding:2px 8px;background:var(--th-bg);color:var(--text-2);font-weight:500;position:sticky;top:0;z-index:1}
.keys-table td{height:30px;padding:0 8px;white-space:nowrap;overflow:hidden;text-overflow:ellipsis;max-width:420px}
.keys-table tbody tr{cursor:pointer;transition:background-color .15s var(--ease)}
.keys-table tbody tr:nth-child(even):not(.sel){background:var(--tr-striped)}
.keys-table tbody tr.sel{background:var(--selected-list);color:var(--selected-font)}
.keys-table tbody tr.sel .muted{color:var(--selected-font)}
.name-cell{display:flex;align-items:center;gap:5px}
.name-cell.child{padding-left:26px}
.type-chip{display:inline-flex;align-items:center;height:20px;padding:0 8px;border-radius:4px;font-size:11px;font-family:var(--mono)}
.val-cell{color:var(--text-2)}
.empty{text-align:center;color:var(--muted);padding:28px!important}
.load-more{margin:10px}
.detail-top{flex:none;display:flex;align-items:center;gap:8px;padding:10px 12px 4px}
.key-name{flex:1;height:30px;background:var(--input-bg)}
.ttl-box{flex:none;height:30px;padding:0 14px;border:1px solid var(--input-border);border-radius:4px;font-size:12px;background:var(--surface)}
.ttl-box:hover{background:var(--hover)}
.detail-actions{display:inline-flex;border:1px solid var(--input-border);border-radius:4px;overflow:hidden}
.detail-actions .lm-icon-btn{width:36px;height:30px;border-radius:0}
.detail-actions .lm-icon-btn+.lm-icon-btn{border-left:1px solid var(--border-soft)}
.detail-meta{flex:none;display:flex;align-items:center;gap:14px;padding:4px 12px;font-size:12px}
.auto-refresh{color:var(--muted);display:flex;gap:4px;align-items:center}
.detail-body{flex:1;min-height:0;overflow:auto;padding:10px 12px;display:flex;flex-direction:column;gap:9px;align-items:flex-start}
.detail-body>*{width:100%}
.fmt-row{display:flex;align-items:center;justify-content:space-between;flex-wrap:nowrap}.fmt-row>*{white-space:nowrap;flex:none}.fmt-row .blob-fmt{flex:1;min-width:120px}
.blob-fmt{height:26px;font-size:12px;padding:0 6px}
.fmt-tabs{display:inline-flex;height:24px;border:1px solid var(--input-border);border-radius:4px;background:var(--input-bg);overflow:hidden}
.fmt-tabs.center{align-self:center}
.fmt-tabs button{padding:0 12px;color:var(--muted);font-size:12px}
.fmt-tabs button.on{background:var(--active);color:var(--text);font-weight:600}
.fmt-tabs button:disabled{opacity:.55}
.value-editor{flex:1;min-height:220px;line-height:1.5;font-size:var(--editor-font-size);font-family:var(--mono);background:var(--editor)}
.add-editor{min-height:300px;width:100%}
.add-key-row{margin-bottom:10px}
.add-key-label{display:flex;flex-direction:column;gap:6px;font-size:12px}
.add-key-input{position:relative;display:flex}
.add-key-input input{flex:1;height:32px;background:var(--input-bg);padding-right:110px}
.add-type{position:absolute;right:8px;top:50%;transform:translateY(-50%);border:none;background:transparent;font-size:12px;color:var(--text-2);outline:none}
.kv-grid{width:100%;flex:none;border:1px solid var(--border-soft)}
.detail-foot{flex:none;display:flex;align-items:center;gap:8px;padding:9px 12px;border-top:1px solid var(--border-soft)}
.small{font-size:11px}
.console{flex:1;min-height:0;display:flex;flex-direction:column;background:var(--terminal)}
.console-head{display:flex;align-items:center;gap:4px;height:32px;padding:0 10px;border-bottom:1px solid var(--border-soft);font-weight:600}
.console-head span{flex:1;display:flex;gap:6px;align-items:center}
.console-body{flex:1;overflow:auto;padding:8px 12px;font-family:var(--mono);font-size:12px;line-height:18px;white-space:pre-wrap}
.console-body .cmd{font-weight:600}.console-body .err{color:var(--danger)}.console-body .sys{color:var(--muted)}
.console-input{display:flex;align-items:center;gap:8px;height:34px;padding:0 12px;border-top:1px solid var(--border-soft)}
.console-input input{flex:1;border:none;outline:none;background:transparent;font-size:12px}
.prompt{color:var(--primary);font-size:12px}
.gear-pop{position:absolute;right:10px;top:44px;width:360px;z-index:60;box-shadow:var(--shadow-menu);border-radius:6px;overflow:hidden}
.gear-head{display:flex;align-items:center;justify-content:space-between;padding:12px 14px 6px;font-size:14px;font-weight:600}
.gear-body{margin:6px 10px;padding:12px;background:var(--surface-2);border-radius:6px;display:flex;flex-direction:column;gap:8px}
.gear-label{font-size:12px}
.gear-radios{display:flex;gap:22px}
.gear-radios label{display:flex;gap:6px;align-items:center}
.gear-foot{display:flex;justify-content:flex-end;gap:6px;padding:8px 12px 12px}
.db-pop{position:fixed;width:250px;z-index:70;box-shadow:var(--shadow-menu);border-radius:6px;padding:10px 12px}
.db-pop-title{font-size:12px;margin-bottom:8px}
.db-pop-search{display:flex;align-items:center;gap:10px;margin-bottom:8px}
.db-all{display:flex;gap:5px;align-items:center;white-space:nowrap}
.db-pop-list{max-height:220px;overflow:auto;display:flex;flex-direction:column}
.db-pop-row{display:flex;align-items:center;gap:7px;height:28px;cursor:pointer}
.db-pop-row .muted{margin-left:auto;font-size:11px}
.lm-menu{position:fixed;z-index:80}
.menu-sep{height:1px;background:var(--border-soft);margin:4px 8px}
.mi{display:flex;align-items:center;gap:7px}
.mi.disabled{opacity:.55;cursor:default}
.mi-hotkey{margin-left:auto;font-size:11px;opacity:.65;padding-left:18px}
.ttl-presets{display:flex;gap:6px;flex-wrap:wrap}
.err{color:var(--danger);font-size:12px;margin-bottom:8px}
.confirm-text{margin:4px 0 12px;line-height:1.6}
.stream-tools{display:inline-flex;gap:6px;align-items:center}
.stream-count{width:76px;height:27px}
.stream-field{line-height:1.7;word-break:break-all}
.stream-add{display:flex;gap:7px;margin-top:9px}.stream-add .lm-input{flex:1}
.inspect-table td{padding:5px 8px}.debug-line{word-break:break-all;margin:6px 0}
.preview-box{border:1px solid var(--border-soft);border-radius:4px;padding:9px 11px;overflow:auto;max-height:300px;background:var(--surface-2)}
.sm-btn{height:26px;padding:0 10px;font-size:12px}
</style>
