<template>
  <LmDialog ref="dlg" :title="(isNew ? $t('新建表') : $t('设计表 · ') + table) + '（' + kindLabel + '）'" :width="1080" @close="emit('close')">
    <div class="td-top">
      <label class="td-f" style="flex:1.2">{{ $t('表名') }}<input v-model="design.name" class="lm-input mono" :placeholder="$t('如 orders')"></label>
      <label class="td-f" style="flex:.8">{{ $t('模式 / 数据库') }}<input v-model="design.schema" class="lm-input mono" :placeholder="$t('默认')"></label>
      <label v-if="kind === 'tdengine'" class="td-f" style="flex:.8">{{ $t('表类型') }} <select v-model="design.tdengine_mode" class="lm-input">
          <option value="super">{{ $t('超级表') }}</option><option value="normal">{{ $t('普通表') }}</option>
        </select></label>
      <span v-if="!real" class="lm-tag" style="align-self:flex-end;margin-bottom:6px">{{ $t('浏览器模拟') }}</span>
    </div>
    <div v-if="loadErr" class="lm-msg warn" style="margin-bottom:10px">{{ $t('读取表结构失败：{0}', [loadErr]) }} <button class="lm-btn ghost" @click="load">{{ $t('重试') }}</button></div>
    <div v-if="loading" class="lm-msg" style="margin-bottom:10px">{{ $t('正在读取表结构…') }}</div>
    <div class="td-tabs">
      <button v-for="t in tabs" :key="t" :class="{ on: tab === t }" @click="tab = t">{{ t }}
        <span v-if="t === $t('索引') && design.indexes.length" class="cnt">{{ design.indexes.length }}</span>
        <span v-if="t === $t('外键') && design.foreign_keys.length" class="cnt">{{ design.foreign_keys.length }}</span>
        <span v-if="t === $t('SQL 预览') && preview.statements.length" class="cnt">{{ preview.statements.length }}</span>
      </button>
    </div>

    <!-- 字段 -->
    <div v-if="tab === $t('字段')" class="td-pane">
      <template v-for="sec in columnSections" :key="sec.key">
        <div class="td-sec"><b>{{ sec.title }}</b><span class="muted">{{ sec.hint }}</span><span style="flex:1"></span>
          <button class="lm-btn ghost" @click="addColumn(sec.key)"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加') }}{{ sec.key === 'tags' ? $t('标签') : $t('字段') }}</button></div>
        <div class="td-grid-wrap" :style="{ height: gridHeight(sec.key) + 'px' }">
          <CanvasGrid :columns="designerCols(sec.key)" :rows="design[sec.key]" row-number :gutter-width="34"
            :row-height="34" :sortable="false" bordered cell-select editable edit-on-click :extra-row="false"
            :empty-text="$t('暂无') + (sec.key === 'tags' ? $t('标签列') : $t('字段')) + $t('，点右上角添加')"
            @cell-edit="e => onCellEdit(sec.key, e)" @cell-click="(r, i, e, ci) => onCellClick(sec.key, r, i, e, ci)"
            @row-contextmenu="(r, i, e) => openCtx(sec.key, r, i, e)" />
        </div>
      </template>
      <p v-if="kind === 'sqlite' && !isNew" class="small-note">{{ $t('SQLite 修改字段类型、删除字段等复杂变更通常需要重建表（新建表 → 拷贝数据 → 替换），请看 SQL 预览里的提示。') }}</p>
      <p v-if="kind === 'tdengine'" class="small-note">{{ $t('TDengine 超级表由数据列 + 标签列组成，首列须为 TIMESTAMP；普通表没有标签列。') }}</p>
    </div>

    <!-- 索引 -->
    <div v-else-if="tab === $t('索引')" class="td-pane">
      <div class="td-sec"><b>{{ $t('索引') }}</b><span class="muted">{{ $t('勾选字段组成索引列，顺序即勾选列表顺序') }}</span><span style="flex:1"></span>
        <button class="lm-btn ghost" @click="addIndex"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加索引') }}</button></div>
      <div v-for="(ix, i) in design.indexes" :key="ix._id" class="td-card">
        <div class="td-card-row">
          <label class="td-f" style="flex:1.4">{{ $t('索引名') }}<input v-model="ix.name" class="lm-input mono" :placeholder="$t('如 idx_orders_user')"></label>
          <label class="td-f" style="flex:.6">{{ $t('类型') }}<select v-model="ix.unique" class="lm-input">
            <option :value="false">{{ $t('普通索引') }}</option><option :value="true">{{ $t('唯一索引') }}</option></select></label>
          <button class="lm-icon-btn" :title="$t('删除索引')" style="color:var(--danger);align-self:flex-end;margin-bottom:3px"
                  @click="design.indexes.splice(i, 1)"><v-icon size="16">mdi-delete-outline</v-icon></button>
        </div>
        <div class="td-checks">
          <label v-for="c in namedColumns" :key="c.name"><input type="checkbox" :checked="ix.columns.includes(c.name)"
            @change="toggleInList(ix.columns, c.name, $event.target.checked)">{{ c.name }}</label>
          <span v-if="!namedColumns.length" class="muted">{{ $t('先在「字段」页签添加字段') }}</span>
          <span v-if="ix.columns.length" class="muted">{{ $t('已选：{0}', [ix.columns.join(', ')]) }}</span>
        </div>
      </div>
      <div v-if="!design.indexes.length" class="empty-box">{{ $t('暂无索引') }}</div>
    </div>

    <!-- 外键 -->
    <div v-else-if="tab === $t('外键')" class="td-pane">
      <div v-if="noFk" class="lm-msg">{{ $t('当前数据库（{0}）不支持外键约束，关联关系请在应用层维护；如需加速关联查询可改用索引。', [kindLabel]) }}</div>
      <template v-else>
        <div class="td-sec"><b>{{ $t('外键') }}</b><span style="flex:1"></span>
          <button class="lm-btn ghost" @click="addFk"><v-icon size="14">mdi-plus</v-icon>{{ $t('添加外键') }}</button></div>
        <div v-for="(fk, i) in design.foreign_keys" :key="fk._id" class="td-card">
          <div class="td-card-row">
            <label class="td-f" style="flex:1.2">{{ $t('外键名') }}<input v-model="fk.name" class="lm-input mono" :placeholder="$t('如 fk_orders_user')"></label>
            <label class="td-f" style="flex:1">{{ $t('引用表') }}<input v-model="fk.ref_table" class="lm-input mono" :placeholder="$t('如 users')"></label>
            <label class="td-f" style="flex:1">{{ $t('引用列（逗号分隔，可手输）') }}<input v-model="fk._refText" class="lm-input mono"
              :placeholder="$t('如 id')" @input="fk.ref_columns = splitList(fk._refText)"></label>
            <button class="lm-icon-btn" :title="$t('删除外键')" style="color:var(--danger);align-self:flex-end;margin-bottom:3px"
                    @click="design.foreign_keys.splice(i, 1)"><v-icon size="16">mdi-delete-outline</v-icon></button>
          </div>
          <div class="td-checks"><span class="muted">{{ $t('本表列：') }}</span>
            <label v-for="c in namedColumns" :key="c.name"><input type="checkbox" :checked="fk.columns.includes(c.name)"
              @change="toggleInList(fk.columns, c.name, $event.target.checked)">{{ c.name }}</label>
            <span v-if="!namedColumns.length" class="muted">{{ $t('先在「字段」页签添加字段') }}</span>
          </div>
          <div class="td-card-row">
            <label class="td-f" style="flex:1">ON DELETE<select v-model="fk.on_delete" class="lm-input">
              <option v-for="a in fkActions" :key="a">{{ a }}</option></select></label>
            <label class="td-f" style="flex:1">ON UPDATE<select v-model="fk.on_update" class="lm-input">
              <option v-for="a in fkActions" :key="a">{{ a }}</option></select></label>
          </div>
        </div>
        <div v-if="!design.foreign_keys.length" class="empty-box">{{ $t('暂无外键') }}</div>
        <p v-if="kind === 'sqlite' && !isNew" class="small-note">{{ $t('SQLite 给已有表增删外键需要重建表，请看 SQL 预览提示。') }}</p>
      </template>
    </div>

    <!-- 表选项 -->
    <div v-else-if="tab === $t('表选项')" class="td-pane">
      <div class="td-form">
        <label class="td-f">{{ $t('表名') }}<input v-model="design.name" class="lm-input mono"></label>
        <label class="td-f">{{ $t('模式 / 数据库') }}<input v-model="design.schema" class="lm-input mono" :placeholder="$t('默认')"></label>
        <label class="td-f" style="grid-column:1/-1">{{ $t('表注释') }}<input v-model="design.comment" class="lm-input" :placeholder="$t('表的用途说明')"></label>
        <template v-if="kind === 'mysql' || kind === 'doris' || kind === 'starrocks'">
          <label class="td-f">{{ $t('存储引擎') }}<input v-model="design.engine" class="lm-input mono" list="td-engines"></label>
          <label class="td-f">{{ $t('字符集') }}<input v-model="design.charset" class="lm-input mono" list="td-charsets"></label>
          <label class="td-f">{{ $t('排序规则') }}<input v-model="design.collation" class="lm-input mono" :placeholder="$t('如 utf8mb4_general_ci')"></label>
          <datalist id="td-engines"><option value="InnoDB" /><option value="MyISAM" /><option value="MEMORY" /></datalist>
          <datalist id="td-charsets"><option value="utf8mb4" /><option value="utf8" /><option value="latin1" /><option value="gbk" /></datalist>
        </template>
        <template v-if="kind === 'clickhouse'">
          <label class="td-f">{{ $t('引擎') }}<input v-model="design.engine" class="lm-input mono" list="td-ch-engines" placeholder="MergeTree"></label>
          <label class="td-f">{{ $t('ORDER BY（排序键，逗号分隔）') }}<input v-model="design.order_by" class="lm-input mono" :placeholder="$t('如 id')"></label>
          <label class="td-f">{{ $t('PARTITION BY（分区，可空）') }}<input v-model="design.partition_by" class="lm-input mono" :placeholder="$t('如 toYYYYMM(created_at)')"></label>
          <datalist id="td-ch-engines"><option value="MergeTree" /><option value="ReplacingMergeTree" />
            <option value="SummingMergeTree" /><option value="AggregatingMergeTree" /><option value="Log" /></datalist>
        </template>
        <template v-if="kind === 'doris' || kind === 'starrocks'">
          <label class="td-f">{{ $t('数据模型') }}<select v-model="design.model" class="lm-input">
            <option value="DUPLICATE">{{ $t('明细模型（DUPLICATE）') }}</option>
            <option value="AGGREGATE">{{ $t('聚合模型（AGGREGATE）') }}</option>
            <option value="UNIQUE">{{ $t('主键模型（UNIQUE）') }}</option></select></label>
          <label class="td-f">{{ $t('分布列（逗号分隔）') }}<input v-model="distText" class="lm-input mono" :placeholder="$t('如 id')"></label>
          <label class="td-f">{{ $t('桶数（Buckets）') }}<input v-model="design.buckets" type="number" min="1" class="lm-input mono"></label>
          <label class="td-f">{{ $t('副本数') }}<input v-model="design.replication" type="number" min="1" class="lm-input mono"></label>
        </template>
        <template v-if="kind === 'tdengine'">
          <label class="td-f">{{ $t('表类型') }}<select v-model="design.tdengine_mode" class="lm-input">
            <option value="super">{{ $t('超级表') }}</option><option value="normal">{{ $t('普通表') }}</option></select></label>
        </template>
        <template v-if="kind === 'cassandra'">
          <label class="td-f">{{ $t('复制策略') }}<select v-model="design.options.replication_class" class="lm-input">
            <option value="SimpleStrategy">SimpleStrategy</option>
            <option value="NetworkTopologyStrategy">NetworkTopologyStrategy</option></select></label>
          <label class="td-f">{{ $t('复制因子') }}<input v-model="design.options.replication_factor" type="number" min="1" class="lm-input mono"></label>
          <label class="td-f">{{ $t('压缩') }}<input v-model="design.options.compression" class="lm-input mono" placeholder="{'class':'LZ4Compressor'}"></label>
          <label class="td-f">{{ $t('默认 TTL（秒）') }}<input v-model="design.options.default_time_to_live" type="number" min="0" class="lm-input mono"></label>
          <label class="td-f" style="grid-column:1/-1">{{ $t('表选项（key=value，逗号分隔）') }}
            <input v-model="cassOptionsText" class="lm-input mono" placeholder="gc_grace_seconds=864000, bloom_filter_fp_chance=0.01"></label>
          <p class="small-note" style="grid-column:1/-1">{{ $t('主键列即分区键；字段页「聚簇排序」填 ASC/DESC 的列为聚簇键；静态列勾选「静态」。主键结构变更走迁移计划（建新表+迁移+校验，旧表保留）。') }}</p>
        </template>
        <template v-if="kind === 'mongo' || kind === 'elasticsearch'">
          <p class="small-note" style="grid-column:1/-1">{{ kind==='mongo'
            ? $t('Mongo 设计生成 createCollection + $jsonSchema validator；字段类型映射为 BSON 类型。')
            : $t('ES 设计生成 PUT 索引 + mappings；字段类型映射为 ES 字段类型。') }}</p>
        </template>
      </div>
      <p v-if="kind === 'sqlite'" class="small-note">{{ $t('SQLite 复杂结构变更（改类型、删字段、增删外键等）需要重建表：新建表 → 拷贝数据 → 删除旧表 → 改名，执行前请先看 SQL 预览。') }}</p>
      <p v-if="kind === 'clickhouse' && !isNew" class="small-note">{{ $t('ClickHouse 修改引擎 / ORDER BY / PARTITION BY 一般不能直接 ALTER，通常需要新建表迁移数据。') }}</p>
    </div>

    <!-- SQL 预览 -->
    <div v-else class="td-pane">
      <div class="td-sec"><b>{{ $t('SQL 预览') }}</b>
        <span class="muted">{{ real ? $t('由后端按当前设计实时生成') : $t('浏览器模拟生成，仅供预览') }}</span>
        <span style="flex:1"></span><span v-if="previewing" class="muted">{{ $t('生成中…') }}</span></div>
      <div v-if="errors.length" class="lm-msg warn" style="margin-bottom:10px">
        <div v-for="e in errors" :key="e">{{ e }}</div></div>
      <div v-for="(w, i) in preview.warnings" :key="'w' + i" class="lm-msg" style="margin-bottom:8px">{{ w }}</div>
      <div v-if="previewErr" class="lm-msg warn">{{ $t('生成预览失败：{0}', [previewErr]) }}</div>
      <template v-else-if="preview.statements.length">
        <pre v-for="(s, i) in preview.statements" :key="i" class="lm-sql mono" style="margin-bottom:8px">{{ s }}</pre>
      </template>
      <div v-else-if="!errors.length" class="empty-box">{{ isNew ? $t('填写表名与字段后这里会生成建表 SQL') : $t('暂无变更，修改字段 / 索引 / 外键 / 表选项后这里会生成变更 SQL') }}</div>
    </div>

    <div v-if="applyReport.length" style="margin-top:10px">
      <div v-for="r in applyReport" :key="r.index" class="lm-msg" :class="{ ok: r.status==='success', warn: r.status!=='success' }" style="margin-bottom:6px">
        {{ r.index }}. {{ r.status==='success' ? $t('成功') : r.status==='failed' ? $t('失败') : r.status==='rolled_back' ? $t('已回滚') : $t('未执行') }}：{{ r.statement.slice(0,120) }}
        <span v-if="r.error"> — {{ r.error }}</span>
      </div>
      <button v-if="applyReport.some(r=>r.status!=='success')" class="lm-btn" @click="retryRemaining">{{ $t('重试剩余语句') }}</button>
      <button v-if="applyReport.some(r=>r.status==='success')" class="lm-btn" @click="rollbackApplied">{{ $t('回滚已执行') }}</button>
    </div>
    <div v-if="applyErr" class="lm-msg warn" style="margin-top:10px">{{ $t('执行失败：{0}', [applyErr]) }}</div>
    <div v-else-if="notice" class="lm-msg" style="margin-top:10px">{{ notice }}</div>
    <template #footer>
      <span class="muted" style="margin-right:auto">
        {{ errors.length ? errors[0] : preview.statements.length ? $t('将执行 ') + preview.statements.length + $t(' 条语句') : isNew ? $t('填写完整后可执行') : $t('暂无变更') }}
        <template v-if="!real"> {{ $t('· 浏览器模拟，执行不写数据库') }}</template></span>
      <button class="lm-btn" :disabled="applying" @click="$refs.dlg.close()">{{ $t('取消') }}</button>
      <button class="lm-btn" @click="tab = $t('SQL 预览')">{{ $t('查看 SQL') }}</button>
      <button class="lm-btn primary" :disabled="applying || loading || !!loadErr" @click="apply">
        {{ applying ? $t('执行中…') : isNew ? $t('创建表') : $t('确认执行') }}</button>
    </template>
    <Teleport to="body">
      <div v-if="ctx" class="td-ctx" :style="{ left: ctx.x + 'px', top: ctx.y + 'px' }" @contextmenu.prevent>
        <button @click="ctxAct('copy')"><v-icon size="15">mdi-content-copy</v-icon>{{ $t('复制字段') }}</button>
        <button @click="ctxAct('up')"><v-icon size="15">mdi-arrow-up</v-icon>{{ $t('上移') }}</button>
        <button @click="ctxAct('down')"><v-icon size="15">mdi-arrow-down</v-icon>{{ $t('下移') }}</button>
        <button style="color:var(--danger)" @click="ctxAct('del')"><v-icon size="15">mdi-delete-outline</v-icon>{{ $t('删除字段') }}</button>
      </div>
    </Teleport>
  </LmDialog>
