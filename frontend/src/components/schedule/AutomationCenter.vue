<template>
  <div class="ac">
    <div class="ac-head">
      <span class="ac-title"><v-icon size="16" color="var(--primary)">mdi-robot-outline</v-icon>{{ $t('自动化中心') }}</span>
      <span class="sc-tag" :class="{ ok: source === 'backend', warn: source !== 'backend' }">
        {{ source === 'backend' ? $t('桌面后端数据') : $t('本地回退数据') }}</span>
      <span class="sp"></span>
      <button class="lm-btn" @click="refresh"><v-icon size="15">mdi-refresh</v-icon>{{ $t('刷新') }}</button>
    </div>
    <div class="ac-tabs">
      <button v-for="t in TABS" :key="t.v" :class="{ on: tab === t.v }" @click="tab = t.v">
        <v-icon size="15">{{ t.icon }}</v-icon>{{ $t(t.label) }}
      </button>
    </div>

    <div class="ac-body">
      <!-- 运行中心 -->
      <section v-if="tab === 'run'">
        <div class="ac-stats">
          <div class="sc-card ac-stat"><b>{{ center.counts?.total ?? tasks.length }}</b><span>{{ $t('自动化总数') }}</span></div>
          <div class="sc-card ac-stat"><b>{{ center.counts?.enabled ?? 0 }}</b><span>{{ $t('启用中') }}</span></div>
          <div class="sc-card ac-stat"><b>{{ center.queue?.length || 0 }}</b><span>{{ $t('队列中') }}</span></div>
          <div class="sc-card ac-stat"><b>{{ center.missed?.length || 0 }}</b><span>{{ $t('错过待处理') }}</span></div>
          <div class="sc-card ac-stat"><b>{{ center.awaitingApproval?.length || 0 }}</b><span>{{ $t('暂停待审批') }}</span></div>
          <div class="sc-card ac-stat"><b>{{ center.failed?.length || 0 }}</b><span>{{ $t('最近失败') }}</span></div>
        </div>
        <div class="ac-grid2">
          <div class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-history</v-icon>{{ $t('最近运行') }}</div>
            <div v-for="r in center.recent || []" :key="'r' + r.id" class="ac-row">
              <span class="ac-name" @click="emit('open-task', r.id)">{{ r.name }}</span>
              <span class="muted">{{ fmt(r.last_run_at) }}</span>
              <span :style="{ color: statusOf(r.status).color }">{{ $t(statusOf(r.status).label) }}</span>
            </div>
            <div v-if="!(center.recent || []).length" class="sc-empty">{{ $t('暂无运行记录') }}</div>
          </div>
          <div class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-calendar-clock</v-icon>{{ $t('下一计划') }}</div>
            <div v-for="r in center.upcoming || []" :key="'u' + r.id" class="ac-row">
              <span class="ac-name" @click="emit('open-task', r.id)">{{ r.name }}</span>
              <span class="muted">{{ fmt(r.next_run_at) }}</span>
              <span v-if="r.next_run_at && r.next_run_at * 1000 < Date.now()" class="sc-tag warn">{{ $t('已错过') }}</span>
            </div>
            <div v-if="!(center.upcoming || []).length" class="sc-empty">{{ $t('暂无下一计划') }}</div>
          </div>
          <div class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-tray-full</v-icon>{{ $t('队列状态') }}</div>
            <div v-for="r in center.queue || []" :key="'q' + r.id" class="ac-row">
              <span class="ac-name">{{ r.name }}</span>
              <span :style="{ color: statusOf(r.status).color }">{{ $t(statusOf(r.status).label) }}</span>
            </div>
            <div v-if="!(center.queue || []).length" class="sc-empty">{{ $t('队列为空') }}</div>
            <div class="sc-section" style="margin-top:14px"><v-icon size="15">mdi-target</v-icon>{{ $t('每目标进度') }}</div>
            <div v-for="t in center.targetProgress || []"
              :key="`${t.run_id}:${t.target_id}:${t.step_id}`" class="ac-row">
              <span class="ac-name">{{ t.target_label || t.target_id || $t('未知目标') }}</span>
              <code v-if="t.target_id">{{ t.target_id }}</code>
              <span v-if="t.action" class="muted">{{ t.action }}</span>
              <span class="sc-tag" :class="{ ok: t.status === 'success',
                danger: t.status === 'failed', warn: !t.sampled }">
                {{ $t(targetStatusLabel(t.status)) }}</span>
              <span v-if="t.error" class="ac-err">{{ t.error }}</span>
            </div>
            <div v-if="!(center.targetProgress || []).length" class="sc-empty">{{ $t('暂无目标采样') }}</div>
            <p v-if="center.unsampledRuns" class="sc-hint">
              {{ $t('{0} 次运行无目标级采样，已如实标为未采样，不显示成功', [center.unsampledRuns]) }}</p>
          </div>
          <div class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-clipboard-check-outline</v-icon>{{ $t('暂停审批与取消核对') }}</div>
            <div v-for="r in center.awaitingApproval || []" :key="'a' + r.id" class="ac-row">
              <span class="ac-name">{{ r.name }}</span><span class="sc-tag warn">{{ $t('等待审批') }}</span>
              <button class="lm-btn ghost" @click="emit('open-task', r.id)">{{ $t('去处理') }}</button>
            </div>
            <div v-for="r in center.needsReconcile || []" :key="'n' + r.id" class="ac-row">
              <span class="ac-name">{{ r.name }}</span>
              <span :style="{ color: statusOf(r.status).color }">{{ $t(statusOf(r.status).label) }}</span>
              <span class="muted">{{ $t('取消/未知结果须核对目标实际状态') }}</span>
            </div>
            <div v-if="!(center.awaitingApproval || []).length && !(center.needsReconcile || []).length"
              class="sc-empty">{{ $t('暂无待审批或待核对项') }}</div>
            <div class="sc-section" style="margin-top:14px"><v-icon size="15">mdi-restart</v-icon>{{ $t('失败目标重试') }}</div>
            <div v-for="r in center.failed || []" :key="'f' + r.id" class="ac-row">
              <span class="ac-name">{{ r.name }}</span>
              <span :style="{ color: statusOf(r.status).color }">{{ $t(statusOf(r.status).label) }}</span>
              <FailureNextSteps v-if="failedRuns[r.id]?.run" :run="failedRuns[r.id].run"
                :recent-runs="failedRuns[r.id].recent"
                @retry="dispatchSceneIntent" @edit-task="emit('open-task', r.id)" />
              <button v-else class="lm-btn ghost" @click="emit('retry-task', r.id)">{{ $t('看执行历史') }}</button>
            </div>
            <div v-if="!(center.failed || []).length" class="sc-empty">{{ $t('暂无失败项') }}</div>
            <p class="sc-hint">{{ $t('重试按冻结的规格与失败目标进行，不整任务重跑，避免重复已成功的写入') }}</p>
          </div>
        </div>

        <!-- 动态学习：成功率/耗时趋势/失败模式/下次风险/优化建议 -->
        <div class="sc-card ac-panel" style="margin-top:12px">
          <div class="sc-section"><v-icon size="15">mdi-brain</v-icon>{{ $t('动态学习') }}
            <span class="sc-tag" :class="{ ok: learning.source === 'backend', warn: learning.source !== 'backend' }">
              {{ learning.source === 'backend' ? $t('桌面后端数据') : $t('本地回退数据') }}</span>
            <span v-if="learning.calibration?.verified" class="muted">
              {{ $t('预测校准：已验证 {0} 次，命中 {1} 次，准确率 {2}',
                [learning.calibration.verified, learning.calibration.hits,
                 pct(learning.calibration.accuracy)]) }}</span>
          </div>
          <div v-if="learning.quiet?.active" class="ac-quiet">
            <v-icon size="15">mdi-moon-waning-crescent</v-icon>
            <span>{{ learning.quiet.text ? $t(learning.quiet.text) : $t('安静时段中') }}</span>
            <span class="muted">{{ $t('安静时段不打扰：优化建议仅静默展示，采纳请等安静时段结束') }}</span>
          </div>
          <div v-for="lt in learning.tasks || []" :key="'learn' + lt.id" class="ac-learn">
            <div class="ac-row">
              <span class="ac-name" @click="emit('open-task', lt.id)">{{ lt.name }}</span>
              <span class="muted">{{ $t('成功率') }} <b>{{ pct(lt.learning.success_rate) }}</b></span>
              <span class="muted">{{ $t('样本 {0} 次', [lt.learning.runs ?? 0]) }}</span>
              <span class="muted">{{ $t('平均耗时') }} {{ dur(lt.learning.avg_duration_secs) }}</span>
              <span class="muted">P95 {{ dur(lt.learning.p95_duration_secs) }}</span>
              <span v-if="lt.learning.duration_trend_per_day != null" class="muted">
                {{ $t('耗时趋势') }}
                <span :class="lt.learning.duration_trend_per_day > 0 ? 'ac-err' : 'ac-ok'">
                  {{ trendText(lt.learning.duration_trend_per_day) }}</span></span>
              <span v-if="lt.learning.best_hour != null" class="muted">
                {{ $t('最佳时段 {0} 点', [lt.learning.best_hour]) }}</span>
              <span v-if="lt.learning.worst_hour != null" class="muted">
                {{ $t('最差时段 {0} 点', [lt.learning.worst_hour]) }}</span>
            </div>
            <div v-if="lt.learning.failure_modes?.length" class="ac-row">
              <span class="muted">{{ $t('失败模式') }}</span>
              <span v-for="m in lt.learning.failure_modes" :key="m.kind" class="sc-tag danger">
                {{ $t(failureKindLabel(m.kind)) }} × {{ m.count }}（{{ pct(m.share) }}）</span>
            </div>
            <p v-if="lt.learning.habit_note" class="sc-hint">{{ $t(lt.learning.habit_note) }}</p>
            <div class="ac-row">
              <span class="muted">{{ $t('下次运行风险') }}</span>
              <span class="sc-tag" :class="riskClass(lt.prediction.risk_level)">
                {{ $t(riskLabel(lt.prediction.risk_level)) }}<template
                  v-if="lt.prediction.risk_score != null"> · {{ pct(lt.prediction.risk_score) }}</template></span>
              <span v-if="lt.prediction.est_duration_secs != null" class="muted">
                {{ $t('预计耗时') }} {{ dur(lt.prediction.est_duration_secs) }}</span>
              <span v-if="lt.prediction.likely_failure" class="muted">
                {{ $t('最可能失败') }}：{{ $t(failureKindLabel(lt.prediction.likely_failure)) }}</span>
              <span v-if="lt.prediction.confidence != null" class="muted">
                {{ $t('置信度') }} {{ pct(lt.prediction.confidence) }}</span>
            </div>
            <div v-if="lt.prediction.basis?.length" class="ac-basis">
              <span class="muted">{{ $t('预测依据') }}：</span>
              <span v-for="(b, i) in lt.prediction.basis" :key="i">{{ $t(b) }}{{ i < lt.prediction.basis.length - 1 ? '；' : '' }}</span>
            </div>
            <div v-for="s in lt.suggestions || []" :key="s.id || s.title"
              class="ac-suggest" :class="{ quiet: learning.quiet?.active }">
              <v-icon size="14">mdi-lightbulb-outline</v-icon>
              <span><b>{{ $t(s.title) }}</b>
                <span v-if="s.reason" class="muted"> · {{ $t(s.reason) }}</span>
                <span v-if="s.basis" class="muted">（{{ $t('依据') }}：{{ $t(s.basis) }}）</span>
                <span v-if="s.confidence != null" class="muted">
                  {{ $t('置信度') }} {{ pct(s.confidence) }}</span>
                <span v-if="s.patch?.desc" class="muted"> · {{ $t(s.patch.desc) }}</span></span>
              <span class="sp"></span>
              <button v-if="!learning.quiet?.active" class="lm-btn ghost"
                @click="adoptSuggestion(lt, s)">{{ $t('一键采纳') }}</button>
              <span v-else class="muted">{{ $t('静默展示') }}</span>
            </div>
          </div>
          <div v-if="!(learning.tasks || []).length" class="sc-empty">
            {{ $t('暂无学习结论：任务多跑几次后这里会给出成功率、耗时趋势与下次风险预测') }}</div>
          <p class="sc-hint">{{ $t('采纳只复制修改建议并带入任务编辑器确认，不会擅自修改任务') }}</p>
        </div>
      </section>

      <!-- 动作注册表 -->
      <section v-else-if="tab === 'registry'">
        <div class="ac-tools">
          <div class="sc-search" style="width:220px">
            <v-icon size="15">mdi-magnify</v-icon>
            <input v-model="regQuery" class="lm-input" :placeholder="$t('搜索动作 / 分类')">
          </div>
          <button v-for="g in regGroups" :key="g" class="sc-chip" :class="{ on: regGroup === g }"
            @click="regGroup = regGroup === g ? '' : g">{{ $t(g) }}</button>
          <span class="muted">{{ $t('共 {0} 个动作', [filteredActions.length]) }}</span>
        </div>
        <div class="ac-reg">
          <div v-for="a in filteredActions" :key="a.id" class="sc-card ac-action"
            :class="{ disabled: a.supported !== true }">
            <div class="ac-action-head">
              <b>{{ $t(a.label) }}</b><code>{{ a.id }}</code>
              <span class="sc-tag">{{ $t(a.group) }}</span>
              <span class="sc-tag" :class="{ danger: a.danger }">{{ $t(effectLabel(a.effect)) }}</span>
              <span v-if="a.danger" class="sc-tag danger">{{ $t('危险') }}</span>
              <span class="sp"></span>
              <button class="lm-btn ghost" :disabled="a.supported !== true || !a.preview"
                :title="a.supported !== true ? $t(a.unsupportedReason || '不支持') : ''"
                @click="previewAction(a)">{{ $t('预览') }}</button>
              <button class="lm-btn ghost" :disabled="a.supported !== true"
                :title="a.supported !== true ? $t(a.unsupportedReason || '不支持') : ''"
                @click="addToDag(a)">{{ $t('加入编排') }}</button>
            </div>
            <div class="ac-action-meta">
              <span>{{ $t('目标兼容') }}：{{ a.targets.map(t => $t(targetLabel(t))).join('、') }}</span>
              <span>{{ $t('参数') }}：{{ a.params.join(', ') || '—' }}</span>
            </div>
            <div v-if="a.supported !== true" class="ac-unsupported">
              <v-icon size="14">mdi-alert-circle-outline</v-icon>{{ $t(a.unsupportedReason || '不支持') }}
            </div>
          </div>
        </div>
        <div v-if="previewResult" class="sc-card ac-panel" style="margin-top:12px">
          <div class="sc-section"><v-icon size="15">mdi-eye-outline</v-icon>{{ $t('影响预览') }}</div>
          <pre class="sc-output">{{ JSON.stringify(previewResult, null, 2) }}</pre>
        </div>
      </section>

      <!-- DAG 编排 -->
      <section v-else-if="tab === 'dag'">
        <div class="ac-tools">
          <button class="lm-btn" @click="addNode()"><v-icon size="15">mdi-plus</v-icon>{{ $t('添加节点') }}</button>
          <button class="lm-btn" @click="addEdge"><v-icon size="15">mdi-arrow-right</v-icon>{{ $t('添加边') }}</button>
          <button class="lm-btn primary" @click="validateDag">{{ $t('校验编排') }}</button>
          <input v-model="dagName" class="lm-input" style="width:180px" :placeholder="$t('任务名称（保存为停用任务）')">
          <button class="lm-btn" @click="saveDagAsTask">{{ $t('保存为任务') }}</button>
          <span v-if="dagResult" class="sc-tag" :class="{ ok: dagResult.ok, danger: !dagResult.ok }">
            {{ dagResult.ok ? $t('校验通过') : $t('校验未通过') }}</span>
          <span class="muted">{{ $t('分支用边条件、并行用同层无依赖、汇合用多入边；审批作屏障不能进并行组') }}</span>
        </div>
        <div v-for="(n, i) in dag.nodes" :key="i" class="sc-card ac-node">
          <input v-model="n.id" class="lm-input" style="width:80px" :placeholder="$t('节点 id')">
          <select v-model="n.action" class="lm-input" style="width:auto">
            <option v-for="a in actions" :key="a.id" :value="a.id" :disabled="a.supported !== true">
              {{ $t(a.label) }}{{ a.supported !== true ? '（' + $t('不支持新建') + '）' : '' }}
            </option>
          </select>
          <select v-model="n.target_type" class="lm-input" style="width:auto">
            <option v-for="t in TARGET_TYPES" :key="t" :value="t">{{ $t(targetLabel(t)) }}</option>
          </select>
          <label class="ac-field">{{ $t('超时（秒，0 为默认）') }}
            <input v-model.number="n.timeout_secs" type="number" min="0" class="lm-input" style="width:80px"></label>
          <label class="ac-field"><input v-model="n.approval" type="checkbox"> {{ $t('需审批') }}</label>
          <input v-model="n.target_asset_id" class="lm-input" style="width:130px"
            :placeholder="$t('目标连接 ID（可空）')" :title="$t('节点自己的实际目标，保存后按此执行')">
          <select v-model="n.join_policy" class="lm-input" style="width:auto"
            :title="$t('汇合策略：全部入边满足才跑，或任一入边满足即跑')">
            <option value="all">{{ $t('全部入边') }}</option>
            <option value="any">{{ $t('任一入边') }}</option>
          </select>
          <input v-model="n.parallel_group" class="lm-input" style="width:110px" :placeholder="$t('并行组（可空）')">
          <select v-model="n.rollback" class="lm-input" style="width:auto" :title="$t('回滚节点')">
            <option value="">{{ $t('无回滚') }}</option>
            <option v-for="o in dag.nodes" :key="o.id" :value="o.id">{{ $t('回滚到 {0}', [o.id]) }}</option>
          </select>
          <input v-if="n.action === 'subtask'" v-model="n.subtask_id" class="lm-input"
            style="width:140px" :placeholder="$t('子任务 ID')">
          <button class="lm-icon-btn" :title="$t('删除节点')" @click="removeNode(i)">
            <v-icon size="15">mdi-delete-outline</v-icon></button>
        </div>
        <div v-for="(e, i) in dag.edges" :key="'e' + i" class="ac-edge">
          <select v-model="e.from" class="lm-input" style="width:auto">
            <option v-for="n in dag.nodes" :key="n.id" :value="n.id">{{ n.id }}</option></select>
          <v-icon size="15">mdi-arrow-right</v-icon>
          <select v-model="e.to" class="lm-input" style="width:auto">
            <option v-for="n in dag.nodes" :key="n.id" :value="n.id">{{ n.id }}</option></select>
          <select v-model="e.condition" class="lm-input" style="width:auto"
            :title="$t('边谓词：前驱成功/失败/总是（终结后）才跑后继')">
            <option value="">{{ $t('成功后（默认）') }}</option>
            <option value="success">{{ $t('成功后') }}</option>
            <option value="failure">{{ $t('失败后') }}</option>
            <option value="always">{{ $t('总是') }}</option>
          </select>
          <button class="lm-icon-btn" :title="$t('删除边')" @click="dag.edges.splice(i, 1)">
            <v-icon size="15">mdi-delete-outline</v-icon></button>
        </div>
        <div v-if="dagResult" class="ac-dag-msg">
          <div v-for="e in dagResult.errors" :key="e" class="ac-err">{{ e }}</div>
          <div v-for="w in dagResult.warnings" :key="w" class="ac-warn">{{ w }}</div>
        </div>
        <div class="ac-grid2">
          <div class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-graph-outline</v-icon>{{ $t('运行图') }}</div>
            <svg class="ac-svg" :viewBox="`0 0 ${svgSize.w} ${svgSize.h}`">
              <line v-for="(l, i) in svgLines" :key="i" :x1="l.x1" :y1="l.y1" :x2="l.x2" :y2="l.y2"
                stroke="var(--muted)" stroke-width="1.5" marker-end="url(#ac-arrow)" />
              <defs><marker id="ac-arrow" markerWidth="8" markerHeight="8" refX="7" refY="3" orient="auto">
                <path d="M0,0 L7,3 L0,6 Z" fill="var(--muted)" /></marker></defs>
              <g v-for="p in svgNodes" :key="p.id">
                <rect :x="p.x" :y="p.y" width="130" height="40" rx="8"
                  fill="var(--surface-2)" stroke="var(--border-soft)" />
                <text :x="p.x + 65" :y="p.y + 17" text-anchor="middle" class="ac-svg-t">{{ p.id }}</text>
                <text :x="p.x + 65" :y="p.y + 33" text-anchor="middle" class="ac-svg-s">{{ p.label }}</text>
              </g>
            </svg>
          </div>
          <div class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-code-json</v-icon>JSON</div>
            <textarea v-model="dagJson" class="lm-input ac-json" rows="12" spellcheck="false"
              @input="jsonDirty = true"></textarea>
            <div class="ac-tools" style="margin-top:8px">
              <button class="lm-btn" :disabled="!jsonDirty" @click="applyJson">{{ $t('应用 JSON 到表单') }}</button>
              <span v-if="jsonError" class="ac-err">{{ jsonError }}</span>
              <span v-else class="muted">{{ $t('表单与 JSON 双向同步') }}</span>
            </div>
          </div>
        </div>
      </section>

      <!-- 备份恢复 -->
      <section v-else-if="tab === 'backup'">
        <div class="sc-card ac-panel">
          <div class="sc-section"><v-icon size="15">mdi-backup-restore</v-icon>{{ $t('备份校验与恢复演练') }}</div>
          <p class="sc-hint">{{ $t('按 backup ID 解析备份目录中的实际清单与文件，后端流式校验长度与 sha256 并生成证据；缺失为未知，不判通过') }}</p>
          <div class="ac-form">
            <label class="ac-field">{{ $t('备份 ID') }}
              <input v-model="backup.backup_id" class="lm-input" style="width:220px"
                :placeholder="$t('如 backup-xxxx')"></label>
            <label class="ac-field">{{ $t('备份目录') }}
              <input v-model="backup.dir" class="lm-input" style="width:200px"
                placeholder="~/lmdesk-backups"></label>
            <label class="ac-field">{{ $t('保留份数') }}
              <input v-model.number="backup.keep_count" type="number" min="0" class="lm-input" style="width:80px"></label>
            <label class="ac-field">{{ $t('保留天数') }}
              <input v-model.number="backup.keep_days" type="number" min="0" class="lm-input" style="width:80px"></label>
            <label class="ac-field">{{ $t('演练目标（隔离）') }}
              <input v-model="backup.drill_target" class="lm-input" style="width:160px"
                :placeholder="$t('隔离测试实例')"></label>
            <label class="ac-field">{{ $t('生产目标') }}
              <input v-model="backup.prod_target" class="lm-input" style="width:160px"></label>
          </div>
          <button class="lm-btn primary" @click="verifyBackup">{{ $t('校验备份') }}</button>
          <div v-if="backupResult" style="margin-top:12px">
            <div class="ac-row"><span>{{ $t('校验状态') }}</span>
              <span class="sc-tag" :class="{ ok: backupResult.status === 'verified',
                danger: backupResult.status === 'failed',
                warn: backupResult.status === 'unknown' }">
                {{ $t(backupStatusLabel(backupResult.status)) }}</span>
              <span v-if="backupResult.manifest" class="muted">
                {{ backupResult.manifest.asset_name }} · {{ backupResult.manifest.file }}
                · {{ backupResult.manifest.bytes }} B</span></div>
            <div v-for="c in backupResult.checks" :key="c.key" class="ac-row">
              <v-icon size="15" :color="c.state === 'ok' ? 'var(--success)'
                : c.state === 'failed' ? 'var(--danger)' : 'var(--warning)'">
                {{ c.state === 'ok' ? 'mdi-check-circle'
                  : c.state === 'failed' ? 'mdi-close-circle-outline'
                  : 'mdi-help-circle-outline' }}</v-icon>
              <span>{{ $t(c.label) }}</span>
              <span class="muted">{{ $t(checkStateLabel(c.state)) }}</span>
            </div>
            <div v-for="e in backupResult.evidence || []" :key="e.path" class="ac-row">
              <code>{{ e.path }}</code>
              <span class="muted">{{ $t('实际') }} {{ e.actual_size ?? '—' }} B</span>
              <code v-if="e.actual_sha256">sha256:{{ e.actual_sha256.slice(0, 16) }}…</code>
              <span v-if="e.error" class="ac-warn">{{ e.error }}</span>
            </div>
            <p class="sc-hint">{{ $t(backupResult.note) }}</p>
          </div>
        </div>
      </section>

      <!-- 监控告警 -->
      <section v-else-if="tab === 'alert'">
        <div class="sc-card ac-panel">
          <div class="sc-section"><v-icon size="15">mdi-bell-alert-outline</v-icon>{{ $t('监控告警规则') }}</div>
          <div class="ac-form">
            <label class="ac-field">{{ $t('指标') }}
              <select v-model="alert.metric" class="lm-input" style="width:auto">
                <option value="cpu">CPU</option><option value="memory">{{ $t('内存') }}</option>
                <option value="disk">{{ $t('磁盘') }}</option>
              </select></label>
            <label class="ac-field">{{ $t('阈值（≥ 触发）') }}
              <input v-model.number="alert.threshold" type="number" class="lm-input" style="width:90px"></label>
            <label class="ac-field">{{ $t('持续时长（秒）') }}
              <input v-model.number="alert.duration_secs" type="number" min="0" class="lm-input" style="width:90px"></label>
            <label class="ac-field">{{ $t('重复告警静默（秒）') }}
              <input v-model.number="alert.silence_secs" type="number" min="0" class="lm-input" style="width:90px"></label>
            <label class="ac-field"><input v-model="alert.acknowledged" type="checkbox">{{ $t('已确认（静默期内不重复通知）') }}</label>
            <label class="ac-field">{{ $t('恢复条件') }}
              <input v-model="alert.recovery" class="lm-input" style="width:200px"></label>
          </div>
          <div class="sc-hint">{{ $t('样本：每行一个数值（按 30 秒间隔），或「秒偏移,数值」') }}</div>
          <textarea v-model="alertSamples" class="lm-input ac-json" rows="5" spellcheck="false"></textarea>
          <button class="lm-btn primary" style="margin-top:8px" @click="evalAlert">{{ $t('评估告警') }}</button>
          <button class="lm-btn" style="margin-top:8px" @click="saveAlertRule">{{ $t('存为共享告警规则') }}</button>
          <span class="sc-hint">{{ $t('与监控常驻采样、自动化指标触发器共用同一份阈值（conn/memory/duration_secs）') }}</span>
          <div v-if="alertResult" style="margin-top:12px">
            <div class="ac-row"><span>{{ $t('状态') }}</span>
              <span class="sc-tag" :class="{ danger: alertResult.state === 'firing', ok: alertResult.state !== 'firing' }">
                {{ $t(alertStateLabel(alertResult.state)) }}</span>
              <span v-if="alertResult.silenced" class="sc-tag warn">{{ $t('静默中') }}</span>
              <span class="muted">{{ alertResult.shouldNotify ? $t('应发送通知') : $t('不发送通知') }}</span>
            </div>
            <div class="sc-section" style="margin-top:10px"><v-icon size="15">mdi-link-variant</v-icon>{{ $t('证据链') }}</div>
            <div v-for="(e, i) in alertResult.evidence" :key="i" class="ac-row">
              <span class="muted">+{{ e.at }}s</span><span>{{ e.value }}</span>
              <span :class="e.over ? 'ac-err' : 'muted'">{{ e.over ? $t('超阈值') : $t('正常') }}</span>
              <span class="muted">{{ $t(alertStateLabel(e.state)) }}</span>
            </div>
          </div>
        </div>
      </section>

      <div class="sc-card ac-panel" style="margin-top:12px" v-if="tab === 'alert'">
        <div class="sc-section"><v-icon size="15">mdi-bell-alert-outline</v-icon>{{ $t('告警中心') }}</div>
        <div v-for="inc in alertCenter.incidents" :key="inc.id" class="ac-row">
          <span class="sc-tag" :class="inc.state === 'recovered' ? 'ok' : 'danger'">
            {{ inc.state === 'recovered' ? $t('已恢复') : $t('告警中') }}</span>
          <span>{{ inc.source_name || inc.source_id }} · {{ $t(METRIC_LABEL[inc.metric] || inc.metric) }}
            {{ Math.round(inc.value) }}%（{{ $t('阈值') }} {{ inc.threshold }}%，×{{ inc.count }}）</span>
          <AlertNextSteps v-if="inc.state !== 'recovered'" :incident="inc" manage />
        </div>
        <div v-if="!alertCenter.incidents.length" class="sc-empty">{{ $t('暂无告警；监控采样超阈值持续达标后在此出现') }}</div>
      </div>

      <!-- AI 草稿 -->
      <section v-else-if="tab === 'ai'">
        <div class="sc-card ac-panel">
          <div class="sc-section"><v-icon size="15">mdi-robot-outline</v-icon>{{ $t('任务起草') }}</div>
          <p class="sc-hint">{{ $t('本地规则快速起草是关键词解析、不是语言模型；使用已配置模型起草时模型只生成 schema 草稿，后端做能力校验与影响预览、危险动作强制审批。两者都不自动授权、不直接执行，启用前须人工确认') }}</p>
          <textarea v-model="aiText" class="lm-input ac-json" rows="3"
            :placeholder="$t('用一句话描述：如 每晚备份数据库，完了通知我')"></textarea>
          <button class="lm-btn primary" style="margin-top:8px" @click="makeDraft">{{ $t('本地规则快速起草') }}</button>
          <button class="lm-btn" style="margin-top:8px" :disabled="modelDrafting"
            @click="makeModelDraft">{{ modelDrafting ? $t('模型起草中…') : $t('使用已配置模型起草') }}</button>
          <div v-if="pendingAiDraft" class="ac-row" style="margin-top:10px">
            <span class="sc-tag warn">{{ $t('待确认草稿') }}</span>
            <b>{{ pendingAiDraft.name || $t('AI 自动化草稿') }}</b>
            <span class="muted">{{ $t('与 Agent 建议共用同一存储，确认页为任务编辑器') }}</span>
            <button class="lm-btn" @click="confirmPendingDraft">{{ $t('打开编辑器确认') }}</button>
          </div>
          <div v-if="aiResult" style="margin-top:12px">
            <div class="ac-row"><b>{{ aiResult.draft.name }}</b>
              <span class="sc-tag">{{ aiResult.source === 'model'
                ? $t('模型起草') : $t('本地规则起草') }}</span>
              <span class="sc-tag">{{ $t(aiResult.draft.schedule) }}</span>
              <span class="sc-tag warn">{{ $t('停用草稿，未授权') }}</span>
              <span v-if="aiResult.preserved" class="sc-tag danger">{{ $t('起草失败，草稿已保留') }}</span></div>
            <div v-if="aiResult.error" class="ac-row ac-err">{{ aiResult.error }}</div>
            <div v-for="e in aiResult.validation_errors || []" :key="e" class="ac-row ac-err">{{ e }}</div>
            <div v-for="n in aiResult.draft.nodes" :key="n.id" class="ac-row">
              <code>{{ n.id }}</code><span>{{ $t(n.name) }}</span><code>{{ n.action }}</code>
              <span v-if="n.approval" class="sc-tag danger">{{ $t('需审批') }}</span>
            </div>
            <pre class="sc-output">{{ JSON.stringify(aiResult.preview, null, 2) }}</pre>
            <div v-if="aiResult.draft.target_label" class="ac-row">
              <span class="muted">{{ $t('匹配目标') }}</span><span>{{ aiResult.draft.target_label }}</span></div>
            <div v-for="m in (aiResult.missing || aiResult.draft.missing || [])" :key="m" class="ac-row ac-err">{{ m }}</div>
            <div v-for="m in (aiResult.ambiguities || [])" :key="m" class="ac-row ac-warn">{{ m }}</div>
            <button v-if="aiResult.draft.nodes.length" class="lm-btn" @click="draftToDag">{{ $t('把草稿带入 DAG 编排确认') }}</button>
            <button v-if="aiResult.draft.nodes.length" class="lm-btn primary" @click="saveDraftAsTask">{{ $t('保存为任务（停用）') }}</button>
          </div>
          <div class="sc-section" style="margin-top:16px"><v-icon size="15">mdi-stethoscope</v-icon>{{ $t('失败分析建议') }}</div>
          <textarea v-model="failText" class="lm-input ac-json" rows="2"
            :placeholder="$t('粘贴失败原因，如 connection timeout')"></textarea>
          <button class="lm-btn" style="margin-top:8px" @click="analyzeFailure">{{ $t('分析失败') }}</button>
          <div v-for="a in failAdvice" :key="a" class="ac-row">
            <v-icon size="14">mdi-lightbulb-outline</v-icon><span>{{ $t(a) }}</span>
          </div>
        </div>
      </section>

      <!-- 团队复用 -->
      <section v-else-if="tab === 'team'">
        <div class="sc-card ac-panel">
          <div class="sc-section"><v-icon size="15">mdi-account-group-outline</v-icon>{{ $t('团队复用与模板导出') }}</div>
          <div class="ac-form">
            <label class="ac-field">{{ $t('选择自动化') }}
              <select v-model="teamTaskId" class="lm-input" style="width:auto">
                <option value="">{{ $t('（空模板）') }}</option>
                <option v-for="t in tasks" :key="t.id" :value="t.id">{{ t.name }}</option>
              </select></label>
            <label class="ac-field">{{ $t('模板版本') }}
              <input v-model.number="teamVersion" type="number" min="1" class="lm-input" style="width:80px"></label>
            <label class="ac-field">{{ $t('变量组（逗号分隔，密钥只留 SecretRef）') }}
              <input v-model="teamVarGroups" class="lm-input" style="width:220px"
                :placeholder="$t('如 生产环境, 通知渠道')"></label>
          </div>
          <button class="lm-btn primary" @click="exportTeam">{{ $t('导出模板（审计）') }}</button>
          <div v-if="teamResult" style="margin-top:12px">
            <div class="ac-row"><span>{{ $t('连接重映射') }}</span>
              <span v-for="(m, i) in teamResult.connectionRemap" :key="i" class="sc-tag">
                {{ m.from || '—' }} → {{ $t('导入方重映射') }}</span>
              <span v-if="!teamResult.connectionRemap.length" class="muted">{{ $t('无连接目标') }}</span></div>
            <div class="ac-row"><span>{{ $t('权限') }}</span><span class="muted">{{ $t(teamResult.permissions.note) }}</span></div>
            <div class="ac-row"><span>{{ $t('审计导出') }}</span>
              <span class="muted">{{ teamResult.audit.map(a => a.event + ' · ' + a.at).join('；') }}</span></div>
            <div class="ac-row"><span>{{ $t('归档') }}</span><span class="muted">{{ $t(teamResult.archive.note) }}</span></div>
            <pre class="sc-output">{{ JSON.stringify(teamResult, null, 2) }}</pre>
            <button class="lm-btn" @click="copyTeam">{{ $t('复制导出 JSON') }}</button>
          </div>
        </div>
      </section>

      <!-- 后台 Worker -->
      <section v-else-if="tab === 'worker'">
        <div class="sc-card ac-panel">
          <div class="sc-section"><v-icon size="15">mdi-cog-outline</v-icon>{{ $t('后台 Worker') }}</div>
          <p class="sc-hint">{{ $t(worker.current) }}</p>
          <p class="sc-hint">{{ $t(worker.sleepNote) }}</p>
          <div class="ac-grid2" style="margin-top:8px">
            <div v-for="m in worker.modes || []" :key="m.mode" class="sc-card ac-panel">
              <div class="ac-row"><b>{{ $t(m.label) }}</b>
                <span class="sc-tag" :class="{ ok: m.available, warn: !m.available }">
                  {{ m.available ? $t('可用') : $t('未验证，不宣称可用') }}</span></div>
              <p class="sc-hint">{{ $t(m.implementation) }}</p>
              <p class="sc-hint">{{ $t(m.note) }}</p>
            </div>
          </div>
          <div class="sc-section" style="margin-top:14px"><v-icon size="15">mdi-heart-pulse</v-icon>{{ $t('Worker 状态') }}</div>
          <div class="ac-row"><span class="muted">Worker ID</span>
            <code>{{ worker.status?.worker_id || $t('未知') }}</code>
            <span class="muted">{{ $t('模式') }}</span>
            <span>{{ worker.status?.mode ? $t(modeLabel(worker.status.mode)) : $t('未知') }}</span>
            <span class="muted">{{ $t('启动') }}</span>
            <span>{{ worker.status?.started_at ? fmt(worker.status.started_at) : '—' }}</span>
            <span class="muted">{{ $t('最后心跳') }}</span>
            <span>{{ worker.status?.last_heartbeat_at ? fmt(worker.status.last_heartbeat_at) : '—' }}</span>
            <span class="sc-tag" :class="{ ok: worker.status?.heartbeat_fresh, warn: !worker.status?.heartbeat_fresh }">
              {{ worker.status?.heartbeat_fresh ? $t('心跳新鲜') : $t('无新鲜心跳') }}</span></div>
          <div class="ac-row"><span class="muted">{{ $t('连接库') }}</span>
            <span class="sc-tag" :class="{ ok: worker.status?.store_lock === 'unlocked',
              warn: worker.status?.store_lock !== 'unlocked' }">
              {{ $t(storeLockLabel(worker.status?.store_lock)) }}</span>
            <span class="muted">{{ $t('冷启动验证') }}</span>
            <span>{{ worker.status?.cold_start_verified ? $t('已验证') : $t('未验证') }}</span>
            <span class="muted">{{ $t('安装验证') }}</span>
            <span>{{ worker.status?.install_verified ? $t('已验证') : $t('未验证') }}</span>
            <span class="muted">{{ $t('明文存主密码') }}</span>
            <span>{{ $t('否') }}</span></div>
        </div>
        <div class="ac-grid2" style="margin-top:12px">
          <div v-for="p in worker.plans" :key="p.platform" class="sc-card ac-panel">
            <div class="sc-section"><v-icon size="15">mdi-server-outline</v-icon>{{ p.name }}</div>
            <div class="ac-row"><span class="muted">{{ $t('机制') }}</span><span>{{ p.mechanism }}</span>
              <span class="sc-tag warn">{{ $t('仅安装计划，未安装验证') }}</span></div>
            <div class="ac-row"><span class="muted">{{ $t('位置') }}</span><code>{{ p.location }}</code></div>
            <div v-if="p.workdir" class="ac-row"><span class="muted">{{ $t('工作目录') }}</span><code>{{ p.workdir }}</code></div>
            <div v-if="p.log_path" class="ac-row"><span class="muted">{{ $t('日志') }}</span><code>{{ p.log_path }}</code></div>
            <div v-for="f in p.files || []" :key="f.path" class="ac-row">
              <span class="muted">{{ $t('计划文件') }}</span><code>{{ f.path }}</code></div>
            <p class="sc-hint">{{ $t(p.note) }}</p>
          </div>
        </div>
      </section>
    </div>
  </div>
