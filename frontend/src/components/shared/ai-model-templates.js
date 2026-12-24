// AI 模型模板：选模板后只需填 API Key，接口地址/模型名/上下文等由模板预填。
// 地址与模型名按各家官方 OpenAI 兼容接口文档核实（2026-12-25）：
// - DeepSeek：https://api.deepseek.com/v1，deepseek-flash / deepseek-v4-pro，1M 上下文
// - MiMo（小米）：https://api.xiaomimimo.com/v1，mimo-v2.6-pro / mimo-v2.6-flash，1M 上下文
// - Kimi（月之暗面，中国区）：https://api.moonshot.cn/v1，kimi-k3.1-pro / kimi-k3，1M 上下文，温度固定 1.0
// - GLM（智谱）：https://open.bigmodel.cn/api/paas/v4，glm-4.7 系列，200K 上下文
export const AI_MODEL_TEMPLATES = [
  {
    id: 'deepseek', label: 'DeepSeek', base_url: 'https://api.deepseek.com/v1', temperature: 0.7,
    models: [
      { model: 'deepseek-flash', context_window: 1000000 },
      { model: 'deepseek-v4-pro', context_window: 1000000 },
    ],
  },
  {
    id: 'mimo', label: 'MiMo', base_url: 'https://api.xiaomimimo.com/v1', temperature: 0.7,
    models: [
      { model: 'mimo-v2.6-pro', context_window: 1000000 },
      { model: 'mimo-v2.6-flash', context_window: 1000000 },
    ],
  },
  {
    id: 'kimi', label: 'Kimi', base_url: 'https://api.moonshot.cn/v1', temperature: 1,
    models: [
      { model: 'kimi-k3.1-pro', context_window: 1048576 },
      { model: 'kimi-k3', context_window: 1048576 },
    ],
  },
  {
    id: 'glm', label: 'GLM', base_url: 'https://open.bigmodel.cn/api/paas/v4', temperature: 0.7,
    models: [
      { model: 'glm-4.7', context_window: 200000 },
      { model: 'glm-4.7-flashx', context_window: 200000 },
      { model: 'glm-4.7-flash', context_window: 200000 },
    ],
  },
]

export const templateById = (id) => AI_MODEL_TEMPLATES.find(t => t.id === id) || null

// 已有同名模型时给模板名加序号，避免列表里分不清
export function uniqueTemplateName(label, existingNames = []) {
  const taken = new Set(existingNames)
  if (!taken.has(label)) return label
  for (let i = 2; ; i++) {
    const name = `${label} ${i}`
    if (!taken.has(name)) return name
  }
}

// 把模板参数预填进表单（保留已输入的 API Key 与高级项），返回同一表单对象
export function applyTemplateToForm(form, template, existingNames = []) {
  const first = template.models[0]
  form.name = uniqueTemplateName(template.label, existingNames)
  form.base_url = template.base_url
  form.model = first.model
  form.context_window = first.context_window
  form.temperature = template.temperature
  return form
}

// 模板内切换模型时同步上下文窗口
export function applyTemplateModel(form, template, model) {
  const found = template.models.find(m => m.model === model)
  form.model = model
  if (found) form.context_window = found.context_window
  return form
}

// 模型下拉选项：获取到的服务商列表优先，没获取/获取失败回退模板预置常用模型；
// 当前选中不在列表里时保留在首位，避免下拉空白丢值
export function modelOptionsFor(template, fetchedModels = [], current = '') {
  const base = fetchedModels.length ? fetchedModels : (template?.models.map(m => m.model) || [])
  const cur = String(current || '').trim()
  return cur && !base.includes(cur) ? [cur, ...base] : [...base]
}