</template>
<script setup>
import { ref, reactive, computed, watch, onMounted, onUnmounted } from 'vue'
import LmDialog from './LmDialog.vue'
import CanvasGrid from './CanvasGrid.vue'
import { dbTableDesign, dbDesignPreview, dbDesignApply, dbDesignTypes, inTauriEnv } from '../../api/tauri.js'
import { rawOf } from '../../api/real.js'
import { typeKind, mockSchema } from '../../api/tools.js'
import { errText } from '../../utils/errors.js'
import { t as $t } from '../../locales/index.js'
const dlg = ref(null) // LmDialog ref：内部关闭先退场再 emit close

const props = defineProps({ asset: { type: Object, default: null }, schema: { type: String, default: '' },
  table: { type: String, default: '' }, kind: { type: String, default: '' },
  // 场景链预填（慢查询建索引/AI 建议）：只填进设计器不执行，
  // 用户核对后点应用才落库；original 不含预填，变更预览能看到差异
  prefill: { type: Object, default: null } })
const emit = defineEmits(['close', 'done'])
const kind = computed(() => props.kind || rawOf(props.asset)?.kind || typeKind[props.asset?.type] || 'mysql')
const real = computed(() => inTauriEnv() && !!(props.asset?.raw || props.asset?.kind))
const isNew = computed(() => !props.table)
const KIND_LABEL = { mysql: 'MySQL', postgres: 'PostgreSQL', sqlite: 'SQLite', duckdb: 'DuckDB',
  sql_server: 'SQL Server', clickhouse: 'ClickHouse', doris: 'Doris', starrocks: 'StarRocks', tdengine: 'TDengine',
  cassandra: 'Cassandra', mongo: 'MongoDB', elasticsearch: 'Elasticsearch' }
