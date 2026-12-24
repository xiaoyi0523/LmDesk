import type { Theme } from 'vitepress'
import DefaultTheme from 'vitepress/theme'
import Layout from './Layout.vue'
import './style.css'
import './home.css'
import './home-sections.css'
import './hero-dither.css'
import './hero-cta.css'
import './home-gsap.css'
import './home-mobile.css'

export default {
  extends: DefaultTheme,
  Layout,
} satisfies Theme