</template>
<script setup>
// 自动化中心：运行中心/动作注册表/DAG 编排/备份恢复/监控告警/AI 草稿/
// 团队复用/后台 Worker 八个页签。后端 automation_* 优先，失败本地回退
// （api/automation.js），页签头如实标注数据来源。
import { computed, onMounted, reactive, ref, watch } from 'vue'
import './schedule.css'
import { automationRegistry, automationRunCenter, automationValidateDag,
  automationPreview, automationWorkerPlan, automationBackupVerify,
  automationAlertEval, automationAgentDraft, automationModelDraft,
  automationTeamExport,
  automationLearning,
  validateDagLocal, failureAdviceLocal, TARGET_TYPES } from '../../api/automation.js'
import { statusOf } from './schedule-meta.js'
import FailureNextSteps from './FailureNextSteps.vue'
import AlertNextSteps from '../monitor/AlertNextSteps.vue'
import { dispatchSceneIntent, takePendingDraft }
  from '../../app-intent.js'
import { alertCenter, loadAlertCenter, saveAlertRules, normalizeAlertRule,
  METRIC_LABEL } from '../../api/alert-engine.js'
import { scheduleRuns, validateDagIr } from '../../api/schedule.js'
import { t as $t } from '../../locales/index.js'

const props = defineProps({ tasks: { type: Array, default: () => [] },
  assets: { type: Array, default: () => [] } })
