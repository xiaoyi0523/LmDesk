// Agent Skills：可开关的能力包，启用后把 skill 指令拼进每轮对话上下文。
// 内置 caveman（去废话，三档）；用户可加自定义 skill（名称+指令），存本机。
// 状态存 localStorage，桌面与浏览器预览同一份；不含任何密钥。

export const CAVEMAN_LEVELS = ['off', 'lite', 'full', 'ultra']

const CAVEMAN_COMMON = [
  '先给结论或结果，再给理由，最后给下一步；第一句不预告要做什么，最后一句不总结、不问还有什么需要帮忙。',
  '不寒暄、不铺垫、不复述问题、不解释自己没废话。',
  '代码、命令、路径、数字、报错原文一字不改；不编造缩写。',
  '否定词（不/没/只/除非）不许丢，丢了会翻转意思。',
  '安全警告、不可逆操作确认、用户听不懂时，改用完整句子说清，再恢复简短。',
].join('\n')

export const CAVEMAN_PROMPTS = {
  lite: '回答风格（caveman lite）：去废话，保留完整句子，专业但紧。\n' + CAVEMAN_COMMON + '\n简单问题不超过 3 句；复杂问题先结论再分点，每点一句；只说和问题有关的内容，不主动扩展、不举例。超出视为回答失败。',
  full: '回答风格（caveman full）：像聪明的原始人一样简短，技术实质全留，只杀废话。\n' + CAVEMAN_COMMON + '\n短句或片段句，一句一个意思；能一个词说清不用一句话；工具执行完只报结果和关键数字，不复述过程；列表最多 5 项。超出视为回答失败。',
  ultra: '回答风格（caveman ultra）：压到极致。\n' + CAVEMAN_COMMON + '\n一句话能说完绝不两句；每个事实只说一次；不写连接词和过渡句；结果用「对象 动作 原因」一句带过。超出视为回答失败。',
}

export const BUILTIN_SKILLS = [
  {
    id: 'caveman', name: 'caveman', builtin: true, icon: 'mdi-lightning-bolt-outline',
    desc: '去废话，先给结论，三档可选',
  },
]

const KEY = 'lmdesk-agent-skills'

export function defaultSkillsState() {
  return { cavemanLevel: 'off', custom: [] }
}

function sanitize(raw) {
  const s = defaultSkillsState()
  if (!raw || typeof raw !== 'object') return s
  if (CAVEMAN_LEVELS.includes(raw.cavemanLevel)) s.cavemanLevel = raw.cavemanLevel
  if (Array.isArray(raw.custom)) {
    s.custom = raw.custom
      .filter(c => c && typeof c.name === 'string' && c.name.trim()
        && typeof c.prompt === 'string' && c.prompt.trim())
      .slice(0, 50)
      .map(c => ({
        id: String(c.id || `custom-${c.name.trim()}`),
        name: c.name.trim().slice(0, 40),
        desc: String(c.desc || '').slice(0, 80),
        prompt: c.prompt.trim().slice(0, 4000),
        enabled: c.enabled !== false,
      }))
  }
  return s
}

export function loadSkillsState(storage) {
  try {
    const store = storage || globalThis.localStorage
    return sanitize(JSON.parse(store?.getItem(KEY) || 'null'))
  } catch { return defaultSkillsState() }
}

export function saveSkillsState(state, storage) {
  const clean = sanitize(state)
  try {
    const store = storage || globalThis.localStorage
    store?.setItem(KEY, JSON.stringify(clean))
  } catch { /* 存不下不阻塞使用 */ }
  return clean
}

// 启用中的 skill 指令拼成一段上下文；全关返回空串，发送时不拼。
export function buildSkillsPrompt(state) {
  const s = sanitize(state)
  const parts = []
  if (s.cavemanLevel !== 'off') parts.push(CAVEMAN_PROMPTS[s.cavemanLevel])
  for (const c of s.custom) {
    if (c.enabled) parts.push('技能「' + c.name + '」：\n' + c.prompt)
  }
  return parts.length ? '【已启用技能，严格遵守】\n' + parts.join('\n\n') : ''
}

export function activeSkillCount(state) {
  const s = sanitize(state)
  return (s.cavemanLevel !== 'off' ? 1 : 0) + s.custom.filter(c => c.enabled).length
}

export function addCustomSkill(state, { name, desc = '', prompt }) {
  const s = sanitize(state)
  const n = String(name || '').trim()
  const p = String(prompt || '').trim()
  if (!n || !p) return { state: s, error: 'empty' }
  if (BUILTIN_SKILLS.some(b => b.id === n || b.name === n)
    || s.custom.some(c => c.name === n)) return { state: s, error: 'duplicate' }
  s.custom.push({
    id: `custom-${Date.now().toString(36)}`, name: n.slice(0, 40),
    desc: String(desc || '').trim().slice(0, 80), prompt: p.slice(0, 4000), enabled: true,
  })
  return { state: s, error: '' }
}

export function removeCustomSkill(state, id) {
  const s = sanitize(state)
  s.custom = s.custom.filter(c => c.id !== id)
  return s
}

/** 已启用技能清单（过程展示用）：caveman 带档位，自定义带名称。 */
export function activeSkillList(state) {
  const s = sanitize(state)
  const out = []
  if (s.cavemanLevel !== 'off') out.push({ id: 'caveman', name: 'caveman', level: s.cavemanLevel })
  for (const c of s.custom) if (c.enabled) out.push({ id: c.id, name: c.name, level: '' })
  return out
}
