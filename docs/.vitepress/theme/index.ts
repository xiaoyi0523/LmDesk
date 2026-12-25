import type { Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme'
import Layout from './Layout.vue'
import './style.css'
import './home.css'

export default {
  extends: DefaultTheme,
  Layout,
} satisfies Theme