const kindLabel = computed(() => KIND_LABEL[kind.value] || kind.value)
const noFk = computed(() => ['clickhouse', 'doris', 'starrocks', 'tdengine', 'cassandra', 'mongo', 'elasticsearch'].includes(kind.value))
const noPk = computed(() => ['clickhouse', 'tdengine'].includes(kind.value))
const noAutoInc = computed(() => ['clickhouse', 'doris', 'starrocks', 'tdengine', 'duckdb', 'cassandra', 'mongo', 'elasticsearch'].includes(kind.value))
const fkActions = ['RESTRICT', 'CASCADE', 'SET NULL', 'SET DEFAULT', 'NO ACTION']
const tabs = [$t('字段'), $t('索引'), $t('外键'), $t('表选项'), $t('SQL 预览')]
const tab = ref($t('字段'))

let uid = 0
const blankColumn = (patch = {}) => ({ _id: ++uid, original_name: '', name: '', data_type: '', length: '',
  nullable: true, default: '', comment: '', primary_key: false, auto_increment: false,
  aggregate: '', clustering_order: '', static_column: false, ...patch })
const blankDesign = () => ({ name: '', schema: props.schema || '', comment: '', engine: '', charset: '',
  collation: '', order_by: '', partition_by: '', model: '', distributed_by: [], buckets: null,
  replication: null, tdengine_mode: '', columns: [], tags: [], indexes: [], foreign_keys: [],
  options: { replication_class: 'SimpleStrategy', replication_factor: '1' } })
const cassOptionsText = ref('')
const applyReport = ref([])
const applyRollback = ref([])
const design = reactive(blankDesign())
const original = ref(null)
const loading = ref(false), loadErr = ref(''), applying = ref(false), applyErr = ref(''), notice = ref('')

const columnSections = computed(() => {
  const secs = [{ key: 'columns', title: kind.value === 'tdengine' ? $t('数据列') : $t('字段'),
    hint: kind.value === 'tdengine' ? $t('首列须为 TIMESTAMP') : '' }]
  if (kind.value === 'tdengine' && design.tdengine_mode !== 'normal')
    secs.push({ key: 'tags', title: $t('标签列（Tags）'), hint: $t('超级表的标签列') })
  return secs
})
const namedColumns = computed(() => design.columns.filter(c => c.name.trim()))
const distText = ref('')
watch(distText, v => { design.distributed_by = splitList(v) })
const splitList = s => String(s || '').split(/[,，]/).map(x => x.trim()).filter(Boolean)
function toggleInList(list, name, on) {
  const i = list.indexOf(name)
  if (on && i < 0) list.push(name); else if (!on && i >= 0) list.splice(i, 1)
}

/* ---- 类型列表：真模式调后端，浏览器内置 ---- */
const T = (name, length_hint = '', default_length = '') => ({ name, length_hint, default_length })
const BUILTIN_TYPES = {
  mysql: [T('bigint'), T('int'), T('smallint'), T('tinyint'), T('decimal', '10,2', '10,2'), T('double'),
    T('float'), T('varchar', '255', '255'), T('char', '36', '36'), T('text'), T('longtext'), T('datetime'),
    T('date'), T('timestamp'), T('time'), T('json'), T('blob'), T('boolean')],
  postgres: [T('bigint'), T('integer'), T('smallint'), T('numeric', '12,2', '12,2'), T('double precision'),
    T('real'), T('varchar', '255', '255'), T('char', '36', '36'), T('text'), T('boolean'), T('date'),
    T('timestamp'), T('timestamptz'), T('jsonb'), T('json'), T('uuid'), T('bytea'), T('serial'), T('bigserial')],
  sqlite: [T('INTEGER'), T('TEXT'), T('REAL'), T('BLOB'), T('NUMERIC'), T('VARCHAR', '255', '255'),
    T('BOOLEAN'), T('DATETIME'), T('DATE')],
  duckdb: [T('BIGINT'), T('INTEGER'), T('SMALLINT'), T('DECIMAL', '18,3', '18,3'), T('DOUBLE'), T('FLOAT'),
    T('VARCHAR', '255', '255'), T('TEXT'), T('BOOLEAN'), T('DATE'), T('TIMESTAMP'), T('UUID'), T('BLOB'), T('JSON')],
  sql_server: [T('bigint'), T('int'), T('smallint'), T('tinyint'), T('decimal', '18,2', '18,2'), T('float'),
    T('real'), T('nvarchar', '255', '255'), T('varchar', '255', '255'), T('nchar', '36', '36'), T('char', '36', '36'),
    T('nvarchar(max)'), T('bit'), T('datetime2'), T('date'), T('uniqueidentifier'), T('varbinary', 'max', 'max')],
  clickhouse: [T('Int64'), T('Int32'), T('Int16'), T('UInt64'), T('UInt32'), T('Float64'), T('Float32'),
    T('Decimal', '18,4', '18,4'), T('String'), T('FixedString', '36', '36'), T('Date'), T('DateTime'),
    T('DateTime64', '3', '3'), T('UUID'), T('Bool')],
  doris: [T('bigint'), T('int'), T('smallint'), T('tinyint'), T('largeint'), T('decimal', '18,4', '18,4'),
    T('double'), T('float'), T('varchar', '255', '255'), T('char', '36', '36'), T('string'), T('date'),
    T('datetime'), T('boolean'), T('json')],
  starrocks: [T('bigint'), T('int'), T('smallint'), T('tinyint'), T('largeint'), T('decimal', '18,4', '18,4'),
    T('double'), T('float'), T('varchar', '255', '255'), T('char', '36', '36'), T('string'), T('date'),
    T('datetime'), T('boolean'), T('json')],
  tdengine: [T('TIMESTAMP'), T('INT'), T('BIGINT'), T('SMALLINT'), T('TINYINT'), T('FLOAT'), T('DOUBLE'),
    T('BOOL'), T('BINARY', '64', '64'), T('NCHAR', '64', '64'), T('VARCHAR', '255', '255'), T('JSON')],
  cassandra: [T('text'), T('varchar'), T('ascii'), T('int'), T('bigint'), T('smallint'), T('tinyint'),
    T('varint'), T('float'), T('double'), T('decimal'), T('boolean'), T('date'), T('time'), T('timestamp'),
    T('uuid'), T('timeuuid'), T('blob'), T('inet'), T('list', 'text'), T('set', 'text'), T('map', 'text,text'),
    T('tuple'), T('frozen')],
  mongo: [T('string'), T('int'), T('long'), T('double'), T('decimal'), T('bool'), T('date'), T('objectId'),
    T('array'), T('object'), T('binData')],
  elasticsearch: [T('keyword'), T('text'), T('long'), T('integer'), T('double'), T('float'), T('boolean'),
    T('date'), T('object'), T('nested'), T('ip'), T('geo_point')],
}
const typeList = ref(BUILTIN_TYPES[kind.value] || BUILTIN_TYPES.mysql)
const typeOf = name => typeList.value.find(t => t.name.toLowerCase() === String(name || '').trim().toLowerCase())
const lengthHint = c => typeOf(c.data_type)?.length_hint || $t('如 255')
function onTypeChange(c) {
  const t = typeOf(c.data_type)
  if (t && !String(c.length).trim() && t.default_length) c.length = String(t.default_length)
}

