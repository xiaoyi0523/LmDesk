// ShellView 文件面板纯函数与定义：模拟文件、格式化、Canvas 列、右键菜单项
// （原 ShellView.vue 内联定义拆出；$t 在调用时求值，菜单/列仍由 computed 驱动）。
import { isArchive } from '../../api/fileops.js'
import { t as $t } from '../../locales/index.js'

export const MOCK_FILES = [
  { name: 'documents', dir: true, perm: '755', mtime: '2026-12-18 10:00' },
  { name: 'projects', dir: true, perm: '755', mtime: '2026-12-19 21:04' },
  { name: 'downloads', dir: true, perm: '755', mtime: '2026-12-20 09:30' },
  { name: 'logs', dir: true, perm: '755', mtime: '2026-12-20 12:00' },
  { name: 'backup', dir: true, perm: '750', mtime: '2026-12-19 03:00' },
  { name: 'scripts', dir: true, perm: '755', mtime: '2026-12-16 18:20' },
  { name: '.config', dir: true, perm: '700', mtime: '2026-11-02 14:20' },
  { name: '.ssh', dir: true, perm: '700', mtime: '2026-10-01 09:00' },
  { name: 'readme.txt', dir: false, size: '1.2KB', bytes: 1228, perm: '644', mtime: '2026-12-15 16:40' },
  { name: 'CHANGELOG.md', dir: false, size: '12KB', bytes: 12288, perm: '644', mtime: '2026-12-19 20:00' },
  { name: 'deploy.sh', dir: false, size: '4.1KB', bytes: 4198, perm: '755', mtime: '2026-12-16 18:20' },
  { name: 'restart.sh', dir: false, size: '1.8KB', bytes: 1843, perm: '755', mtime: '2026-12-10 09:00' },
  { name: 'app.log', dir: false, size: '200KB', bytes: 204800, perm: '644', mtime: '2026-12-20 12:01' },
  { name: 'error.log', dir: false, size: '2.4MB', bytes: 2516582, perm: '644', mtime: '2026-12-20 11:48' },
  { name: 'access.log', dir: false, size: '86MB', bytes: 90177536, perm: '644', mtime: '2026-12-20 12:00' },
  { name: 'config.yaml', dir: false, size: '2.4KB', bytes: 2457, perm: '644', mtime: '2026-12-18 10:22' },
  { name: 'config.prod.yaml', dir: false, size: '3.0KB', bytes: 3072, perm: '640', mtime: '2026-12-18 10:23' },
  { name: 'docker-compose.yml', dir: false, size: '3.1KB', bytes: 3174, perm: '644', mtime: '2026-12-18 10:25' },
  { name: 'backup-20261219.tar.gz', dir: false, size: '128MB', bytes: 134217728, perm: '644', mtime: '2026-12-19 03:00' },
  { name: 'backup-20261218.tar.gz', dir: false, size: '126MB', bytes: 132120576, perm: '644', mtime: '2026-12-18 03:00' },
  { name: '.bashrc', dir: false, size: '3.7KB', bytes: 3789, perm: '644', mtime: '2026-09-01 08:00' },
  { name: '.profile', dir: false, size: '807B', bytes: 807, perm: '644', mtime: '2026-09-01 08:00' },
  { name: '.gitignore', dir: false, size: '420B', bytes: 420, perm: '644', mtime: '2026-12-01 11:00' },
  { name: 'nginx.conf', dir: false, size: '6.2KB', bytes: 6348, perm: '644', mtime: '2026-12-17 11:30' },
  { name: 'id_ed25519.pub', dir: false, size: '112B', bytes: 112, perm: '644', mtime: '2026-10-01 09:01' },
]

export function fmtSize(n){ if(n==null) return '—'; if(n<1024) return n+'B'; if(n<1048576) return (n/1024).toFixed(n<10240?1:0).replace(/\.0$/,'')+'KB'; return (n/1048576).toFixed(1)+'MB' }

export function parentPath(p){ const s=p.replace(/\/+$/,''); const i=s.lastIndexOf('/'); return i<=0?'/':s.slice(0,i) }

