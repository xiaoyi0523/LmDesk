// ESLint flat config：Vue 3 SFC + 纯 JS。
// 口径：真 bug（未定义变量、重复键、模板错误等）error；存量风格/结构问题
// 先 warn 如实计数，逐步清理，不为过 lint 大改业务组件。
import js from '@eslint/js'
import pluginVue from 'eslint-plugin-vue'
import globals from 'globals'

export default [
  {
    ignores: ['dist/**', 'node_modules/**', 'src/styles/**'],
  },
  js.configs.recommended,
  ...pluginVue.configs['flat/essential'],
  {
    files: ['**/*.{js,mjs,vue}'],
    languageOptions: {
      ecmaVersion: 'latest',
      sourceType: 'module',
      globals: {
        ...globals.browser,
        // Tauri 注入 / 桌面壳全局
        __TAURI_INTERNALS__: 'readonly',
      },
    },
    rules: {
      // 存量代码大量空 catch 做降级兜底（浏览器预览/Tauri 不可用时静默），
      // 保留为 warn 计数，不逐处改业务代码。
      'no-empty': ['warn', { allowEmptyCatch: true }],
      'no-unused-vars': ['warn', {
        argsIgnorePattern: '^_',
        varsIgnorePattern: '^_',
        caughtErrors: 'none',
      }],
      // 单文件组件多为单字命名（Editor.vue / Ftp.vue 等），改名牵动 registry，warn 计数
      'vue/multi-word-component-names': 'warn',
      // props 直改等存量问题先 warn，避免为 lint 改组件结构
      'vue/no-mutating-props': 'warn',
      'vue/no-side-effects-in-computed-properties': 'warn',
      'vue/no-async-in-computed-properties': 'warn',
      'vue/require-v-for-key': 'warn',
      'vue/no-v-html': 'warn',
      'vue/no-template-shadow': 'warn',
      'vue/valid-v-for': 'warn',
      'vue/no-unused-vars': 'warn',
      'vue/no-unused-components': 'warn',
      // 终端日志剥 ANSI 转义 / 过滤控制字符是刻意写法（SshTerminal、ServerInfoSummary）
      'no-control-regex': 'warn',
    },
  },
  {
    // i18n 单字映射表：同字重复键后写覆盖先写，是该表既有写法；
    // i18n 正在并行改动，此处只降为 warn 计数，不动该文件。
    files: ['src/api/i18n.js'],
    rules: { 'no-dupe-keys': 'warn' },
  },
  {
    // node:test 测试文件
    files: ['**/*.test.mjs'],
    languageOptions: {
      globals: { ...globals.node },
    },
  },
  {
    // 构建/配置脚本跑在 Node
    files: ['vite.config.js', 'eslint.config.js', 'scripts/**/*.mjs'],
    languageOptions: {
      globals: { ...globals.node },
    },
  },
]