/* ---- 字段 / 索引 / 外键编辑 ---- */
function addColumn(key) {
  design[key].push(blankColumn({ data_type: key === 'tags' ? 'VARCHAR' : defaultType(),
    length: key === 'tags' ? '64' : '' }))
}
function moveColumn(key, i, d) {
  const list = design[key], j = i + d
  if (j < 0 || j >= list.length) return
  ;[list[i], list[j]] = [list[j], list[i]]
}
function copyColumn(key, i) {
  const c = design[key][i]
  design[key].splice(i + 1, 0, blankColumn({ ...c, _id: ++uid, original_name: '',
    name: c.name ? c.name + '_copy' : '', primary_key: false, auto_increment: false }))
}
/* ---- 字段网格（CanvasGrid）：文本列单击编辑、勾选列点击切换、操作列图标点击 ---- */
const gridHeight = key => 30 + Math.max(1, design[key].length) * 34 + 2
const checkSpec = (on, disabled) => ({ text: '', icons: [{ name: on ? 'mdi-checkbox-marked' : 'mdi-checkbox-blank-outline',
  color: disabled ? 'var(--muted)' : on ? 'var(--primary)' : 'var(--text-2)', size: 18 }] })
const textSpec = (v, placeholder) => v ? { text: String(v) } : { text: placeholder, muted: true }
function designerCols(secKey) {
  const isTags = secKey === 'tags'
  return [
    { key: 'name', title: $t('字段名'), width: 150, mono: true, editPlaceholder: $t('字段名'),
      format: c => textSpec(c.name, $t('字段名')) },
    { key: 'data_type', title: $t('类型'), width: 150, mono: true, editPlaceholder: $t('选择或手输类型'),
      editList: typeList.value.map(t => ({ value: t.name, label: t.length_hint ? $t('长度 ') + t.length_hint : '' })),
      format: c => textSpec(c.data_type, $t('选择或手输类型')) },
    { key: 'length', title: $t('长度/精度'), width: 96, mono: true,
      format: c => textSpec(c.length, lengthHint(c)) },
    { key: 'nullable', title: $t('可空'), width: 52, align: 'center', editable: false,
      format: c => checkSpec(c.nullable, c.primary_key) },
    { key: 'default', title: $t('默认值'), width: 120, mono: true,
      format: c => textSpec(c.default, $t('留空无默认值')) },
    { key: 'comment', title: $t('注释'), width: 130, format: c => textSpec(c.comment, $t('注释')) },
    { key: 'primary_key', title: $t('主键'), width: 52, align: 'center', editable: false,
      format: c => checkSpec(c.primary_key, isTags || noPk.value) },
    { key: 'auto_increment', title: $t('自增'), width: 52, align: 'center', editable: false,
      format: c => checkSpec(c.auto_increment, isTags || noAutoInc.value) },
    ...(kind.value === 'cassandra' && !isTags ? [
      { key: 'clustering_order', title: $t('聚簇排序'), width: 84, mono: true,
        format: c => textSpec(c.clustering_order, 'ASC/DESC') },
      { key: 'static_column', title: $t('静态'), width: 52, align: 'center', editable: false,
        format: c => checkSpec(c.static_column, false) },
    ] : []),
    ...((kind.value === 'doris' || kind.value === 'starrocks') && !isTags ? [
      { key: 'aggregate', title: $t('聚合函数'), width: 110, mono: true,
        format: c => textSpec(c.aggregate, 'REPLACE') },
    ] : []),
    { key: '_ops', title: $t('操作'), width: 118, editable: false, sortable: false,
      format: (c, i) => ({ text: '', icons: [
        { name: 'mdi-arrow-up', size: 16, color: i === 0 ? 'var(--input-disabled)' : 'var(--muted)' },
        { name: 'mdi-arrow-down', size: 16, color: i === design[secKey].length - 1 ? 'var(--input-disabled)' : 'var(--muted)' },
        { name: 'mdi-content-copy', size: 16, color: 'var(--muted)' },
        { name: 'mdi-delete-outline', size: 16, color: 'var(--danger)' }] }) },
  ]
}
function onCellEdit(secKey, { row, key, value }) {
  row[key] = value
  if (key === 'data_type') onTypeChange(row)
}
function onCellClick(secKey, c, i, e, ci) {
  const key = designerCols(secKey)[ci]?.key
  if (key === 'nullable' && !c.primary_key) c.nullable = !c.nullable
  else if (key === 'primary_key' && secKey !== 'tags' && !noPk.value) {
    c.primary_key = !c.primary_key
    if (c.primary_key) c.nullable = false
  } else if (key === 'auto_increment' && secKey !== 'tags' && !noAutoInc.value) c.auto_increment = !c.auto_increment
  else if (key === '_ops') {
    const idx = Math.floor(((e._cgCellX ?? 0) - 7) / 21)
    if (idx === 0) moveColumn(secKey, i, -1)
    else if (idx === 1) moveColumn(secKey, i, 1)
    else if (idx === 2) copyColumn(secKey, i)
    else if (idx === 3) design[secKey].splice(i, 1)
  }
}
const ctx = ref(null)
function openCtx(secKey, r, i, e) {
  if (!r) return
  ctx.value = { secKey, i, x: Math.min(e.clientX, innerWidth - 180), y: Math.min(e.clientY, innerHeight - 190) }
  const close = () => { ctx.value = null; removeEventListener('mousedown', close, true) }
  setTimeout(() => addEventListener('mousedown', close, true))
}
function ctxAct(act) {
  const { secKey, i } = ctx.value; ctx.value = null
  if (act === 'copy') copyColumn(secKey, i)
  else if (act === 'up') moveColumn(secKey, i, -1)
  else if (act === 'down') moveColumn(secKey, i, 1)
  else if (act === 'del') design[secKey].splice(i, 1)
}
function addIndex() {
  design.indexes.push({ _id: ++uid, original_name: '', name: 'idx_' + (design.name || 'table') + '_' + (design.indexes.length + 1),
    columns: [], unique: false })
}
function addFk() {
  design.foreign_keys.push({ _id: ++uid, original_name: '', name: 'fk_' + (design.name || 'table') + '_' + (design.foreign_keys.length + 1),
    columns: [], ref_table: '', ref_columns: [], _refText: '', on_delete: 'RESTRICT', on_update: 'CASCADE' })
}
const defaultType = () => ({ mysql: 'varchar', postgres: 'varchar', sqlite: 'TEXT', duckdb: 'VARCHAR',
  sql_server: 'nvarchar', clickhouse: 'String', doris: 'varchar', starrocks: 'varchar', tdengine: 'FLOAT',
  cassandra: 'text', mongo: 'string', elasticsearch: 'keyword' })[kind.value] || 'varchar'
const idType = () => ({ sqlite: 'INTEGER', duckdb: 'BIGINT', clickhouse: 'Int64', tdengine: 'TIMESTAMP',
  cassandra: 'uuid', mongo: 'objectId', elasticsearch: 'keyword' })[kind.value] || 'bigint'