const emit = defineEmits(['toast', 'open-task', 'retry-task', 'adopt-suggestion', 'save-dag'])
const TABS = [
  { v: 'run', label: '运行中心', icon: 'mdi-play-circle-outline' },
  { v: 'registry', label: '动作注册表', icon: 'mdi-format-list-bulleted' },
  { v: 'dag', label: 'DAG 编排', icon: 'mdi-graph-outline' },
  { v: 'backup', label: '备份恢复', icon: 'mdi-backup-restore' },
  { v: 'alert', label: '监控告警', icon: 'mdi-bell-alert-outline' },
  { v: 'ai', label: '任务起草', icon: 'mdi-robot-outline' },
  { v: 'team', label: '团队复用', icon: 'mdi-account-group-outline' },
  { v: 'worker', label: '后台 Worker', icon: 'mdi-cog-outline' },
]
const tab = ref('run')
const source = ref('local')
const actions = ref([])
const center = ref({})
const learning = ref({ tasks: [], calibration: {}, quiet: {}, source: 'local' })
const worker = ref({ plans: [], current: '', sleepNote: '' })
const fmt = (sec) => sec ? new Date(sec * 1000).toLocaleString() : '—'
const effectLabel = (e) => ({ read: '只读', write: '写入', mixed: '视参数', control: '流程控制' }[e] || e)
const targetLabel = (t) => ({ local: '本机', ssh: 'SSH 主机', docker: 'Docker 容器',
  database: '数据库连接', redis: 'Redis 连接', any: '不绑定目标' }[t] || t)
