// 传输任务路径快照与目录请求序号（纯逻辑，零依赖，可 node --test 直测）。
//
// P1-1：上传/批量下载的目标路径不能随文件面板目录切换而改变。
// 任务创建时一次性固定连接/源/目标目录/完整路径快照，执行、重试、
// 审批、恢复统一用快照，不再在闭包里现读 filePath/props.asset。
// P1-5：SSH 文件列表路径与内容不一致。目录请求带序号，响应按
// 连接 + 路径双重核对，过期响应直接丢弃；文件行保存所属完整路径。
//
// join 语义与 fileops.js 的 joinRemote/joinLocal/baseName 一致；
// 此处内联是为了不把 tauri 依赖链拖进纯逻辑测试。

export const baseNameOf = (p) =>
  String(p || '').replace(/[\\/]+$/, '').split(/[\\/]/).pop() || ''

export const joinRemotePath = (dir, name) =>
  (!dir || dir === '/' ? '/' + name : String(dir).replace(/\/+$/, '') + '/' + name)

export function joinLocalPath(dir, name) {
  if (!dir) return name
  const sep = dir.includes('\\') && !dir.includes('/') ? '\\' : '/'
  return String(dir).replace(/[\\/]+$/, '') + sep + name
}

export function parentRemotePath(p) {
  const s = String(p || '').replace(/\/+$/, '')
  const i = s.lastIndexOf('/')
  return i <= 0 ? '/' : s.slice(0, i)
}

// 任务创建时固定的完整快照（冻结，执行期不可改）：
// direction=upload 时源=localPath、目标=remotePath，反之亦然。
export function createTransferSnapshot({
  assetId = '', assetName = '', direction = 'upload', protocol = '',
  name = '', localPath = '', remotePath = '', localDir = '', remoteDir = '',
  conflictPolicy = '', conflictExists = false,
  sourceBytes = null, targetBytes = null,
  sourceMtimeUnix = null, targetMtimeUnix = null,
} = {}) {
  const dir = direction === 'download' ? 'download' : 'upload'
  return Object.freeze({
    assetId: assetId == null ? '' : String(assetId),
    assetName: assetName || '',
    direction: dir,
    protocol: protocol || '',
    name: name || baseNameOf(dir === 'upload' ? localPath : remotePath),
    localPath: localPath || '',
    remotePath: remotePath || '',
    localDir: localDir || '',
    remoteDir: remoteDir || '',
    sourcePath: dir === 'upload' ? (localPath || '') : (remotePath || ''),
    targetPath: dir === 'upload' ? (remotePath || '') : (localPath || ''),
    // 第 3 批冲突策略随快照冻结：执行/重试按此判定，不随设置漂移。
    conflictPolicy: conflictPolicy || '',
    conflictExists: !!conflictExists,
    sourceBytes, targetBytes, sourceMtimeUnix, targetMtimeUnix,
  })
}

// 上传快照：远程目标 = 创建瞬间的远程目录 + 本地文件名，之后切目录不影响。
export function uploadSnapshot({
  assetId = '', assetName = '', protocol = 'sftp', localPath = '', remoteDir = '',
  targetName = '', ...conflict
} = {}) {
  const name = baseNameOf(localPath)
  return createTransferSnapshot({
    assetId, assetName, direction: 'upload', protocol, name,
    localPath, remoteDir,
    remotePath: joinRemotePath(remoteDir, targetName || name),
    ...conflict,
  })
}

// 失败任务改目标：生成新冻结快照（源不变，目标换新路径），
// 冲突标记清零（新目标未做同名检测，执行前确认窗仍展示完整路径）。
export function retargetSnapshot(snapshot, newTargetPath) {
  if (!snapshot || !newTargetPath) return snapshot
  const upload = snapshot.direction !== 'download'
  return createTransferSnapshot({
    ...snapshot,
    localPath: upload ? snapshot.localPath : newTargetPath,
    remotePath: upload ? newTargetPath : snapshot.remotePath,
    conflictExists: false, targetBytes: null, targetMtimeUnix: null,
  })
}

// 批量下载一次性生成全部路径快照（调用后改目录/切连接都不影响已生成的计划）。
// items 为文件行：优先用行所属完整路径 item.path（P1-5），缺失才按
// remoteDir 拼接；本地目标 = localDir + 文件名。
export function downloadSnapshots(items, {
  assetId = '', assetName = '', localDir = '', remoteDir = '',
  protocolBase = 'sftp', conflictFor = null,
} = {}) {
  return (items || []).map((f) => {
    const remotePath = f?.path || joinRemotePath(remoteDir, f?.name || '')
    const snapshot = createTransferSnapshot({
      assetId, assetName, direction: 'download',
      protocol: protocolBase + (f?.dir ? '-dir' : ''),
      name: f?.name || baseNameOf(remotePath),
      localDir, remoteDir,
      localPath: joinLocalPath(localDir,
        conflictFor?.(f)?.targetName || f?.name || baseNameOf(remotePath)),
      remotePath,
      ...(conflictFor?.(f)?.snapshot || {}),
    })
    return Object.freeze({ item: f, snapshot })
  })
}

// 文件行补所属完整路径：path=完整路径（'..' 为父目录），dirPath=所属目录。
export function withRowPaths(entries, dirPath) {
  return (entries || []).map((e) => ({
    ...e,
    dirPath,
    path: e.name === '..' ? parentRemotePath(dirPath) : joinRemotePath(dirPath, e.name),
  }))
}

// 目录请求序号跟踪器：begin 发号并记录连接+路径；响应回来时
// isCurrent 按序号、连接、当前路径三重核对，任一不符即过期响应。
export function createDirRequestTracker() {
  let seq = 0
  let latest = null
  return {
    begin(assetKey, path) {
      latest = Object.freeze({ seq: ++seq, assetKey: String(assetKey ?? ''), path })
      return latest
    },
    isCurrent(token, { assetKey, path } = {}) {
      return !!token && !!latest
        && token.seq === latest.seq
        && token.assetKey === String(assetKey ?? '')
        && token.path === path
    },
    invalidate() { seq++; latest = null },
  }
}
