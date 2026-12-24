// 发布可靠性（审计五第三节-5）：版本+commit+构建信息统一展示模型。
// 后端 app_info 注入 commit/build_time/profile/target（构建时由
// build.rs 捕获 git 与环境）；未注入时如实显示「未注入」，
// 不拿版本号冒充 commit、不编造构建时间。

const clean = (v) => {
  const s = String(v ?? '').trim()
  return s && s !== 'unknown' ? s : ''
}

/** app_info 原始返回 -> 展示模型（浏览器预览/旧后端字段缺失均可）。 */
export function normalizeBuildInfo(info = {}, { preview = false } = {}) {
  const commit = clean(info.commit ?? info.git_commit)
  return {
    name: clean(info.name) || 'LmDesk',
    version: clean(info.version),
    commit,
    commitShort: commit ? commit.slice(0, 7) : '',
    buildTime: clean(info.build_time ?? info.buildTime),
    profile: clean(info.profile),
    target: clean(info.target),
    shell: clean(info.shell),
    // commit 缺失原因如实区分：浏览器预览本就无构建注入 vs 桌面包未注入
    commitMissingReason: commit ? '' : preview ? 'preview' : 'not-injected',
  }
}

/** 诊断/关于页一行摘要：LmDesk 0.1.5 · abc1234 · release · 构建时间。
 *  缺失项不占位编造，commit 缺失时明确标注。 */
export function buildInfoSummary(info = {}, opts = {}) {
  const b = normalizeBuildInfo(info, opts)
  const parts = [`${b.name}${b.version ? ' ' + b.version : ''}`]
  parts.push(b.commitShort || 'commit 未注入')
  if (b.profile) parts.push(b.profile)
  if (b.buildTime) parts.push(b.buildTime)
  return parts.join(' · ')
}