const alertStateLabel = (s) => ({ ok: '正常', firing: '告警中', recovered: '已恢复' }[s] || s)

const failedRuns = ref({})
async function loadFailedRuns() {
  const out = {}
  for (const r of (center.value.failed || []).slice(0, 10)) {
    try {
      const runs = await scheduleRuns(r.id, 4) || []
      const run = runs.find(x => ['failed', 'timeout', 'partial'].includes(x.status))
        || runs[0]
      if (run) out[r.id] = { run, recent: runs.filter(x => x.id !== run.id).slice(0, 3) }
    } catch { /* 取不到运行记录时回退看历史入口，不编造 */ }
  }
  failedRuns.value = out
}
async function refresh() {
  const [reg, run, wk, learn] = await Promise.all([
    automationRegistry(), automationRunCenter(props.tasks), automationWorkerPlan(),
    automationLearning(props.tasks)])
  actions.value = reg.actions
  center.value = run.data || {}
  learning.value = learn.data || learning.value
  worker.value = wk.data || worker.value
  source.value = reg.source === 'backend' || run.source === 'backend' ? 'backend' : 'local'
  loadAlertCenter()
  loadFailedRuns()
}
watch(() => props.tasks, () => {
  automationRunCenter(props.tasks).then(r => { center.value = r.data || {}; loadFailedRuns() })
  automationLearning(props.tasks).then(r => { learning.value = r.data || learning.value })
})
onMounted(refresh)
defineExpose({ refresh })