export const quote = (s)=>`'${String(s).replace(/'/g,`'\\''`)}'`

export function fileIcon(n){ if(n.endsWith('.sh')) return 'mdi-console-line'; if(n.endsWith('.log')) return 'mdi-text-box-outline'; if(isArchive(n)) return 'mdi-folder-zip-outline'; return 'mdi-file-outline' }
export function fileColor(n){ if(n.endsWith('.sh')) return '#2E9E5B'; if(isArchive(n)) return '#B07D2B'; return '#5B8DB8' }

export function buildFileGridCols(cols, isCut) {
  return [
    { key: 'name', title: $t('名称'), format: f => ({ text: f.name,
        muted: isCut(f), icons: [{ name: f.dir ? 'mdi-folder' : fileIcon(f.name),
          color: f.dir ? '#E8B93C' : fileColor(f.name), size: 17 }] }) },
    ...(cols.mtime ? [{ key: 'mtime', title: $t('修改时间'), width: 128,
      format: f => ({ text: f.mtime || '—', muted: true }) }] : []),
    ...(cols.type ? [{ key: 'type', title: $t('类型'), width: 64,
      format: f => ({ text: f.dir ? $t('文件夹') : $t('文件'), muted: true }) }] : []),
    ...(cols.size ? [{ key: 'size', title: $t('大小'), width: 64, align: 'right',
      format: f => ({ text: f.dir ? '-' : (f.size || '—') }) }] : []),
    ...(cols.perm ? [{ key: 'perm', title: $t('权限'), width: 56, mono: true,
      format: f => ({ text: f.perm || '—', muted: true, mono: true }) }] : []),
  ]
}

export function buildCtxItems(items, isFav) {
  const single = items.length===1 ? items[0] : null
  const canArchive = single && !single.dir && isArchive(single.name)
  return [
      {label:$t('打开'),icon:'mdi-folder-open-outline',hotkey:'Enter',action:'open',disabled:!single},
      {label:$t('编辑'),icon:'mdi-pencil-outline',hotkey:'Ctrl+Alt+E',action:'edit',disabled:!single||single.dir},
      {label:$t('刷新'),icon:'mdi-refresh',hotkey:'F5',action:'refresh'},
      {label:isFav?.(single) ? $t('取消收藏路径') : $t('收藏路径'),icon:'mdi-star-outline',action:'fav',disabled:!single},
      {sep:true},
      {label:$t('下载'),icon:'mdi-download-outline',action:'download',disabled:!items.length||items.some(f=>f.dir)},
      {label:$t('上传文件'),icon:'mdi-upload-outline',action:'upload'},
      {label:$t('上传文件夹'),icon:'mdi-folder-upload-outline',action:'uploadDir'},
      {label:$t('SCP 下载'),icon:'mdi-download-network-outline',action:'scpDownload',disabled:!single||single.dir},
      {label:$t('SCP 上传'),icon:'mdi-upload-network-outline',action:'scpUpload'},
      {sep:true},
      {label:$t('压缩'),icon:'mdi-folder-zip-outline',action:'compress',disabled:!items.length},
      {label:$t('解压'),icon:'mdi-package-up',action:'decompress',disabled:!canArchive},
      {label:$t('重命名'),icon:'mdi-rename-outline',hotkey:'F2',action:'rename',disabled:!single},
      {label:$t('删除'),icon:'mdi-delete-outline',hotkey:'Delete',action:'delete',disabled:!items.length},
      {sep:true},
      {label:$t('复制路径'),icon:'mdi-content-copy',hotkey:'Ctrl+Alt+C',action:'copyPath',disabled:!items.length},
      {label:$t('新建文件夹'),icon:'mdi-folder-plus-outline',action:'mkdir'},
      {label:$t('新建文件'),icon:'mdi-file-plus-outline',hotkey:'Ctrl+Alt+N',action:'newfile'},
      {label:$t('修改权限'),icon:'mdi-shield-key-outline',hotkey:'Ctrl+Alt+M',action:'chmod',disabled:!items.length},
  ]
}