function defaultsForNew() {
  Object.assign(design, blankDesign(), { name: '', schema: props.schema || '' })
  if (kind.value === 'mysql') Object.assign(design, { engine: 'InnoDB', charset: 'utf8mb4', collation: 'utf8mb4_general_ci' })
  if (kind.value === 'clickhouse') Object.assign(design, { engine: 'MergeTree', order_by: 'id' })
  if (kind.value === 'doris' || kind.value === 'starrocks')
    Object.assign(design, { model: 'DUPLICATE', distributed_by: ['id'], buckets: 10, replication: 1 })
  if (kind.value === 'tdengine') design.tdengine_mode = 'super'
  design.columns = [
    blankColumn({ name: kind.value === 'tdengine' ? 'ts' : 'id', data_type: idType(), nullable: false,
      primary_key: !noPk.value, auto_increment: !noAutoInc.value && kind.value !== 'postgres',
      comment: kind.value === 'tdengine' ? $t('时间戳') : $t('主键') }),
    blankColumn({ name: 'name', data_type: defaultType(), length: ['String', 'TEXT'].includes(defaultType()) ? '' : '100', comment: $t('名称') }),
  ]
  distText.value = design.distributed_by.join(', ')
  if (kind.value === 'tdengine')
    design.tags = [blankColumn({ name: 'device_id', data_type: 'VARCHAR', length: '64', comment: $t('设备编号') })]
}

/* ---- 回填已有表 ---- */
function normalize(d) {
  const out = { ...blankDesign(), ...(d || {}) }
  out.columns = (out.columns || []).map(c => blankColumn({ ...c, original_name: c.original_name || c.name,
    length: c.length ?? '', default: c.default ?? '', comment: c.comment ?? '' }))
  out.tags = (out.tags || []).map(c => blankColumn({ ...c, original_name: c.original_name || c.name,
    length: c.length ?? '', default: c.default ?? '', comment: c.comment ?? '' }))
  out.indexes = (out.indexes || []).map(ix => ({ _id: ++uid, original_name: ix.original_name || ix.name,
    name: ix.name || '', columns: [...(ix.columns || [])], unique: !!ix.unique }))
  out.foreign_keys = (out.foreign_keys || []).map(fk => ({ _id: ++uid, original_name: fk.original_name || fk.name,
    name: fk.name || '', columns: [...(fk.columns || [])], ref_table: fk.ref_table || '',
    ref_columns: [...(fk.ref_columns || [])], _refText: (fk.ref_columns || []).join(', '),
    on_delete: fk.on_delete || 'RESTRICT', on_update: fk.on_update || 'CASCADE' }))
  out.distributed_by = [...(out.distributed_by || [])]
  out.options = { replication_class: 'SimpleStrategy', replication_factor: '1', ...(out.options || {}) }
  for (const k of ['name', 'schema', 'comment', 'engine', 'charset', 'collation', 'order_by', 'partition_by', 'model', 'tdengine_mode'])
    out[k] = out[k] ?? ''
  if (kind.value === 'tdengine' && !out.tdengine_mode) out.tdengine_mode = out.tags.length ? 'super' : 'normal'
  return out
}
function mockExisting() {
  // 浏览器模拟：与 ER 图共用同一份 mockSchema，避免同一张表两处字段不一致
  // （全功能测试问题 2：orders 设计器曾只有 4 字段且含不存在的 name）
  if (!['tdengine', 'mongo', 'elasticsearch', 'cassandra'].includes(kind.value)) {
    const t = mockSchema(props.schema).tables.find(x => x.name === props.table)
    if (t) {
      const splitType = (dt) => {
        const m = String(dt || '').match(/^([^(]+)(?:\(([^)]*)\))?$/)
        return { data_type: (m?.[1] || dt || '').trim(), length: m?.[2] || '' }
      }
      const d = { ...blankDesign(), name: props.table, schema: props.schema || '',
        comment: $t('示例表（浏览器模拟结构）'),
        columns: t.columns.map(c => ({ name: c.name, ...splitType(c.data_type),
          nullable: c.nullable !== false, default: c.default ?? '', comment: c.comment || '',
          primary_key: !!c.primary_key, auto_increment: !!c.auto_increment })),
        indexes: (t.indexes || []).filter(ix => ix.name !== 'PRIMARY')
          .map(ix => ({ name: ix.name, columns: [...ix.columns], unique: !!ix.unique })),
        foreign_keys: noFk.value ? [] : (t.foreign_keys || []).map(fk => ({ name: fk.name,
          columns: [...fk.columns], ref_table: fk.ref_table, ref_columns: [...fk.ref_columns],
          on_delete: fk.on_delete || 'RESTRICT', on_update: fk.on_update || 'CASCADE' })) }
      if (kind.value === 'mysql') Object.assign(d, { engine: 'InnoDB', charset: 'utf8mb4', collation: 'utf8mb4_general_ci' })
      if (kind.value === 'clickhouse') Object.assign(d, { engine: 'MergeTree', order_by: 'id' })
      if (kind.value === 'doris' || kind.value === 'starrocks')
        Object.assign(d, { model: 'DUPLICATE', distributed_by: ['id'], buckets: 10, replication: 1 })
      return d
    }
  }
  const tsType = { mysql: 'datetime', postgres: 'timestamp', sqlite: 'DATETIME', duckdb: 'TIMESTAMP',
    sql_server: 'datetime2', clickhouse: 'DateTime', doris: 'datetime', starrocks: 'datetime', tdengine: 'TIMESTAMP' }[kind.value]
  const d = { ...blankDesign(), name: props.table, schema: props.schema || '', comment: $t('示例表（浏览器模拟结构）'),
    columns: [
      { name: kind.value === 'tdengine' ? 'ts' : 'id', data_type: idType(), length: '', nullable: false,
        default: '', comment: $t('主键'), primary_key: !noPk.value, auto_increment: !noAutoInc.value && kind.value !== 'postgres' },
      { name: 'user_id', data_type: kind.value === 'clickhouse' ? 'Int64' : 'bigint', length: '', nullable: false,
        default: '', comment: $t('用户 ID'), primary_key: false, auto_increment: false },
      { name: 'name', data_type: defaultType(), length: ['String', 'TEXT'].includes(defaultType()) ? '' : '100',
        nullable: true, default: '', comment: $t('名称'), primary_key: false, auto_increment: false },
      { name: 'created_at', data_type: tsType, length: '', nullable: false, default: kind.value === 'mysql' ? 'CURRENT_TIMESTAMP' : '',
        comment: $t('创建时间'), primary_key: false, auto_increment: false },
    ],
    indexes: [{ name: 'idx_' + props.table + '_user', columns: ['user_id'], unique: false }],
    foreign_keys: noFk.value ? [] : [{ name: 'fk_' + props.table + '_user', columns: ['user_id'],
      ref_table: 'users', ref_columns: ['id'], on_delete: 'RESTRICT', on_update: 'CASCADE' }] }
  if (kind.value === 'mysql') Object.assign(d, { engine: 'InnoDB', charset: 'utf8mb4', collation: 'utf8mb4_general_ci' })
  if (kind.value === 'clickhouse') Object.assign(d, { engine: 'MergeTree', order_by: 'id' })
  if (kind.value === 'doris' || kind.value === 'starrocks')
    Object.assign(d, { model: 'DUPLICATE', distributed_by: ['id'], buckets: 10, replication: 1 })
  if (kind.value === 'tdengine') { d.tdengine_mode = 'super'
    d.tags = [{ name: 'device_id', data_type: 'VARCHAR', length: '64', nullable: true, default: '',
      comment: $t('设备编号'), primary_key: false, auto_increment: false }] }
  return d
}
async function load() {
  loadErr.value = ''
  if (isNew.value) { defaultsForNew(); original.value = null; return }
  if (!real.value) {
    if (inTauriEnv()) { loadErr.value = $t('连接未就绪，无法读取表结构'); design.name = props.table; design.schema = props.schema || ''; return }
    Object.assign(design, normalize(mockExisting()))
    distText.value = design.distributed_by.join(', ')
    original.value = payload()
    return
  }
  loading.value = true
  try {
    const d = await dbTableDesign(rawOf(props.asset), props.schema || null, props.table)
    if (!d) throw new Error($t('后端未返回表结构'))
    Object.assign(design, normalize(d))
    if (!design.schema) design.schema = props.schema || ''
    distText.value = design.distributed_by.join(', ')
    original.value = payload()
  } catch (e) { loadErr.value = errText(e); design.name = props.table; design.schema = props.schema || '' }
  finally { loading.value = false }
}