// 动态学习展示辅助
const pct = (v) => v == null || Number.isNaN(Number(v)) ? '—'
  : `${Math.round(Number(v) * 100)}%`
const dur = (v) => v == null || Number.isNaN(Number(v)) ? '—'
  : Number(v) >= 60 ? `${(Number(v) / 60).toFixed(1)} min` : `${Math.round(Number(v))} s`
const trendText = (v) => `${Number(v) > 0 ? '+' : ''}${Number(v).toFixed(1)} s/${$t('天')}`
const riskLabel = (l) => ({ low: '低风险', medium: '中风险', high: '高风险',
  unknown: '风险未知' }[l] || l || '风险未知')
const riskClass = (l) => ({ low: 'ok', medium: 'warn', high: 'danger' }[l] || '')
const failureKindLabel = (k) => ({ failed: '执行失败', partial: '部分失败',
  timeout: '超时', unknown: '结果未知', cancelled: '已取消',
  connection: '连接失败', permission: '权限不足' }[k] || k)
async function adoptSuggestion(lt, s) {
  // 采纳只复制 patch 并通知 ScheduleView 带入编辑器确认，不擅自改任务
  try {
    await navigator.clipboard.writeText(JSON.stringify(
      { task_id: lt.id, suggestion_id: s.id, kind: s.kind, patch: s.patch }, null, 2))
  } catch { /* 剪贴板不可用时仍发事件，编辑器里可对照建议手动改 */ }
  emit('adopt-suggestion', { taskId: lt.id, taskName: lt.name, suggestion: s })
  emit('toast', $t('修改建议已复制，请在任务编辑器里确认后再保存'))
}

