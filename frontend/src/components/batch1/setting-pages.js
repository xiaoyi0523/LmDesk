// 设置页定义：导航、主题/配色、行模型构造器、快捷键分区与各页分区
// （原 Setting.vue 内联定义拆出）。工厂在组件 setup 时调用，$t 求值时机不变；
// appearanceSections/pages 返回普通对象，由组件 reactive() 包裹（与拆分前一致）。
import { inTauriEnv } from '../../api/tauri.js'
import { ACTIONS, GROUPS, getBindings } from '../../utils/hotkeys.js'
import { t as $t } from '../../locales/index.js'

export function createSettingPages() {
  const realEnv = inTauriEnv()
  const nav = [
    { title:'外观', items:[{key:'appearance',label:$t('基础'),icon:'mdi-palette-outline'},{key:'appearance-terminal',label:$t('终端'),icon:'mdi-console'}] },
    { title:'通用', items:[{key:'general',label:$t('基础'),icon:'mdi-cog-outline'},{key:'ssh',label:$t('SSH/终端'),icon:'mdi-server-network'},{key:'database',label:$t('数据库'),icon:'mdi-database-outline'},{key:'cli',label:'CLI',icon:'mdi-console-line'},{key:'about',label:$t('关于与更新'),icon:'mdi-information-outline'}] },
    { title:'AI', items:[{key:'ai-model',label:$t('模型配置'),icon:'mdi-creation-outline'},{key:'ai-mcp',label:'MCP',icon:'mdi-lan-connect'},{key:'ai-search',label:$t('自定义搜索引擎'),icon:'mdi-magnify'}] },
    { title:'快捷键', items:[{key:'hotkey-basic',label:$t('基础'),icon:'mdi-keyboard-outline'},{key:'hotkey-editor',label:$t('编辑器'),icon:'mdi-pencil-outline'},{key:'hotkey-ssh',label:$t('SSH/终端'),icon:'mdi-console'},{key:'hotkey-db',label:$t('数据库'),icon:'mdi-database-outline'},{key:'hotkey-docker',label:'Docker',icon:'mdi-docker'}] },
    { title:'储存仓库', items:[{key:'storage',label:$t('储存仓库'),icon:'mdi-harddisk'}] },
  ]

  const themes = [{key:'light',label:$t('浅色')},{key:'dark',label:$t('深色')},{key:'system',label:$t('跟随系统')}]
  const palettes = [
    {label:'LmDesk',value:'#3671E8'},
    {label:$t('森林绿'),value:'#2E9E5B'},
    {label:$t('警示红'),value:'#D64545'},
    {label:$t('琥珀橙'),value:'#D9930D'},
    {label:$t('葡萄紫'),value:'#7C4DBE'},
    {label:$t('湖水青'),value:'#0E9BB5'},
    {label:$t('樱粉'),value:'#E5639B'},
    {label:$t('石墨灰'),value:'#5B6B7C'},
  ]

  /* 行模型: {name, tip, type: switch|select|input|password|button|hotkey|text, value, options, disabled, btn} */
  const S = (name,value,tip='',extra={})=>({name,tip,type:'switch',value,...extra})
  const SEL = (name,value,options,tip='',extra={})=>({name,tip,type:'select',value,options,...extra})
  const INP = (name,value,tip='',extra={})=>({name,tip,type:'input',value,...extra})
  const NUM = (name,value,tip='',extra={})=>({name,tip,type:'number',value,...extra})
  const BTN = (name,btn,tip='',extra={})=>({name,tip,type:'button',btn,...extra})
  /* 快捷键分区行从动作注册表生成，value 为规范化 combo 字符串（如 Mod+Shift+F，空为未绑定） */
  function hotkeySections(){
    const b = getBindings()
    const out = {}
    for(const g of GROUPS){
      const rows = ACTIONS.filter(a=>a.group===g.group)
        .map(a=>({name:a.label,tip:'',type:'hotkey',actionId:a.id,group:a.group,value:b[a.id]||'',_conflict:'',_warn:''}))
      const half = Math.ceil(rows.length/2)
      out[g.page] = [{ title:g.title, icon:'mdi-keyboard-outline', cols:[rows.slice(0,half), rows.slice(half)] }]
    }
    return out
  }

  const appearanceSections = [
    { title:'界面', icon:'mdi-view-dashboard-outline', cols:[[
      SEL('整体缩放','100%',['80%','90%','100%','110%','125%']),
      SEL('UI 字体','system-ui',['system-ui','PingFang SC','Microsoft YaHei','Noto Sans SC','JetBrainsMono']),
      SEL('连接列表密度','comfortable',[{value:'compact',label:'紧凑'},{value:'comfortable',label:'舒适'},{value:'loose',label:'宽松'}]),
      S('显示连接延迟',true,$t('在连接名右侧显示 ping 值')),
      SEL('标签样式','round',[{value:'round',label:'圆角'},{value:'square',label:'直角'},{value:'underline',label:'下划线'}]),
      S('界面动画',false),
    ]]},
  ]

  const pages = {
    'appearance-terminal':[
      { title:'主题', icon:'mdi-palette-outline', cols:[
        [{ name:'主题模式', tip:'', type:'theme-mode' }],
        [{ name:'主题配色', tip:'', type:'theme-color' }],
      ]},
      { title:'终端显示', icon:'mdi-console', cols:[
        [SEL('终端字体','monospace',['monospace','JetBrainsMono','Menlo','Consolas','Fira Code']),
         SEL('终端字号','13px',['10px','11px','12px','13px','14px','15px','16px','18px','20px']),
         NUM('终端行高',1,'',{min:0.5,max:3,step:0.1}),
         NUM('终端间距',0,'',{min:0,max:10,step:0.5})],
        [S('终端高亮增强',true), S('条纹背景',true), S('WebGL 渲染',true),
         NUM('最大缓存行数',1000,'',{min:100,max:1000000,step:100,wide:true})],
      ]},
      { title:'文件列表显示', icon:'mdi-folder-outline', cols:[
        [SEL('文件列表布局','right',[{value:'right',label:'左右布局'},{value:'bottom',label:'上下布局'},{value:'right-no-local',label:'左右布局（不显示本地文件列表）'},{value:'bottom-with-local',label:'上下布局（显示本地文件列表）'}]),
         SEL('远程文件显示列','name,size',[{value:'name,size',label:'名称,大小'},{value:'name,size,modified',label:'名称,大小,修改时间'},{value:'name,size,permissions',label:'名称,大小,权限'},{value:'name,size,modified,permissions,owner',label:'名称,大小,修改时间,权限,用户组'}])],
        [SEL('本地文件显示列','name,modified,type,size',[{value:'name,modified,type,size',label:'名称,修改时间,类型,大小'},{value:'all',label:'全部'},{value:'name,size',label:'名称,大小'},{value:'name,size,modified',label:'名称,大小,修改时间'},{value:'name,size,modified,permissions,owner',label:'名称,大小,修改时间,权限,用户组'}]),
         S('显示隐藏文件',true)],
      ]},
    ],
    general:[
      { title:'基本', icon:'mdi-cog-outline', cols:[
        [S('中键关闭标签',true), S('界面动画',false), S('智能动态首页',true,$t('首页居中动态流：统计学习分析连接状态并提醒注意事项')), SEL('启动打开','feed',[{value:'feed',label:'智能动态首页'},{value:'list',label:'连接列表'}],$t('启动时默认打开的页面')),
         S('安静时段',true,$t('安静时段内智能动态只推要紧的，其余暂缓')),
         INP('安静开始','23:00',$t('安静时段开始时间，如 23:00')),
         INP('安静结束','07:00',$t('安静时段结束时间，如 07:00')),
         S('作息学习',true,$t('按你的活动时间自动学安静时段，样本不足时用上面设置的时间')),
         S('服务器指标',false,$t('关闭后隐藏右侧实时指标')),
         {name:'关闭窗口行为',tip:'',type:'close-behavior',value:'tray'}, {name:'关闭按钮位置',tip:'',type:'switch-label',value:true,label:$t('靠左')},
         SEL('提示消息位置','bottom',[{value:'top',label:'上'},{value:'bottom',label:'下'},{value:'bottom-left',label:'左下'},{value:'bottom-right',label:'右下'}])],
        [SEL('语言','zh-CN',[{value:'zh-CN',label:'简体中文'},{value:'en-US',label:'English'}]),
         SEL('更新通道','stable',[{value:'stable',label:'稳定通道'},{value:'beta',label:'测试通道'}],$t('检查更新时按通道拉取版本信息')),
         S('自动检查更新',true,$t('启动时与周期性后台检查，有新版时提示')),
         INP('更新检查间隔（小时）','24'),
         S('托盘显示指标',false,$t('在托盘标题/悬停显示 CPU 与内存读数')),
         S('开机自启',false,$t('登录系统时自动启动 LmDesk')),
         S('静默启动到托盘',false,$t('开机自启时隐藏到托盘')),
         S('字体连字',true), S('滚轮缩放',false)],
      ]},
      { title:'系统通知', icon:'mdi-bell-outline', cols:[
        [S('禁止系统通知',false,$t('一键禁止全部系统通知，只进应用内提示；Mac/Windows 原生通知点击回到对应页面')),
         SEL('禁止时长','manual',[{value:'manual',label:'直到手动打开'},{value:'1h',label:'1 小时'},{value:'today',label:'今天'}],$t('禁止系统通知的时长，到期自动恢复')),
         S('告警',true,$t('监控告警与恢复')), S('自动化',true,$t('自动化成功/失败（任务里另可细调）')),
         S('备份',true,$t('自动备份成功/失败'))],
        [S('传输',true,$t('文件传输完成/失败')), S('更新',true,$t('发现新版本')),
         S('连接',true,$t('连接断开/恢复')), S('提示音',false,$t('系统通知带提示音')),
         S('仅窗口不在前台时',true,$t('窗口在前台时只用应用内提示，要紧通知除外')),
         BTN('系统通知权限','申请权限并发送测试',$t('没有通知权限时会自动打开系统通知设置页'),{cmd:'systemNotifyTest'})],
      ]},
      { title:'邮件通知', icon:'mdi-email-outline', cols:[
        [INP('SMTP 服务器','',$t('自动化邮件渠道统一用这里的配置，任务里只需勾邮件')),
         INP('SMTP 端口','465',$t('SSL 常用 465，STARTTLS 常用 587，不加密常用 25')),
         SEL('加密方式','ssl',[{value:'ssl',label:'SSL/TLS（465）'},{value:'starttls',label:'STARTTLS（587）'},{value:'none',label:'不加密（25）'}],$t('与端口对应，选错会握手失败')),
         INP('账号','',$t('SMTP 登录账号，留空则不登录直接发送'))],
        [{name:'SMTP 密码',tip:$t('加密保存，不回显'),type:'password',value:''},
         INP('发件人','',$t('留空用账号，账号也空时用 lmdesk@localhost')),
         INP('默认收件人','',$t('多个用逗号分隔，任务里可覆盖收件人')),
         BTN('测试邮件','发送测试邮件',$t('用上方配置发一封到默认收件人'),{cmd:'mailTest'}),
         BTN('清除 SMTP 密码','清除',$t('删除已加密保存的 SMTP 密码'),{cmd:'mailPasswordClear'})],
      ]},
      { title:'Webhook', icon:'mdi-webhook', cols:[
        [INP('默认地址','',$t('自动化任务未填 Webhook 地址时用这里，留空回退告警面板的全局配置'))],
        [],
      ]},
      { title:'连接健康检查', icon:'mdi-heart-pulse', cols:[
        [{name:'定时巡检间隔',tip:$t('后端巡检，隐藏到托盘也继续'),type:'health-interval',value:''}],
        [BTN('一键检测全部','立即检测',$t('检测全部连接并刷新连接列表状态点'),{cmd:'healthCheckAll'})],
      ]},
      { title:'锁屏设置', icon:'mdi-lock-outline', cols:[
        [S('启动时锁屏',false,$t('启动后先输入锁屏密码')), SEL('自动锁屏','off',[{value:'off',label:'关闭'},{value:'5',label:'5 分钟'},{value:'15',label:'15 分钟'},{value:'30',label:'30 分钟'},{value:'60',label:'1 小时'}])],
        [{name:'锁屏密码',tip:$t('设置后启动/自动锁屏时验证'),type:'password',value:''},
         {name:'记住解锁',tip:$t('主密码存入系统钥匙串，启动时自动解锁连接库'),type:'remember-unlock',value:false}],
      ]},
      { title:'标签', icon:'mdi-tag-outline', cols:[
        [S('关闭前确认',true,$t('关闭 SSH/终端标签时弹出确认')), S('标签闪烁提醒',true,$t('非当前标签有新活动时闪烁'))],
        [S('多行标签',false,$t('标签过多时多行显示')), S('自动缩略标签',true,$t('空间不足时优先缩略标签副标题')),
         S('恢复上次标签',false,$t('启动时恢复上次打开的标签'))],
      ]},
      { title:'编辑器', icon:'mdi-pencil-outline', cols:[
        [SEL('编辑器字体','Monospace',['Monospace','JetBrainsMono','Fira Code','Consolas']), SEL('编辑器字号','14px',['12px','13px','14px','15px','16px']),
         SEL('换行符','(兼容) \\r\\n',['(兼容) \\r\\n','\\n','\\r'])],
        [S('自动换行',false), SEL('Tab 键','tab',[{value:'tab',label:'Tab 字符'},{value:'2-spaces',label:'2 个空格'},{value:'4-spaces',label:'4 个空格'}])],
      ]},
    ],
    ssh:[
      { title:'SSH', icon:'mdi-server-network', cols:[
        [SEL('默认认证方式','password',[{value:'password',label:'密码'},{value:'key',label:'私钥'},{value:'mfa',label:'键盘交互'}]), INP('默认私钥路径','~/.ssh/id_ed25519'), S('连接时自动重连',true,$t('断开后按间隔自动重连'))],
        [INP('连接超时（秒）','15'), INP('心跳间隔（秒）','30'), S('保存终端会话日志',false)],
      ]},
      { title:'终端', icon:'mdi-console', cols:[
        [SEL('字符编码','UTF-8',['UTF-8','GBK','GB18030','ISO-8859-1']), INP('回滚行数','10000'), S('选中即复制',false)],
        [S('右键粘贴',true), SEL('粘贴多行时','ask',[{value:'ask',label:'询问'},{value:'direct',label:'直接粘贴'},{value:'line',label:'逐行发送'}]), S('响铃提醒',false)],
      ]},
    ],
    database:[
      { title:'查询', icon:'mdi-database-search', cols:[
        [INP('单次查询行数上限','1000'), S('执行前确认危险语句',true,$t('DELETE / DROP / TRUNCATE 无 WHERE 时确认')), S('自动补全',true)],
        [SEL('结果集字体大小','12px',['11px','12px','13px','14px']), S('NULL 显示为斜体',true), INP('查询超时（秒）','60')],
      ]},
      { title:'表格', icon:'mdi-table', cols:[
        [S('表头显示类型',true,$t('表数据表头第二行显示字段类型')), S('表头显示注释',true,$t('表数据表头第二行显示字段注释')),
         S('表头显示主键标记',true), S('纵向分割线',true), S('横向分割线',true),
         SEL('斑马纹','third',[{value:'none',label:'关闭'},{value:'odd',label:'隔行'},{value:'third',label:'每三行'}]),
         SEL('行高密度','standard',[{value:'compact',label:'紧凑'},{value:'standard',label:'标准'},{value:'loose',label:'宽松'}]),
         S('显示行号',true), S('长文本换行',false,$t('长文本自动换行显示，最多三行'))],
        [INP('NULL 显示文本','NULL'), S('等宽字体',true),
         SEL('空字符串显示','blank',[{value:'blank',label:'空白'},{value:'empty',label:'(empty) 标记'}]),
         S('数字千分位',false,$t('仅显示，编辑与复制仍用原值')),
         SEL('数字对齐','auto',[{value:'auto',label:'自动'},{value:'left',label:'全部左对齐'},{value:'right',label:'数字右对齐'}]),
         SEL('日期时间格式','original',[{value:'original',label:'原样'},{value:'datetime',label:'YYYY-MM-DD HH:mm:ss'},{value:'date',label:'YYYY-MM-DD'},{value:'short',label:'MM-DD HH:mm'}]),
         SEL('布尔显示','truefalse',[{value:'truefalse',label:'true/false'},{value:'10',label:'1/0'},{value:'yesno',label:'是/否'}]),
         S('记住列宽',true,$t('拖动的列宽按表保存'))],
      ]},
      { title:'查询历史', icon:'mdi-history', cols:[
        [{name:'历史保留天数',tip:$t('过期且未收藏的查询历史自动清理，0 / 空为永久保留'),type:'retention',value:''}],
        [BTN('立即清理过期历史','清理',$t('按保留天数清理过期且未收藏的历史'),{cmd:'historyCleanup'})],
      ]},
      { title:'连接', icon:'mdi-lan', cols:[
        [S('打开连接时自动选择上次库',true), INP('连接池大小','5',$t('MySQL/PostgreSQL/Doris/StarRocks 驱动连接池上限（1-50），其余种类作并发上限；改后下次查询重建池')), S('SSL 默认开启',false)],
        [BTN('驱动管理','查看驱动',$t('应用内置的数据库驱动'),{cmd:'driverList'}), SEL('默认事务隔离级别','repeatable-read',[{value:'read-uncommitted',label:'读未提交'},{value:'read-committed',label:'读已提交'},{value:'repeatable-read',label:'可重复读'},{value:'serializable',label:'串行化'}],$t('适用于 MySQL/PostgreSQL/SQLServer/Doris/StarRocks；其余种类无此概念，不生效'))],
      ]},
    ],
    cli:[
      { title:'CLI 工具', icon:'mdi-console-line', cols:[
        [S('启用 CLI',true,$t('允许在终端用 lmdesk 命令打开连接')), BTN('CLI 状态','刷新 CLI 状态',$t('检测 docker / ssh / git 等是否可用'),{cmd:'cliStatus'}), INP('命令别名','lmdesk')],
        [S('允许 CLI 认领连接',false,$t('外部进程可通过 cliClaim 接管会话')), SEL('日志级别','info',['debug','info','warn','error'])],
      ]},
    ],
    'ai-search':[
      { title:'自定义搜索引擎', icon:'mdi-magnify', cols:[
        [INP('引擎名称','必应'), INP('搜索地址','https://www.bing.com/search?q={keyword}')],
        [S('设为默认搜索引擎',true), BTN('测试搜索','测试',$t('用关键词 LmDesk 打开搜索地址'),{cmd:'testSearch'})],
      ]},
    ],
    ...hotkeySections(),
    storage:[
      { title:'储存仓库', icon:'mdi-harddisk', cols:[
        [INP('本地数据目录',realEnv?$t('加载中…'):'~/Library/Application Support/LmDesk',realEnv?'':$t('浏览器模拟路径'),{disabled:true}),
         BTN('打开目录','打开',$t('在文件管理器中打开数据目录'),{cmd:'openDataDir'}),
         {name:'占用空间',tip:$t('数据目录总大小'),type:'text',value:realEnv?$t('加载中…'):'128.4 MB'}],
        [S('自动备份连接',true,$t('每天到设定时刻自动备份，错过将在下次启动补做')), INP('备份时间','03:00',$t('每日定时备份时刻（时:分）')), INP('备份保留份数','7'), INP('备份目录','~/Downloads',$t('支持 ~ 前缀，不存在自动创建')), BTN('立即备份','备份',$t('备份连接库到上方目录'),{cmd:'backupNow'})],
      ]},
      { title:'导入导出', icon:'mdi-swap-horizontal', cols:[
        [BTN('导出全部连接','导出',$t('打开连接导出弹窗'),{action:'AssetExportDialog'}), BTN('导入连接','导入','',{action:'AssetImportDialog'})],
        [BTN('清理缓存','清理',$t('释放临时文件与日志'),{cmd:'clearCache'}),
         {name:'缓存大小',tip:$t('缓存目录总大小'),type:'text',value:realEnv?$t('加载中…'):'36.2 MB'}],
      ]},
    ],
  }
  return { nav, themes, palettes, appearanceSections, pages }
}
