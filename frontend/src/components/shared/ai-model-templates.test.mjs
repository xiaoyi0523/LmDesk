import { test } from 'node:test'
import assert from 'node:assert/strict'
import { AI_MODEL_TEMPLATES, templateById, uniqueTemplateName, applyTemplateToForm, applyTemplateModel } from './ai-model-templates.js'

test('四家模板齐全且地址/模型/上下文都预填', () => {
  assert.deepEqual(AI_MODEL_TEMPLATES.map(t => t.id), ['deepseek', 'mimo', 'kimi', 'glm'])
  for (const t of AI_MODEL_TEMPLATES) {
    assert.match(t.base_url, /^https:\/\//, t.id)
    assert.ok(t.models.length >= 2, t.id)
    for (const m of t.models) {
      assert.ok(m.model, t.id)
      assert.ok(m.context_window >= 200000, t.id)
    }
  }
  assert.equal(templateById('deepseek').base_url, 'https://api.deepseek.com/v1')
  assert.equal(templateById('mimo').base_url, 'https://api.xiaomimimo.com/v1')
  assert.equal(templateById('kimi').base_url, 'https://api.moonshot.cn/v1')
  assert.equal(templateById('glm').base_url, 'https://open.bigmodel.cn/api/paas/v4')
  assert.equal(templateById('custom'), null)
})

test('Kimi 温度固定 1.0，其余模板 0.7', () => {
  assert.equal(templateById('kimi').temperature, 1)
  for (const id of ['deepseek', 'mimo', 'glm']) assert.equal(templateById(id).temperature, 0.7)
})

test('套模板只预填参数，保留已输入的 API Key', () => {
  const form = { name: '', base_url: '', model: '', api_key: 'sk-test', context_window: 128000, temperature: 0.7 }
  applyTemplateToForm(form, templateById('glm'), [])
  assert.equal(form.name, 'GLM')
  assert.equal(form.base_url, 'https://open.bigmodel.cn/api/paas/v4')
  assert.equal(form.model, 'glm-4.7')
  assert.equal(form.context_window, 200000)
  assert.equal(form.api_key, 'sk-test')
})

test('已有同名模型时模板名加序号', () => {
  assert.equal(uniqueTemplateName('DeepSeek', []), 'DeepSeek')
  assert.equal(uniqueTemplateName('DeepSeek', ['DeepSeek']), 'DeepSeek 2')
  assert.equal(uniqueTemplateName('DeepSeek', ['DeepSeek', 'DeepSeek 2']), 'DeepSeek 3')
})

test('模板内切换模型同步上下文窗口', () => {
  const form = { model: '', context_window: 0 }
  applyTemplateModel(form, templateById('kimi'), 'kimi-k3')
  assert.equal(form.model, 'kimi-k3')
  assert.equal(form.context_window, 1048576)
})