/* ---- 校验与载荷 ---- */
const errors = computed(() => {
  const errs = []
  if (!design.name.trim()) errs.push($t('请填写表名'))
  if (!design.columns.length) errs.push($t('至少需要一个字段'))
  const seen = new Set()
  for (const [list, label] of [[design.columns, $t('字段')], [design.tags, $t('标签列')]])
    for (const c of list) {
      if (!c.name.trim()) errs.push(label + $t('名不能为空'))
      else if (seen.has(c.name.trim().toLowerCase())) errs.push($t('字段名重复：') + c.name.trim())
      else seen.add(c.name.trim().toLowerCase())
      if (c.name.trim() && !c.data_type.trim()) errs.push($t('字段 ') + c.name.trim() + $t(' 未填写类型'))
    }
  if (kind.value === 'tdengine' && design.tdengine_mode !== 'normal' && !design.tags.length)
    errs.push($t('TDengine 超级表至少需要一个标签列'))
  for (const ix of design.indexes) {
    if (!ix.name.trim()) errs.push($t('索引名不能为空'))
    if (!ix.columns.length) errs.push($t('索引 ') + (ix.name || $t('(未命名)')) + $t(' 未选择字段'))
  }
  if (!noFk.value) for (const fk of design.foreign_keys) {
    if (!fk.name.trim()) errs.push($t('外键名不能为空'))
    if (!fk.columns.length) errs.push($t('外键 ') + (fk.name || $t('(未命名)')) + $t(' 未选择本表列'))
    if (!fk.ref_table.trim()) errs.push($t('外键 ') + (fk.name || $t('(未命名)')) + $t(' 未填写引用表'))
    if (!fk.ref_columns.length) errs.push($t('外键 ') + (fk.name || $t('(未命名)')) + $t(' 未填写引用列'))
  }
  return [...new Set(errs)]
})
const stripCol = c => ({ original_name: c.original_name || '', name: c.name.trim(), data_type: c.data_type.trim(),
  length: String(c.length ?? '').trim(), nullable: !!c.nullable, default: String(c.default ?? '').trim(),
  comment: String(c.comment ?? '').trim(), primary_key: !!c.primary_key, auto_increment: !!c.auto_increment,
  aggregate: String(c.aggregate || '').trim(), clustering_order: String(c.clustering_order || '').trim().toUpperCase(),
  static_column: !!c.static_column })
const toIntOrNull = v => v === '' || v === null || v === undefined || isNaN(Number(v)) ? null : Math.trunc(Number(v))
function payload() {
  return { name: design.name.trim(), schema: design.schema.trim(), comment: design.comment.trim(),
    engine: design.engine.trim(), charset: design.charset.trim(), collation: design.collation.trim(),
    order_by: design.order_by.trim(), partition_by: design.partition_by.trim(), model: design.model.trim(),
    distributed_by: [...design.distributed_by], buckets: toIntOrNull(design.buckets),
    replication: toIntOrNull(design.replication), tdengine_mode: design.tdengine_mode || '',
    columns: design.columns.map(stripCol),
    tags: kind.value === 'tdengine' && design.tdengine_mode !== 'normal' ? design.tags.map(stripCol) : [],
    indexes: design.indexes.map(ix => ({ original_name: ix.original_name || '', name: ix.name.trim(),
      columns: [...ix.columns], unique: !!ix.unique })),
    foreign_keys: noFk.value ? [] : design.foreign_keys.map(fk => ({ original_name: fk.original_name || '',
      name: fk.name.trim(), columns: [...fk.columns], ref_table: fk.ref_table.trim(),
      ref_columns: [...fk.ref_columns], on_delete: fk.on_delete, on_update: fk.on_update })),
    options: (() => { const o = { ...(design.options || {}) }
      for (const pair of cassOptionsText.value.split(',')) {
        const [k, ...rest] = pair.split('='); if (k?.trim() && rest.length) o[k.trim()] = rest.join('=').trim()
      }
      return Object.fromEntries(Object.entries(o).filter(([, v]) => String(v ?? '').trim() !== '')
        .map(([k, v]) => [k, String(v)])) })() }
}

/* ---- SQL 预览 ---- */
const preview = ref({ statements: [], warnings: [] })
const previewing = ref(false), previewErr = ref('')
let previewTimer = null, previewSeq = 0
async function refreshPreview() {
  const seq = ++previewSeq
  if (errors.value.length) { preview.value = { statements: [], warnings: [] }; previewErr.value = ''; return }
  if (!real.value) { preview.value = localPreview(kind.value, original.value, payload()); previewErr.value = ''; return }
  previewing.value = true
  try {
    const r = await dbDesignPreview(kind.value, original.value, payload())
    if (seq !== previewSeq) return
    preview.value = { statements: r?.statements || [], warnings: r?.warnings || [] }
    previewErr.value = ''
  } catch (e) { if (seq === previewSeq) { previewErr.value = errText(e); preview.value = { statements: [], warnings: [] } } }
  finally { if (seq === previewSeq) previewing.value = false }
}
watch(design, () => { clearTimeout(previewTimer); previewTimer = setTimeout(refreshPreview, 400) }, { deep: true })

/* ---- 执行 ---- */
async function apply() {
  applyErr.value = ''; notice.value = ''
  if (errors.value.length) { tab.value = $t('SQL 预览'); notice.value = $t('请先修正：') + errors.value[0]; return }
  await refreshPreview()
  if (previewErr.value) { tab.value = $t('SQL 预览'); return }
  if (!preview.value.statements.length) {
    tab.value = $t('SQL 预览')
    notice.value = isNew.value ? $t('暂无可执行的建表语句，请检查表名与字段') : $t('暂无变更，无需执行')
    return
  }
  if (!real.value) { emit('done', { simulated: true, count: preview.value.statements.length, name: design.name.trim() }); dlg.value?.close(); return }
  applying.value = true
  applyReport.value = preview.value.statements.map((statement, i) =>
    ({ index: i + 1, statement, status: 'not_run', error: '' }))
  try {
    // 整批走 lm-db apply 执行器：事务库整批事务（失败自动回滚），
    // 非事务库逐条执行停在出错语句；逆向 DDL 预生成随批下传，
    // 报告逐条回填（success/failed/not_run/rolled_back）
    let rollbackStatements = null
    if (!isNew.value && original.value) {
      try {
        const inv = await dbDesignPreview(kind.value, payload(), original.value)
        rollbackStatements = inv?.statements || null
      } catch { rollbackStatements = null }
    }
    const report = await dbDesignApply(rawOf(props.asset), preview.value.statements, { rollbackStatements })
    applyRollback.value = report?.rollback_statements || []
    if (Array.isArray(report?.outcomes) && report.outcomes.length) {
      applyReport.value = report.outcomes.map(o =>
        ({ index: o.index, statement: o.statement, status: o.status, error: o.error || '' }))
    }
    if (report?.failed_index) {
      const failed = applyReport.value.find(r => r.index === report.failed_index)
      applyErr.value = $t('第 {0} 条语句失败：{1}', [report.failed_index, failed?.error || ''])
        + (report.rolled_back ? $t('（整批已自动回滚）') : '')
      tab.value = $t('SQL 预览')
      return
    }
    emit('done', { count: applyReport.value.length, name: design.name.trim() })
    dlg.value?.close()
  } catch (e) {
    applyErr.value = errText(e)
    tab.value = $t('SQL 预览')
  } finally { applying.value = false }
}