// 注册表
const regQuery = ref(''), regGroup = ref(''), previewResult = ref(null)
const regGroups = computed(() => [...new Set(actions.value.map(a => a.group))])
const filteredActions = computed(() => actions.value.filter(a =>
  (!regGroup.value || a.group === regGroup.value) &&
  (!regQuery.value || `${a.label} ${a.id} ${a.group}`.toLowerCase()
    .includes(regQuery.value.trim().toLowerCase()))))
async function previewAction(a) {
  const r = await automationPreview({ nodes: [{ id: 'n1', action: a.id,
    target_type: a.targets[0] }] })
  previewResult.value = r.data
}

// DAG 编排
const dag = reactive({ nodes: [
  { id: 'n1', action: 'backup_db', target_type: 'database', timeout_secs: 600,
    approval: false, parallel_group: '', rollback: '', subtask_id: '',
    target_asset_id: '', join_policy: 'all' },
  { id: 'n2', action: 'notify', target_type: 'any', timeout_secs: 60,
    approval: false, parallel_group: '', rollback: '', subtask_id: '',
    target_asset_id: '', join_policy: 'all' },
], edges: [{ from: 'n1', to: 'n2', condition: 'success' }] })
const dagResult = ref(null), dagJson = ref(''), jsonDirty = ref(false), jsonError = ref('')
const dagName = ref('')
// R01 保存前校验必须通过：DAG IR（环/悬空边/不可表达条件/重复 id）
// 与动作支持性任一不过都不保存，不无提示丢弃边或节点。
function dagSaveErrors(nodes, edges) {
  const errors = [...validateDagIr(nodes, edges).errors]
  for (const n of nodes || []) {
    const a = actions.value.find(x => x.id === n.action)
    if (a && a.supported !== true)
      errors.push($t('节点 {0} 使用不支持新建的动作：{1}', [n.id, $t(a.label)]))
  }
  return errors
}
function saveDagAsTask() {
  if (!dag.nodes.length) { emit('toast', $t('编排为空，先添加节点')); return }
  const errors = dagSaveErrors(dag.nodes, dag.edges)
  if (errors.length) {
    dagResult.value = { ok: false, errors, warnings: [] }
    emit('toast', $t('编排校验未通过，未保存：{0}', [errors[0]]))
    return
  }
  // 真保存由 ScheduleView 落库为停用任务（未授权），保存后进编辑器确认
  emit('save-dag', { name: dagName.value.trim() || $t('DAG 编排任务'),
    nodes: JSON.parse(JSON.stringify(dag.nodes)),
    edges: JSON.parse(JSON.stringify(dag.edges)) })
}
watch(dag, () => { if (!jsonDirty.value) dagJson.value = JSON.stringify(dag, null, 2) },
  { deep: true, immediate: true })
