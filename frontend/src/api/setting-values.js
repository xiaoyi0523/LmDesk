// 设置枚举值：存储一律稳定 id，显示文案走 i18n（label 为中文源串）。
// 历史污染值（中文/英文译文写回）由 normalizeSettingValue 映射回 id，
// 无法识别回退默认值并由调用方记日志。禁止把译文当 value 写回设置。
export const SETTING_ENUMS = {
  'appearance/界面/连接列表密度': [
    { value: 'compact', label: '紧凑', aliases: ['Compact'] },
    { value: 'comfortable', label: '舒适', aliases: ['Comfortable'] },
    { value: 'loose', label: '宽松', aliases: ['Loose', 'Spacious'] },
  ],
  'appearance/界面/标签样式': [
    { value: 'round', label: '圆角', aliases: ['Rounded'] },
    { value: 'square', label: '直角', aliases: ['Square'] },
    { value: 'underline', label: '下划线', aliases: ['Underline'] },
  ],
  'appearance-terminal/文件列表显示/文件列表布局': [
    { value: 'right', label: '左右布局', aliases: ['Side by side', 'Left/right layout'] },
    { value: 'bottom', label: '上下布局', aliases: ['Stacked', 'Top/bottom layout'] },
    { value: 'right-no-local', label: '左右布局（不显示本地文件列表）', aliases: ['Side by side (hide local file list)'] },
    { value: 'bottom-with-local', label: '上下布局（显示本地文件列表）', aliases: ['Stacked (show local file list)'] },
  ],
  'appearance-terminal/文件列表显示/远程文件显示列': [
    { value: 'name,size', label: '名称,大小', aliases: ['Name,Size'] },
    { value: 'name,size,modified', label: '名称,大小,修改时间', aliases: ['Name,Size,Modified'] },
    { value: 'name,size,permissions', label: '名称,大小,权限', aliases: ['Name,Size,Permissions'] },
    { value: 'name,size,modified,permissions,owner', label: '名称,大小,修改时间,权限,用户组', aliases: ['Name,Size,Modified,Permissions,Owner'] },
  ],
  'appearance-terminal/文件列表显示/本地文件显示列': [
    { value: 'name,modified,type,size', label: '名称,修改时间,类型,大小', aliases: ['Name,Modified,Type,Size'] },
    { value: 'all', label: '全部', aliases: ['All'] },
    { value: 'name,size', label: '名称,大小', aliases: ['Name,Size'] },
    { value: 'name,size,modified', label: '名称,大小,修改时间', aliases: ['Name,Size,Modified'] },
    { value: 'name,size,modified,permissions,owner', label: '名称,大小,修改时间,权限,用户组', aliases: ['Name,Size,Modified,Permissions,Owner'] },
  ],
  'general/基本/提示消息位置': [
    { value: 'top', label: '上', aliases: ['Top'] },
    { value: 'bottom', label: '下', aliases: ['Bottom'] },
    { value: 'bottom-left', label: '左下', aliases: ['Bottom left'] },
    { value: 'bottom-right', label: '右下', aliases: ['Bottom right'] },
  ],
  'general/基本/语言': [
    { value: 'zh-CN', label: '简体中文', aliases: ['Simplified Chinese'] },
    { value: 'en-US', label: 'English', aliases: [] },
  ],
  'general/基本/更新通道': [
    { value: 'stable', label: '稳定通道', aliases: ['Stable channel', 'Stable'] },
    { value: 'beta', label: '测试通道', aliases: ['Beta channel', 'Test channel', 'Beta'] },
  ],
  'general/基本/启动打开': [
    { value: 'feed', label: '智能动态首页', aliases: ['Smart feed home'] },
    { value: 'list', label: '连接列表', aliases: ['Connection list'] },
  ],
  'general/邮件通知/加密方式': [
    { value: 'ssl', label: 'SSL/TLS（465）', aliases: ['SSL'] },
    { value: 'starttls', label: 'STARTTLS（587）', aliases: ['StartTLS'] },
    { value: 'none', label: '不加密（25）', aliases: ['None', 'Plain'] },
  ],
  'general/锁屏设置/自动锁屏': [
    { value: 'off', label: '关闭', aliases: ['Off', 'Disabled', '0'] },
    { value: '5', label: '5 分钟', aliases: ['5 minutes', '5 min'] },
    { value: '15', label: '15 分钟', aliases: ['15 minutes', '15 min'] },
    { value: '30', label: '30 分钟', aliases: ['30 minutes', '30 min'] },
    { value: '60', label: '1 小时', aliases: ['1 hour', '60 minutes'] },
  ],
  'general/编辑器/Tab 键': [
    { value: 'tab', label: 'Tab 字符', aliases: ['Tab character'] },
    { value: '2-spaces', label: '2 个空格', aliases: ['2 spaces'] },
    { value: '4-spaces', label: '4 个空格', aliases: ['4 spaces'] },
  ],
  'ssh/SSH/默认认证方式': [
    { value: 'password', label: '密码', aliases: ['Password'] },
    { value: 'key', label: '私钥', aliases: ['Private key'] },
    { value: 'mfa', label: '键盘交互', aliases: ['Keyboard-interactive'] },
  ],
  'ssh/终端/粘贴多行时': [
    { value: 'ask', label: '询问', aliases: ['Ask'] },
    { value: 'direct', label: '直接粘贴', aliases: ['Paste directly'] },
    { value: 'line', label: '逐行发送', aliases: ['Send line by line'] },
  ],
  'database/连接/默认事务隔离级别': [
    { value: 'read-uncommitted', label: '读未提交', aliases: ['READ UNCOMMITTED', 'Read uncommitted'] },
    { value: 'read-committed', label: '读已提交', aliases: ['READ COMMITTED', 'Read committed'] },
    { value: 'repeatable-read', label: '可重复读', aliases: ['REPEATABLE READ', 'Repeatable read'] },
    { value: 'serializable', label: '串行化', aliases: ['SERIALIZABLE', 'Serializable'] },
  ],
  'database/表格/斑马纹': [
    { value: 'none', label: '关闭', aliases: ['Off'] },
    { value: 'odd', label: '隔行', aliases: ['Alternating'] },
    { value: 'third', label: '每三行', aliases: ['Every 3 rows'] },
  ],
  'database/表格/行高密度': [
    { value: 'compact', label: '紧凑', aliases: ['Compact'] },
    { value: 'standard', label: '标准', aliases: ['Standard'] },
    { value: 'loose', label: '宽松', aliases: ['Loose'] },
  ],
  'database/表格/空字符串显示': [
    { value: 'blank', label: '空白', aliases: ['Blank'] },
    { value: 'empty', label: '(empty) 标记', aliases: ['(empty) marker'] },
  ],
  'database/表格/数字对齐': [
    { value: 'auto', label: '自动', aliases: ['Auto'] },
    { value: 'left', label: '全部左对齐', aliases: ['All left'] },
    { value: 'right', label: '数字右对齐', aliases: ['Numbers right'] },
  ],
  'database/表格/日期时间格式': [
    { value: 'original', label: '原样', aliases: ['Original'] },
    { value: 'datetime', label: 'YYYY-MM-DD HH:mm:ss', aliases: [] },
    { value: 'date', label: 'YYYY-MM-DD', aliases: [] },
    { value: 'short', label: 'MM-DD HH:mm', aliases: [] },
  ],
  'database/表格/布尔显示': [
    { value: 'truefalse', label: 'true/false', aliases: [] },
    { value: '10', label: '1/0', aliases: [] },
    { value: 'yesno', label: '是/否', aliases: ['Yes/No'] },
  ],
}

export function enumOptions(key) {
  return SETTING_ENUMS[key] || null
}

/** 把任意存量值（id/中文/英文译文）归一为稳定 id；无法识别返回 undefined。 */
export function normalizeSettingValue(key, value) {
  const options = SETTING_ENUMS[key]
  if (!options) return value
  if (value === null || value === undefined) return undefined
  const raw = String(value).trim()
  for (const o of options) {
    if (raw === o.value || raw === o.label || (o.aliases || []).includes(raw)) return o.value
  }
  return undefined
}

/** id 对应的中文源串 label（渲染时再 $t）。 */
export function enumLabel(key, value) {
  const options = SETTING_ENUMS[key]
  if (!options) return value
  const id = normalizeSettingValue(key, value)
  return options.find(o => o.value === id)?.label ?? String(value ?? '')
}

/** 自动锁屏 id -> 分钟数（off/未知为 0）。 */
export function autoLockMinutes(value) {
  const id = normalizeSettingValue('general/锁屏设置/自动锁屏', value)
  const n = Number(id)
  return Number.isFinite(n) && n > 0 ? n : 0
}
export function autoLockId(minutes) {
  return minutes > 0 ? String(minutes) : 'off'
}