async function retryRemaining() {
  applyErr.value = ''
  applying.value = true
  try {
    const remaining = applyReport.value.filter(r => r.status !== 'success')
    const report = await dbDesignApply(rawOf(props.asset), remaining.map(r => r.statement))
    if (Array.isArray(report?.outcomes)) {
      report.outcomes.forEach((o, i) => {
        const item = remaining[i]
        if (item) { item.status = o.status; item.error = o.error || '' }
      })
    }
    if (report?.failed_index) {
      const failed = remaining[report.failed_index - 1]
      applyErr.value = $t('第 {0} 条语句失败：{1}', [failed?.index || report.failed_index, failed?.error || ''])
      return
    }
    emit('done', { count: applyReport.value.length, name: design.name.trim() })
    dlg.value?.close()
  } catch (e) { applyErr.value = errText(e) } finally { applying.value = false }
}
async function rollbackApplied() {
  // 迁移计划回滚：旧表保留为 <表>__lmdesk_old，改名交换恢复；
  // 普通 DDL 无通用逆语句，明确提示人工处理，不假装回滚。
  if (applyRollback.value.length) {
    if (!confirm($t('将执行 {0} 条逆向语句恢复到执行前结构，继续？', [applyRollback.value.length]))) return
    applying.value = true
    try {
      const report = await dbDesignApply(rawOf(props.asset), applyRollback.value)
      if (report?.failed_index) {
        const failed = report.outcomes?.[report.failed_index - 1]
        applyErr.value = $t('回滚失败：') + $t('第 {0} 条语句失败：{1}', [report.failed_index, failed?.error || ''])
        return
      }
      notice.value = $t('已回滚到执行前结构')
      applyReport.value = []
      applyRollback.value = []
    } catch (e) { applyErr.value = $t('回滚失败：') + errText(e) }
    finally { applying.value = false }
    return
  }
  const joined = applyReport.value.filter(r => r.status === 'success').map(r => r.statement).join('\n')
  const m = joined.match(/([\w".`]+__lmdesk_old)/)
  if (!m) { applyErr.value = $t('已执行语句无保留的旧表备份，无法自动回滚，请按执行报告人工逆操作'); return }
  const backup = m[1]
  const current = backup.replace(/__lmdesk_old(["`]?)$/, '$1')
  const failed = current + '__lmdesk_failed'
  if (!confirm($t('将当前表改名为 {0} 并恢复旧表 {1}，继续？', [failed, backup]))) return
  const k = kind.value
  const stmts = k === 'clickhouse'
    ? [`RENAME TABLE ${current} TO ${failed}, ${backup} TO ${current}`]
    : (k === 'doris' || k === 'starrocks')
      ? [`ALTER TABLE ${current} RENAME ${failed.split('.').pop()}`, `ALTER TABLE ${backup} RENAME ${current.split('.').pop()}`]
      : [`ALTER TABLE ${current} RENAME TO ${failed.split('.').pop()}`, `ALTER TABLE ${backup} RENAME TO ${current.split('.').pop()}`]
  applying.value = true
  try {
    const report = await dbDesignApply(rawOf(props.asset), stmts)
    if (report?.failed_index) throw new Error(report.outcomes?.[report.failed_index - 1]?.error || $t('回滚失败：'))
    notice.value = $t('已回滚到旧表，失败版本保留为 {0}', [failed])
    applyReport.value = []
  } catch (e) { applyErr.value = $t('回滚失败：') + errText(e) }
  finally { applying.value = false }
}
function applyPrefill() {
  const pf = props.prefill
  if (!pf) return
  const indexes = Array.isArray(pf.indexes) ? pf.indexes : []
  for (const ix of indexes) {
    const columns = (ix.columns || []).filter(Boolean)
    if (!columns.length) continue
    if (design.indexes.some(x => x.name === ix.name)) continue
    design.indexes.push({ _id: ++uid, original_name: '',
      name: ix.name || 'idx_' + (design.name || 'table') + '_' + columns.join('_'),
      columns, unique: !!ix.unique })
  }
  if (indexes.length) {
    tab.value = $t('索引')
    notice.value = $t('已预填建议索引（未保存），核对列与名称后点应用才会执行')
  }
}
onMounted(async () => {
  await load()
  applyPrefill()
  if (real.value) {
    try { const t = await dbDesignTypes(kind.value); if (Array.isArray(t) && t.length) typeList.value = t }
    catch (e) { notice.value = $t('类型列表拉取失败，已用内置列表：') + errText(e) }
  }
  refreshPreview()
})
onUnmounted(() => clearTimeout(previewTimer))

/* ---- 浏览器模拟：本地简易 SQL 生成（建表 + 基本改表） ---- */
function localPreview(k, orig, d) {
  const warnings = [$t('浏览器模拟生成，真实执行时由后端生成 SQL')]
  const q = s => k === 'sql_server' ? '[' + String(s).replace(/]/g, ']]') + ']'
    : ['mysql', 'doris', 'starrocks', 'tdengine'].includes(k) ? '`' + String(s).replace(/`/g, '``') + '`'
    : '"' + String(s).replace(/"/g, '""') + '"'
  const qual = (schema, name) => (schema && k !== 'sqlite' ? q(schema) + '.' : '') + q(name)
  const lit = s => "'" + String(s).replace(/'/g, "''") + "'"
  const typeSql = c => c.data_type + (c.length && !/\(/.test(c.data_type) ? '(' + c.length + ')' : '')
  const colSql = c => {
    let s = q(c.name) + ' ' + typeSql(c)
    if (c.auto_increment) s += k === 'mysql' || k === 'doris' || k === 'starrocks' ? ' AUTO_INCREMENT'
      : k === 'sqlite' ? ' AUTOINCREMENT' : k === 'sql_server' ? ' IDENTITY(1,1)' : ''
    s += c.nullable && !c.primary_key ? '' : ' NOT NULL'
    if (c.default) s += ' DEFAULT ' + c.default
    if (c.comment && ['mysql', 'doris', 'starrocks'].includes(k)) s += ' COMMENT ' + lit(c.comment)
    return s
  }
  const pkCols = d.columns.filter(c => c.primary_key).map(c => c.name)
  const statements = []
  if (!orig) {
    const parts = d.columns.map(colSql)
    if (pkCols.length && k !== 'clickhouse' && k !== 'tdengine')
      parts.push('PRIMARY KEY (' + pkCols.map(q).join(', ') + ')')
    for (const fk of d.foreign_keys)
      parts.push('CONSTRAINT ' + q(fk.name) + ' FOREIGN KEY (' + fk.columns.map(q).join(', ') + ') REFERENCES '
        + q(fk.ref_table) + ' (' + fk.ref_columns.map(q).join(', ') + ') ON DELETE ' + fk.on_delete + ' ON UPDATE ' + fk.on_update)
    let sql = 'CREATE TABLE ' + qual(d.schema, d.name) + ' (\n  ' + parts.join(',\n  ') + '\n)'
    if (k === 'tdengine' && d.tdengine_mode !== 'normal' && d.tags.length)
      sql += ' TAGS (' + d.tags.map(colSql).join(', ') + ')'
    if (k === 'mysql') {
      if (d.engine) sql += ' ENGINE=' + d.engine
      if (d.charset) sql += ' DEFAULT CHARSET=' + d.charset
      if (d.collation) sql += ' COLLATE=' + d.collation
      if (d.comment) sql += ' COMMENT=' + lit(d.comment)
    }
    if (k === 'clickhouse') {
      sql += ' ENGINE = ' + (d.engine || 'MergeTree')
      if (d.partition_by) sql += ' PARTITION BY ' + d.partition_by
      sql += ' ORDER BY ' + (d.order_by || pkCols.join(', ') || d.columns[0]?.name || 'tuple()')
    }
    if (k === 'doris' || k === 'starrocks') {
      const keyCols = pkCols.length ? pkCols : d.columns.slice(0, 1).map(c => c.name)
      sql += ' ' + (d.model || 'DUPLICATE') + ' KEY(' + keyCols.map(q).join(', ') + ')'
      if (d.distributed_by.length) sql += ' DISTRIBUTED BY HASH(' + d.distributed_by.map(q).join(', ') + ') BUCKETS ' + (d.buckets || 10)
      if (d.replication) sql += ' PROPERTIES ("replication_num" = "' + d.replication + '")'
    }
    statements.push(sql + ';')
    for (const ix of d.indexes) {
      if (k === 'clickhouse') { warnings.push($t('ClickHouse 索引需在建表语句内声明，模拟预览未生成：') + ix.name); continue }
      statements.push('CREATE ' + (ix.unique ? 'UNIQUE ' : '') + 'INDEX ' + q(ix.name) + ' ON '
        + qual(d.schema, d.name) + ' (' + ix.columns.map(q).join(', ') + ');')
    }
    if (d.comment && ['postgres', 'duckdb'].includes(k))
      statements.push('COMMENT ON TABLE ' + qual(d.schema, d.name) + ' IS ' + lit(d.comment) + ';')
    return { statements, warnings }
  }
  // 改表：按 original_name 对比
  const tbl = qual(orig.schema, orig.name)
  if (d.name !== orig.name)
    statements.push(k === 'mysql' ? 'RENAME TABLE ' + tbl + ' TO ' + qual(d.schema, d.name) + ';'
      : 'ALTER TABLE ' + tbl + ' RENAME TO ' + q(d.name) + ';')
  const cur = qual(d.schema, d.name)
  const origByName = Object.fromEntries(orig.columns.map(c => [c.original_name || c.name, c]))
  const kept = new Set()
  for (const c of d.columns) {
    const o = c.original_name ? origByName[c.original_name] : null
    if (!o) { statements.push('ALTER TABLE ' + cur + ' ADD COLUMN ' + colSql(c) + ';'); continue }
    kept.add(c.original_name)
    const changed = o.data_type !== c.data_type || o.length !== c.length || o.nullable !== c.nullable
      || o.default !== c.default || o.comment !== c.comment || o.name !== c.name
    if (!changed) continue
    if (k === 'sqlite') { warnings.push($t('SQLite 修改字段 ') + c.name + $t(' 需要重建表，模拟预览未生成对应语句')); continue }
    if (k === 'mysql' || k === 'doris' || k === 'starrocks')
      statements.push('ALTER TABLE ' + cur + ' CHANGE COLUMN ' + q(o.name) + ' ' + colSql(c) + ';')
    else if (k === 'sql_server') {
      if (o.name !== c.name) statements.push("EXEC sp_rename '" + (d.schema ? d.schema + '.' : '') + d.name + '.' + o.name + "', '" + c.name + "', 'COLUMN';")
      statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + ' ' + typeSql(c) + (c.nullable ? ' NULL' : ' NOT NULL') + ';')
    } else if (k === 'clickhouse')
      statements.push('ALTER TABLE ' + cur + ' MODIFY COLUMN ' + q(c.name) + ' ' + typeSql(c) + ';')
    else {
      if (o.name !== c.name) statements.push('ALTER TABLE ' + cur + ' RENAME COLUMN ' + q(o.name) + ' TO ' + q(c.name) + ';')
      if (o.data_type !== c.data_type || o.length !== c.length)
        statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + ' TYPE ' + typeSql(c) + ';')
      if (o.nullable !== c.nullable)
        statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + (c.nullable ? ' DROP NOT NULL' : ' SET NOT NULL') + ';')
      if (o.default !== c.default)
        statements.push('ALTER TABLE ' + cur + ' ALTER COLUMN ' + q(c.name) + (c.default ? ' SET DEFAULT ' + c.default : ' DROP DEFAULT') + ';')
    }
  }
  for (const o of orig.columns) {
    if (kept.has(o.original_name || o.name)) continue
    if (k === 'sqlite') warnings.push($t('SQLite 删除字段 ') + o.name + $t(' 视版本可能需要重建表，模拟预览按 DROP COLUMN 生成'))
    statements.push('ALTER TABLE ' + cur + ' DROP COLUMN ' + q(o.name) + ';')
  }
  const origIx = Object.fromEntries(orig.indexes.map(ix => [ix.original_name || ix.name, ix]))
  const keptIx = new Set()
  for (const ix of d.indexes) {
    const o = ix.original_name ? origIx[ix.original_name] : null
    if (o && o.name === ix.name && o.unique === ix.unique && o.columns.join() === ix.columns.join()) { keptIx.add(ix.original_name); continue }
    if (o) keptIx.add(ix.original_name)
    if (k === 'clickhouse') { warnings.push($t('ClickHouse 索引变更模拟预览未生成：') + ix.name); continue }
    if (o) statements.push(k === 'mysql' ? 'ALTER TABLE ' + cur + ' DROP INDEX ' + q(o.name) + ';'
      : 'DROP INDEX ' + (d.schema && k !== 'sqlite' ? q(d.schema) + '.' : '') + q(o.name) + ';')
    statements.push('CREATE ' + (ix.unique ? 'UNIQUE ' : '') + 'INDEX ' + q(ix.name) + ' ON ' + cur
      + ' (' + ix.columns.map(q).join(', ') + ');')
  }
  for (const o of orig.indexes) {
    if (keptIx.has(o.original_name || o.name) || k === 'clickhouse') continue
    statements.push(k === 'mysql' ? 'ALTER TABLE ' + cur + ' DROP INDEX ' + q(o.name) + ';'
      : 'DROP INDEX ' + (d.schema && k !== 'sqlite' ? q(d.schema) + '.' : '') + q(o.name) + ';')
  }
  const origFk = Object.fromEntries(orig.foreign_keys.map(fk => [fk.original_name || fk.name, fk]))
  const keptFk = new Set()
  for (const fk of d.foreign_keys) {
    const o = fk.original_name ? origFk[fk.original_name] : null
    if (o && JSON.stringify({ ...o, original_name: '' }) === JSON.stringify({ ...fk, original_name: '' })) { keptFk.add(fk.original_name); continue }
    if (o) keptFk.add(fk.original_name)
    if (k === 'sqlite') { warnings.push($t('SQLite 增删外键需要重建表，模拟预览未生成：') + fk.name); continue }
    if (o) statements.push('ALTER TABLE ' + cur + (k === 'mysql' ? ' DROP FOREIGN KEY ' : ' DROP CONSTRAINT ') + q(o.name) + ';')
    statements.push('ALTER TABLE ' + cur + ' ADD CONSTRAINT ' + q(fk.name) + ' FOREIGN KEY ('
      + fk.columns.map(q).join(', ') + ') REFERENCES ' + q(fk.ref_table) + ' (' + fk.ref_columns.map(q).join(', ')
      + ') ON DELETE ' + fk.on_delete + ' ON UPDATE ' + fk.on_update + ';')
  }
  for (const o of orig.foreign_keys) {
    if (keptFk.has(o.original_name || o.name) || k === 'sqlite') continue
    statements.push('ALTER TABLE ' + cur + (k === 'mysql' ? ' DROP FOREIGN KEY ' : ' DROP CONSTRAINT ') + q(o.name) + ';')
  }
  if (d.comment !== orig.comment) {
    if (k === 'mysql') statements.push('ALTER TABLE ' + cur + ' COMMENT=' + lit(d.comment) + ';')
    else if (['postgres', 'duckdb'].includes(k)) statements.push('COMMENT ON TABLE ' + cur + ' IS ' + lit(d.comment) + ';')
    else warnings.push($t('表注释变更模拟预览未生成（') + k + '）')
  }
  if (k === 'mysql' && (d.engine !== orig.engine || d.charset !== orig.charset || d.collation !== orig.collation))
    warnings.push($t('引擎 / 字符集 / 排序规则变更模拟预览未生成，真实执行由后端处理'))
  if (k === 'clickhouse' && (d.engine !== orig.engine || d.order_by !== orig.order_by || d.partition_by !== orig.partition_by))
    warnings.push($t('ClickHouse 引擎 / ORDER BY / PARTITION BY 不能直接 ALTER，通常需要新建表迁移'))
  return { statements, warnings }
}
</script>
<style scoped>
.td-top{display:flex;gap:12px;align-items:flex-start;margin-bottom:10px}
.td-f{display:flex;flex-direction:column;gap:6px;font-size:12px;color:var(--text-2)}
.td-tabs{display:flex;gap:2px;border-bottom:1px solid var(--border-soft);margin-bottom:12px}
.td-tabs button{height:32px;padding:0 14px;font-size:12px;color:var(--muted);border-bottom:2px solid transparent;margin-bottom:-1px;display:inline-flex;gap:6px;align-items:center}
.td-tabs button.on{color:var(--text);border-bottom-color:var(--primary);font-weight:600}
.td-tabs .cnt{font-size:11px;background:var(--surface-2);border:1px solid var(--border-soft);border-radius:6px;padding:0 6px}
.td-pane{min-height:340px}
.td-sec{display:flex;align-items:center;gap:10px;margin:4px 0 8px}
.td-grid-wrap{border:1px solid var(--border-soft);border-radius:6px;margin-bottom:14px;overflow:hidden}
.empty-box{border:1px dashed var(--border-soft);border-radius:6px}
.td-card{border:1px solid var(--border-soft);border-radius:6px;padding:12px;margin-bottom:10px;background:var(--surface)}
.td-card-row{display:flex;gap:12px;align-items:flex-start;margin-bottom:10px}
.td-card-row:last-child{margin-bottom:0}
.td-checks{display:flex;flex-wrap:wrap;gap:7px 16px;align-items:center;margin-bottom:10px;font-size:12px}
.td-checks label{display:inline-flex;align-items:center;gap:5px;cursor:pointer;font-family:ui-monospace,Menlo,monospace}
.td-form{display:grid;grid-template-columns:1fr 1fr;gap:12px 16px}
.mono{font-family:ui-monospace,Menlo,Consolas,monospace}
.small-note{color:var(--muted);font-size:11.5px;line-height:1.6;margin-top:8px}
.td-ctx{position:fixed;z-index:3000;min-width:150px;padding:5px;background:var(--surface);color:var(--text);
  border:1px solid var(--border-soft);border-radius:8px;box-shadow:var(--shadow);display:flex;flex-direction:column}
.td-ctx button{display:flex;align-items:center;gap:8px;padding:7px 10px;border-radius:6px;text-align:left;font-size:12.5px}
.td-ctx button:hover{background:var(--hover)}
</style>