function addNode(action = 'health') {
  const id = 'n' + (dag.nodes.length + 1) + Math.random().toString(36).slice(2, 5)
  dag.nodes.push({ id, action, target_type: 'any', timeout_secs: 600,
    approval: false, parallel_group: '', rollback: '', subtask_id: '',
    target_asset_id: '', join_policy: 'all' })
  return id
}
function addToDag(a) { addNode(a.id); tab.value = 'dag' }
function addEdge() {
  if (dag.nodes.length < 2) { emit('toast', $t('至少两个节点才能添加边')); return }
  dag.edges.push({ from: dag.nodes[0].id, to: dag.nodes[1].id, condition: '' })
}
function removeNode(i) {
  const [gone] = dag.nodes.splice(i, 1)
  dag.edges = dag.edges.filter(e => e.from !== gone.id && e.to !== gone.id)
}
async function validateDag() {
  const r = await automationValidateDag(JSON.parse(JSON.stringify(dag)))
  const base = r.data?.errors ? r.data : validateDagLocal(dag)
  // 与保存同一套 IR 校验合并展示，避免「校验通过却保存被拒」
  const irErrors = validateDagIr(dag.nodes, dag.edges).errors
    .filter(e => !(base.errors || []).includes(e))
  dagResult.value = { ...base, ok: !!base.ok && !irErrors.length,
    errors: [...(base.errors || []), ...irErrors] }
}
function applyJson() {
  try {
    const parsed = JSON.parse(dagJson.value)
    if (!Array.isArray(parsed.nodes) || !Array.isArray(parsed.edges))
      throw new Error($t('JSON 须含 nodes 与 edges 数组'))
    dag.nodes = parsed.nodes; dag.edges = parsed.edges
    jsonDirty.value = false; jsonError.value = ''
    dagJson.value = JSON.stringify(dag, null, 2)
  } catch (e) { jsonError.value = String(e?.message || e) }
}
const svgLayout = computed(() => {
  const { layers } = validateDagLocal(dag)
  const pos = new Map()
  layers.forEach((layer, li) => layer.forEach((id, ni) =>
    pos.set(id, { id, x: 16 + li * 176, y: 16 + ni * 64,
      label: actions.value.find(a => a.id ===
        dag.nodes.find(n => n.id === id)?.action)?.label || '' })))
  dag.nodes.forEach((n, i) => { if (!pos.has(n.id))
    pos.set(n.id, { id: n.id, x: 16, y: 16 + i * 64, label: n.action }) })
  return pos
})
const svgNodes = computed(() => [...svgLayout.value.values()])
const svgLines = computed(() => dag.edges.flatMap(e => {
  const a = svgLayout.value.get(e.from), b = svgLayout.value.get(e.to)
  return a && b ? [{ x1: a.x + 130, y1: a.y + 20, x2: b.x, y2: b.y + 20 }] : []
}))
const svgSize = computed(() => ({
  w: Math.max(320, ...svgNodes.value.map(p => p.x + 146)),
  h: Math.max(120, ...svgNodes.value.map(p => p.y + 56)) }))

// 备份 / 告警 / AI / 团队
const backup = reactive({ backup_id: '', dir: '~/lmdesk-backups',
  keep_count: 7, keep_days: 30, drill_target: '', prod_target: '' })
const backupStatusLabel = (st) => ({ verified: '已校验通过', failed: '校验失败',
  unknown: '未知（缺失或无法校验）' }[st] || st || '未知')
const checkStateLabel = (st) => ({ ok: '通过', failed: '不通过', warn: '警告',
  unknown: '未知' }[st] || st || '未知')
const targetStatusLabel = (st) => ({ success: '成功', failed: '失败',
  cancelled: '已取消', running: '运行中', queued: '排队中', paused: '已暂停',
  awaiting_approval: '等待审批', partial: '部分成功', unknown: '结果未知',
  unsampled: '未采样' }[st] || st || '未知')
const modeLabel = (m) => ({ tray_keepalive: '托盘保活',
  standalone_worker: '独立 Worker' }[m] || m)
const storeLockLabel = (v) => ({ locked: '已锁定（调度等待解锁）',
  unlocked: '已解锁', unknown: '锁定状态未知' }[v] || '锁定状态未知')
const backupResult = ref(null)
async function verifyBackup() {
  backupResult.value = (await automationBackupVerify({ ...backup })).data
}
const alert = reactive({ metric: 'cpu', threshold: 90, duration_secs: 60,
  silence_secs: 3600, acknowledged: false, recovery: '低于阈值即恢复通知' })
