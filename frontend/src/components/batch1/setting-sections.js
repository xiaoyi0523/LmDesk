// Setting 分区渲染子组件（原 Setting.vue 内联 defineComponent 拆出）。
// 工厂在组件 setup 时调用，闭包依赖经 ctx 传入（ref/函数/共享状态对象），
// 渲染与事件行为与拆分前一致；scoped 样式仍在 setting.css（子组件根节点
// 带父级 scope id，内部类名样式由 setting.css 的 :deep 规则覆盖，与拆分前相同）。
import { ref, h, defineComponent } from 'vue'
import { invoke, clearCache, openDataDir, clearRememberUnlock } from '../../api/tauri.js'
import { setSetting } from '../../api/tools.js'
import { storage } from '../../utils/storage.js'
import { healthState, parseInterval, setHealthIntervalMinutes, checkAllHealth } from '../../api/health.js'
import { notifySystem, systemNotifyPermission } from '../../api/system-notify.js'
import { CLOSE_BEHAVIOR_OPTIONS, saveCloseBehavior } from '../../api/close-behavior.js'
import { getBindings, setBinding, findConflicts, eventToCombo, formatComboKeys,
  setHotkeyRecording } from '../../utils/hotkeys.js'
import { t as $t } from '../../locales/index.js'

export function createSettingSections({ accent, allRows, applied, applyCliSettings, dirty, findRow, formatBytes,
  highlightRow, infoModal, loadStorageStats, mailState, markDirty, note, optionText,
  optionValue, palettes, persistKV, realEnv, refreshHotkeyRows, setAccent, setTheme, theme,
  themes }) {
  return defineComponent({
    props:{ sections:{type:Array,default:()=>[]} },
    setup(props){
      const capturing = ref(null)
      function stopCapture(row){
        capturing.value=null; setHotkeyRecording(false)
        if(row) row._conflict=''
      }
      function onHotkeyKey(e,row){
        e.preventDefault(); e.stopPropagation()
        if (e.key==='Escape'){ stopCapture(row); return }
        if (['Meta','Control','Alt','Shift'].includes(e.key)) return
        // 裸 Backspace/Delete 清除绑定；带修饰键的（如 Mod+Backspace）正常录制
        if ((e.key==='Backspace'||e.key==='Delete') && !e.metaKey && !e.ctrlKey && !e.altKey && !e.shiftKey){
          setBinding(row.actionId,''); stopCapture(row); refreshHotkeyRows()
          note.value=$t('已清除「{0}」的绑定', [row.name])
          return
        }
        const combo = eventToCombo(e)
        if(!combo) return
        // 同组冲突：红色提示且不保存本次录制，保持录制状态可换一个组合
        const candidate = { ...getBindings(), [row.actionId]:combo }
        const conflict = findConflicts(candidate)[row.actionId]
        if(conflict){ row._conflict = conflict; return }
        setBinding(row.actionId,combo); stopCapture(row); refreshHotkeyRows()
        note.value=$t('「{0}」已改为 {1}，即时生效', [row.name, formatComboKeys(combo).join(' ')])
      }
      /* 下拉框统一做成参考实现 SimpleSelect 的样式：当前值文字 + 下拉箭头，原生 select 透明覆盖 */
      function lmSelect(options, value, disabled, onChange){
        const current = options.find(o=>o.value===value)
        return h('label',{class:['lm-select',{disabled}]},[
          h('span',{class:'lm-select-label'}, current ? current.label : value),
          h('span',{class:['mdi','mdi-chevron-down','lm-select-chevron'],'aria-hidden':'true'}),
          h('select',{class:'lm-select-native',value,disabled,
            onChange:e=>onChange(e.target.value)},
            options.map(o=>h('option',{value:o.value},o.label))),
        ])
      }
      function control(row){
        if (row.type==='remember-unlock')
          return h('span',{class:'ctl-wrap'},[
            h('label',{class:['switch',{disabled:row.disabled}]},[
              h('input',{type:'checkbox',checked:row.value,disabled:row.disabled,
                onChange:e=>{
                  const on = e.target.checked
                  if(on){
                    // 开启需要主密码，只能在解锁时勾选；这里不假装已开启
                    e.target.checked = false; row.value = false
                    note.value = $t('下次解锁时勾选「记住解锁」，主密码会存入系统钥匙串')
                    return
                  }
                  row.value = false
                  storage.writeString('lmdesk-remember-unlock','0')
                  if(realEnv) clearRememberUnlock().catch(()=>{})
                  note.value = $t('已清除系统钥匙串里记住的主密码，下次启动需输入解锁密码')
                }}),
              h('span',{class:'track'}),
            ]),
          ])
        if (row.type==='switch' || row.type==='switch-label')
          return h('span',{class:'ctl-wrap'},[
            row.label?h('span',{class:'ctl-label'},row.label):null,
            h('label',{class:['switch',{disabled:row.disabled}]},[
              h('input',{type:'checkbox',checked:row.value,disabled:row.disabled,
                onChange:e=>{row.value=e.target.checked;markDirty(row)}}),
              h('span',{class:'track'}),
            ]),
          ])
        if (row.type==='theme-mode')
          return lmSelect(themes.map(t=>({value:t.key,label:t.label})), theme.value, false, v=>setTheme(v))
        if (row.type==='theme-color')
          return lmSelect(palettes.map(p=>({value:p.value,label:p.label})), accent.value, false, v=>setAccent(v))
        if (row.type==='number')
          return h('input',{class:['ctl-input','number-input',{wide:row.wide}],type:'number',
            min:row.min,max:row.max,step:row.step,value:row.value,disabled:row.disabled,
            onInput:e=>{row.value=e.target.value;markDirty(row)}})
        if (row.type==='retention'){
          const setVal = v=>{ row.value=v; dirty.value=true; applied.value=false
            setSetting('query_history_retention_days',v).catch(e=>{ note.value=$t('保留设置保存失败：')+e }) }
          const presets = ['7','30','90','180','365']
          return h('div',{class:'setting-seg-stack'},[
            h('div',{class:'lm-seg'},[
              ...presets.map(d=>h('button',{type:'button',class:{on:row.value===d},onClick:()=>setVal(d)},d+$t(' 天'))),
              h('button',{type:'button',class:{on:row.value===''||row.value==='0'},onClick:()=>setVal('')},$t('永久')),
            ]),
            h('div',{class:'setting-seg-custom'},[
              h('span',{class:'muted'},$t('自定义')),
              h('input',{class:'ctl-input',type:'number',min:'1',
                value:presets.includes(row.value)?'':row.value,placeholder:$t('天数'),
                onInput:e=>{ if(e.target.value) setVal(String(e.target.value)) }}),
            ]),
          ])
        }
        if (row.type==='close-behavior'){
          const setVal = v=>{
            const prev = row.value
            row.value=v; dirty.value=true; applied.value=false
            // 真模式写 ~/.lmdesk/close-behavior（未解锁也行）；浏览器存 localStorage 并标注模拟
            saveCloseBehavior(v).then(saved=>{
              row.value = saved
              const label = CLOSE_BEHAVIOR_OPTIONS.find(o=>o.value===saved)?.label || saved
              note.value = realEnv
                ? (saved==='tray' ? $t('关闭窗口时最小化到托盘，隧道 / MCP / 健康巡检继续后台运行')
                  : saved==='destroy' ? $t('关闭窗口时销毁窗口释放内存，隧道 / MCP / 健康巡检继续后台运行，从托盘打开时页面重新加载、后端连接不中断')
                  : saved==='quit' ? $t('关闭窗口时彻底退出') : $t('关闭窗口时每次询问'))
                : $t('关闭窗口行为已保存为「{0}」（浏览器模拟，未写入桌面版设置）', [label])
            }).catch(e=>{ row.value = prev; note.value=$t('关闭窗口行为保存失败：')+e })
          }
          return lmSelect(CLOSE_BEHAVIOR_OPTIONS, row.value, false, v=>setVal(v))
        }
        if (row.type==='health-interval'){
          const setVal = v=>{
            row.value=v; dirty.value=true; applied.value=false
            // 改完即时生效：持久化专用键并重排 App 的定时巡检（浏览器只存模拟值、不真巡检）
            setHealthIntervalMinutes(v || 0).then(()=>{
              note.value = !realEnv ? $t('巡检间隔已保存（浏览器模拟，不真巡检）')
                : v ? $t('定时巡检已开启：后端每 {0} 分钟检测全部连接（隐藏到托盘也继续）', [v]) : $t('定时巡检已关闭')
            }).catch(e=>{
              row.value = healthState.intervalMinutes > 0 ? String(healthState.intervalMinutes) : ''
              note.value=$t('巡检间隔保存失败（连接库未解锁？）：')+e
            })
          }
          const presets = ['1','5','10','30']
          return h('div',{class:'setting-seg-stack'},[
            h('div',{class:'lm-seg'},[
              h('button',{type:'button',class:{on:row.value===''||row.value==='0'},onClick:()=>setVal('')},$t('关闭')),
              ...presets.map(m=>h('button',{type:'button',class:{on:row.value===m},onClick:()=>setVal(m)},m+$t(' 分钟'))),
            ]),
            h('div',{class:'setting-seg-custom'},[
              h('span',{class:'muted'},$t('自定义')),
              h('input',{class:'ctl-input',type:'number',min:'1',max:'10080',
                value:presets.includes(row.value)?'':row.value,placeholder:$t('分钟'),
                onChange:e=>{
                  const v = parseInterval(e.target.value)
                  if(!v){ e.target.value = presets.includes(row.value)?'':row.value
                    note.value=$t('自定义间隔请输入 1–10080 之间的分钟数'); return }
                  setVal(String(v))
                }}),
            ]),
          ])
        }
        if (row.type==='select')
          return lmSelect(row.options.map(o=>({value:optionValue(o),label:$t(optionText(o))})), row.value, row.disabled,
            v=>{row.value=v;markDirty(row)})
        if (row.type==='password')
          return h('span',{class:'ctl-pwd'},[
            h('button',{type:'button',class:'ctl-eye',disabled:row.disabled,
              title:row._showPwd?$t('隐藏密码'):$t('显示密码'),
              onClick:()=>{ row._showPwd=!row._showPwd }},
              h('span',{class:['mdi',row._showPwd?'mdi-eye-off':'mdi-eye'],'aria-hidden':'true'})),
            h('input',{class:'ctl-input',type:row._showPwd?'text':'password',value:row.value,disabled:row.disabled,
              placeholder:'••••••••',
              onInput:e=>{row.value=e.target.value;markDirty(row)}}),
          ])
        if (row.type==='input')
          return h('input',{class:'ctl-input',type:'text',value:row.value,disabled:row.disabled,
            onInput:e=>{row.value=e.target.value;markDirty(row)}})
        if (row.type==='button')
          return h('button',{class:'lm-btn',onClick:async()=>{
            if(row.action){ dispatchEvent(new CustomEvent('lmdesk:open-dialog',{detail:row.action})); note.value=$t('已打开')+row.name+$t('弹窗'); return }
            if(row.cmd==='healthCheckAll'){
              if(healthState.checkingAll){ note.value=$t('正在检测全部连接…'); return }
              note.value=$t('正在检测全部连接…')
              try{
                const s = await checkAllHealth()
                note.value = s ? $t('检测完成：在线 {0} · 离线 {1}{2}', [s.online, s.offline, realEnv?'':$t('（浏览器模拟）')]) : $t('正在检测全部连接…')
              }catch(e){ note.value=$t('检测全部失败：')+e }
              return
            }
            if(row.cmd==='clearCache'){
              if(!realEnv){ note.value=$t('清理缓存（浏览器模拟，未真正清理）'); return }
              try{
                const freed = await clearCache()
                const sizeRow = findRow('storage','缓存大小'); if(sizeRow) sizeRow.value='0 B'
                note.value=$t('缓存已清理，释放 {0}（{1} 字节）', [formatBytes(freed||0), freed||0]); loadStorageStats()
              }catch(e){ note.value=$t('清理缓存失败：')+e }
              return
            }
            if(row.cmd==='openDataDir'){
              if(!realEnv){ note.value=$t('打开数据目录（浏览器模拟，未真正打开）'); return }
              try{ await openDataDir(); note.value=$t('已在文件管理器打开数据目录') }
              catch(e){ note.value=$t('打开数据目录失败：')+e }
              return
            }
            if(row.cmd==='driverList'){
              if(!realEnv){ note.value=$t('驱动管理（浏览器模拟，桌面版显示内置驱动列表）'); return }
              infoModal.value={title:$t('驱动管理'),head:[$t('驱动'),'kind',$t('版本')],rows:[],loading:true}
              try{
                const list = await invoke('driver_list') || []
                infoModal.value={title:$t('驱动管理（')+list.length+$t(' 个内置驱动）'),head:[$t('驱动'),'kind',$t('版本')],
                  rows:list.map(d=>[d.name,d.kind,d.version])}
              }catch(e){ infoModal.value=null; note.value=$t('驱动列表获取失败：')+e }
              return
            }
            if(row.cmd==='cliStatus'){
              if(!realEnv){ note.value=$t('CLI 状态（浏览器模拟，桌面版检测本机 CLI）'); return }
              infoModal.value={title:$t('CLI 状态'),head:[$t('工具'),$t('状态'),$t('版本 / 路径')],rows:[],loading:true}
              try{
                const list = await invoke('cli_status') || []
                const stateLabel=(c)=>{
                  const st=String(c.state||c.status||'')
                  if(st==='not_installed') return $t('未安装')
                  if(st==='installed_no_path' || st==='not_in_path') return $t('已安装未入 PATH')
                  if(st==='self_check_failed' || st==='version_failed') return $t('自检失败')
                  if(st==='ready' || st==='available') return $t('可用')
                  if(c.installed===false) return $t('未安装')
                  if(c.installed && (c.in_path===false || c.inPath===false)) return $t('已安装未入 PATH')
                  if(c.available && c.error) return $t('自检失败')
                  if(c.available) return $t('可用')
                  if(/不在.*PATH|未入/.test(c.error||'')) return $t('已安装未入 PATH')
                  if(/未安装|未找到/.test(c.error||'')) return $t('未安装')
                  return $t('未找到')
                }
                infoModal.value={title:$t('CLI 状态'),head:[$t('工具'),$t('状态'),$t('版本 / 路径')],
                  // error 一律展示，不因 available 隐藏自检失败原因（C08）
                  rows:list.map(c=>[c.name, stateLabel(c),
                    [c.version,c.path,c.error].filter(Boolean).join('  ·  ')])}
              }catch(e){ infoModal.value=null; note.value=$t('CLI 状态检测失败：')+e }
              return
            }
            if(row.cmd==='historyCleanup'){
              if(!realEnv){ note.value=$t('清理过期历史（浏览器模拟，未真正清理）'); return }
              try{
                const n = await invoke('history_cleanup')
                note.value = $t('过期查询历史已清理') + (typeof n==='number' ? $t('，删除 {0} 条', [n]) : '')
              }catch(e){ note.value=$t('清理失败：')+e }
              return
            }
            if(row.cmd==='backupNow'){
              if(!realEnv){ note.value=$t('立即备份（浏览器模拟，未真正备份）'); return }
              const dir = findRow('storage','备份目录')?.value || ''
              try{ const path = await invoke('backup_now',{dir}); note.value=$t('备份完成：')+path; loadStorageStats() }
              catch(e){ note.value=$t('备份失败：')+e }
              return
            }
            if(row.cmd==='systemNotifyTest'){
              const perm = await systemNotifyPermission(true)
              if(perm.permission!=='granted'){
                // Mac 没权限时后端已自动打开系统设置通知页，不让用户自己找
                note.value = perm.openedSettings
                  ? $t('没有通知权限，已打开系统通知设置，打开 LmDesk 通知后回来再测')
                  : $t('系统通知权限被拒绝，请到系统设置里打开 LmDesk 的通知权限')
                return
              }
              const r = await notifySystem({ category:'automation', level:'urgent',
                title:$t('LmDesk 系统通知测试'),
                body:$t('看到这条说明系统通知已通，点击可回到 LmDesk'),
                target:{ kind:'setting' } })
              note.value = r.sent ? $t('测试通知已发送')
                : $t('测试通知未发送：')+r.reason
              return
            }
            if(row.cmd==='mailTest'){
              if(!realEnv){ note.value=$t('测试邮件（浏览器模拟，未真正发送）'); return }
              // 先等设置落库再测，避免测到旧配置
              await Promise.all(allRows().filter(r=>r._key?.startsWith('general/邮件通知/'))
                .map(r=>persistKV('setting:'+r._key,r.value)))
              try{ note.value = await invoke('mail_notify_test',{to:null}) }
              catch(e){ note.value=$t('测试邮件发送失败：')+e }
              return
            }
            if(row.cmd==='mailPasswordClear'){
              if(!confirm($t('清除已保存的 SMTP 密码？清除后邮件通知将无法登录发送'))) return
              try{
                if(realEnv) await invoke('mail_notify_password_clear')
                mailState.hasPassword = false
                const p = findRow('general','SMTP 密码')
                if(p){ p.value=''; p.tip=$t('加密保存，不回显') }
                note.value=$t('SMTP 密码已清除')
              }catch(e){ note.value=$t('清除 SMTP 密码失败：')+e }
              return
            }
            if(row.cmd==='testSearch'){
              const tpl = (findRow('ai-search','搜索地址')?.value||'').trim()
              if(!/^https?:\/\//i.test(tpl)){ note.value=$t('搜索地址需以 http:// 或 https:// 开头'); return }
              const url = tpl.includes('{keyword}')
                ? tpl.replaceAll('{keyword}',encodeURIComponent('LmDesk'))
                : tpl + encodeURIComponent('LmDesk')
              try{
                if(realEnv) await invoke('plugin:shell|open',{path:url})
                else window.open(url,'_blank','noopener')
                note.value=$t('已打开测试搜索：')+url
              }catch(e){ note.value=$t('打开搜索地址失败：')+e }
              return
            }
          }},$t(row.btn))
        if (row.type==='hotkey')
          return h('span',{class:'hotkey-wrap'},[
            row._conflict
              ? h('span',{class:'hotkey-conflict'},$t('与「{0}」冲突', [row._conflict]))
              : (row._warn ? h('span',{class:'hotkey-warn'},row._warn) : null),
            h('button',{class:['hotkey-btn',{capturing:capturing.value===row,conflict:!!row._conflict}],
              onClick:()=>{ capturing.value=row; row._conflict=''; setHotkeyRecording(true) },
              onKeydown:e=>capturing.value===row&&onHotkeyKey(e,row),
              onBlur:()=>{ if(capturing.value===row) stopCapture(row) }},
              capturing.value===row
                ? (row._conflict?$t('换一个组合键…'):$t('请按下组合键…'))
                : formatComboKeys(row.value).map(k=>h('kbd',{class:'key'},k))),
          ])
        return h('span',{class:'ctl-text'},$t(row.value))
      }
      const cliBusy = ref('')
      const cliStateText = ref('')
      async function cliAction(action){
        if(cliBusy.value) return
        if(!realEnv){ note.value=$t('CLI 状态（浏览器模拟，桌面版检测本机 CLI）'); return }
        cliBusy.value=action
        try{
          const r=await applyCliSettings(action)
          const st=String(r?.state||r?.status||'')
          cliStateText.value = st==='not_installed' ? $t('未安装')
            : (st==='installed_no_path' || st==='not_in_path') ? $t('已安装未入 PATH')
            : (st==='self_check_failed' || st==='version_failed') ? $t('自检失败')
            : action==='uninstall' ? $t('未安装') : $t('可用')
          note.value = r?.message || (action==='uninstall' ? $t('CLI 已卸载')
            : action==='repair' ? $t('CLI 已修复') : $t('CLI 已安装'))
        }catch(e){
          cliStateText.value=$t('自检失败')
          note.value=$t('CLI 操作失败：')+e
        }finally{ cliBusy.value='' }
      }
      function cliButtons(){
        const btn=(action,label)=>h('button',{class:'lm-btn',disabled:!!cliBusy.value,
          onClick:()=>cliAction(action)}, cliBusy.value===action ? $t('处理中…') : $t(label))
        return h('div',{class:'item-group'},[h('div',{class:'item-col'},[
          h('div',{class:'item'},[
            h('span',{class:'name'},$t('命令入口')),
            h('span',{class:'value'},[
              cliStateText.value ? h('span',{class:'setting-tip'},cliStateText.value) : null,
              btn('install','安装 CLI'), btn('repair','修复 CLI'), btn('uninstall','卸载 CLI'),
            ]),
          ]),
        ])])
      }
      // 说明不常驻占行：普通 tip 收进悬停提示，状态类 tip（备份/巡检/密码状态）保持可见
      const STATUS_TIP = new Set(['自动备份连接','定时巡检间隔','SMTP 密码','锁屏密码'])
      const tipVisible = row => row.tip && STATUS_TIP.has(row.name)
      return ()=> h('div', props.sections.map(sec=>
        h('div',{class:'items-wrapper',key:sec.title},[
          h('div',{class:'sec-title'},[
            sec.icon ? h('span',{class:['mdi',sec.icon,'sec-ico'],'aria-hidden':'true'}) : null,
            $t(sec.title),
          ]),
          h('div',{class:'item-group'}, sec.cols
            .map(col=>col.filter(row=>!row.hidden))
            .filter(col=>col.length)
            .map((col,ci)=>
            h('div',{class:'item-col',key:ci}, col.map(row=>{
              const stacked = row.type==='health-interval' || row.type==='retention' || row.layout==='stack'
              return h('div',{class:['item',{stack:stacked,
                'setting-hl': highlightRow.value
                  && (row._key === highlightRow.value
                    || row.name === highlightRow.value
                    || row._key?.endsWith('/' + highlightRow.value))}],
                key:row.name,'data-setting-key':row._key || row.name,
                title: row.tip && !tipVisible(row) ? $t(row.tip) : undefined}, stacked
                ? [
                    h('div',{class:'item-head'},[
                      h('span',{class:['name',{disabled:row.disabled}]},$t(row.name)),
                      tipVisible(row)?h('span',{class:'setting-tip'},$t(row.tip)):null,
                    ]),
                    h('div',{class:'item-body'}, control(row)),
                  ]
                : [
                    h('span',{class:['name',{disabled:row.disabled}]},$t(row.name)),
                    h('span',{class:'value'},[
                      tipVisible(row)?h('span',{class:'setting-tip'},$t(row.tip)):null,
                      control(row),
                    ]),
                  ])
            })))),
          sec.title==='CLI 工具' ? cliButtons() : null,
        ])))
    }
  })
}