const alertSamples = ref('80\n92\n95\n96\n70')
const alertResult = ref(null)
function saveAlertRule() {
  loadAlertCenter()
  const rule = normalizeAlertRule({ id: `rule-${Date.now()}`,
    name: $t('{0} 告警', [$t(METRIC_LABEL[alert.metric] || alert.metric)]),
    asset_id: '*', metric: alert.metric, threshold: alert.threshold,
    duration_secs: alert.duration_secs, silence_secs: alert.silence_secs,
    enabled: true })
  saveAlertRules([...alertCenter.rules, rule])
  emit('toast', $t('已存为共享告警规则，监控常驻采样立即按此评估'))
}
async function evalAlert() {
  const samples = alertSamples.value.split('\n').map(s => s.trim()).filter(Boolean)
    .map((line, i) => line.includes(',')
      ? { at: Number(line.split(',')[0]), value: Number(line.split(',')[1]) }
      : { at: i * 30, value: Number(line) })
  alertResult.value = (await automationAlertEval({ ...alert }, samples)).data
}
const aiText = ref(''), aiResult = ref(null), failText = ref(''), failAdvice = ref([])
const modelDrafting = ref(false)
const pendingAiDraft = ref(null)
watch(tab, (v) => {
  if (v !== 'ai' || pendingAiDraft.value) return
  // 与 Agent 建议同一存储（pending-draft）：带入展示，确认走同一编辑器
  pendingAiDraft.value = takePendingDraft()
})
function confirmPendingDraft() {
  if (!pendingAiDraft.value) return
  const draft = pendingAiDraft.value
  pendingAiDraft.value = null
  dispatchSceneIntent({ kind: 'open-automation-draft', mode: 'prefill',
    source: { module: 'automation-center', label: $t('AI 草稿') },
    target: {}, payload: { draft } })
}
async function makeDraft() {
  if (!aiText.value.trim()) { emit('toast', $t('先描述想自动化的事')); return }
  aiResult.value = (await automationAgentDraft(aiText.value, props.assets)).data
}
async function makeModelDraft() {
  if (!aiText.value.trim()) { emit('toast', $t('先描述想自动化的事')); return }
  modelDrafting.value = true
  try {
    aiResult.value = (await automationModelDraft(aiText.value, props.assets)).data
    if (aiResult.value?.preserved)
      emit('toast', $t('模型起草失败，草稿已保留'))
  } finally { modelDrafting.value = false }
}
function saveDraftAsTask() {
  const d = aiResult.value?.draft
  if (!d) return
  const errors = dagSaveErrors(d.nodes || [], d.edges || [])
  if (errors.length) {
    emit('toast', $t('草稿编排校验未通过，未保存：{0}', [errors[0]]))
    return
  }
  emit('save-dag', { name: d.name, cron: d.cron || null,
    target_asset_id: d.target_asset_id || null,
    target_label: d.target_label || '',
    nodes: JSON.parse(JSON.stringify(d.nodes || [])),
    edges: JSON.parse(JSON.stringify(d.edges || [])) })
}
function draftToDag() {
  dag.nodes = aiResult.value.draft.nodes.map(n => ({ timeout_secs: 600, approval: false,
    parallel_group: '', rollback: '', subtask_id: '', target_asset_id: '',
    join_policy: 'all', ...n }))
  dag.edges = aiResult.value.draft.edges.map(e => ({ condition: '', ...e }))
  tab.value = 'dag'
  emit('toast', $t('草稿已带入编排，请确认目标与危险动作后再保存'))
}
function analyzeFailure() { failAdvice.value = failureAdviceLocal(failText.value).advice }
const teamTaskId = ref(''), teamVersion = ref(1), teamVarGroups = ref(''), teamResult = ref(null)
async function exportTeam() {
  const task = props.tasks.find(t => t.id === teamTaskId.value) || {}
  teamResult.value = (await automationTeamExport({ ...task, version: teamVersion.value,
    variableGroups: teamVarGroups.value.split(/[,，]/).map(s => s.trim()).filter(Boolean)
      .map(name => ({ name, secrets: 'SecretRef' })) })).data
}
async function copyTeam() {
  await navigator.clipboard.writeText(JSON.stringify(teamResult.value, null, 2))
  emit('toast', $t('导出 JSON 已复制'))
}
</script>
<style scoped>
.ac{display:flex;flex-direction:column;height:100%;min-height:0;font-size:12.5px}
.ac-head{display:flex;align-items:center;gap:8px;padding:10px 12px 6px;flex:none}
.ac-title{font-size:14px;font-weight:650;display:inline-flex;align-items:center;gap:6px}
.sp{flex:1}
.ac-tabs{display:flex;gap:2px;padding:0 12px;border-bottom:1px solid var(--border-soft);flex:none;flex-wrap:wrap}
.ac-tabs button{display:inline-flex;align-items:center;gap:5px;padding:7px 10px;font-size:13px;
  color:var(--muted);border-bottom:2px solid transparent}
.ac-tabs button:hover{color:var(--text)}
.ac-tabs button.on{color:var(--text);font-weight:600;border-bottom-color:var(--text)}
.ac-body{flex:1;min-height:0;overflow:auto;padding:12px}
.ac-stats{display:grid;grid-template-columns:repeat(auto-fit,minmax(130px,1fr));gap:10px;margin-bottom:12px}
.ac-stat{padding:12px;display:flex;flex-direction:column;gap:2px}
.ac-stat b{font-size:20px}
.ac-stat span{color:var(--muted)}
.ac-grid2{display:grid;grid-template-columns:repeat(auto-fit,minmax(340px,1fr));gap:12px}
.ac-panel{padding:12px 14px}
.ac-row{display:flex;align-items:center;gap:8px;padding:4px 0;flex-wrap:wrap}
.ac-name{font-weight:600;cursor:pointer}
.ac-tools{display:flex;align-items:center;gap:6px;flex-wrap:wrap;margin-bottom:12px}
.ac-reg{display:grid;grid-template-columns:repeat(auto-fill,minmax(360px,1fr));gap:10px}
.ac-action{padding:10px 12px}
.ac-action.disabled{opacity:.65}
.ac-action-head{display:flex;align-items:center;gap:6px;flex-wrap:wrap}
.ac-action-head code,.ac-row code{color:var(--muted);font-size:11.5px}
.ac-action-meta{display:flex;flex-direction:column;gap:2px;color:var(--muted);margin-top:6px}
.ac-unsupported{color:var(--warning);display:flex;gap:5px;align-items:center;margin-top:6px}
.ac-node{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:10px 12px;margin-bottom:8px}
.ac-edge{display:flex;align-items:center;gap:8px;margin-bottom:8px;flex-wrap:wrap}
.ac-field{display:inline-flex;align-items:center;gap:6px;color:var(--muted)}
.ac-form{display:flex;gap:12px;flex-wrap:wrap;margin-bottom:12px}
.ac-json{width:100%;font-family:"JetBrainsMono",ui-monospace,Menlo,Consolas,monospace;font-size:12px}
.ac-svg{width:100%;min-height:120px}
.ac-svg-t{fill:var(--text);font-size:12px;font-weight:650}
.ac-svg-s{fill:var(--muted);font-size:11px}
.ac-err{color:var(--danger)}
.ac-warn{color:var(--warning)}
.ac-dag-msg{margin:8px 0;display:flex;flex-direction:column;gap:3px}
.ac-learn{padding:8px 0;border-top:1px solid var(--border-soft)}
.ac-learn:first-of-type{border-top:none}
.ac-quiet{display:flex;align-items:center;gap:8px;flex-wrap:wrap;padding:8px 10px;
  border-radius:8px;background:var(--surface-2);margin-bottom:8px}
.ac-basis{padding:2px 0 2px 2px;color:var(--muted)}
.ac-suggest{display:flex;align-items:center;gap:8px;padding:5px 0 5px 2px;flex-wrap:wrap}
.ac-suggest.quiet{opacity:.55}
.ac-ok{color:var(--success)}
.muted{color:var(--muted)}
.lm-btn.ghost{padding:4px 8px}
.lm-btn:disabled{opacity:.45;cursor:not-allowed}
</style>
