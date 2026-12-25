<script setup lang="ts">
import { nextTick, onMounted, onUnmounted, ref } from 'vue'
import { withBase } from 'vitepress'
import { CHANGELOG_URL, GUIDE_GROUPS, LICENSE_URL, REPO_URL } from '../data/site'

// 导航：功能场景 / 使用教程（披露下拉）/ 更新记录 / GitHub / 选择安装包。
// 下拉是普通披露按钮 + 链接列表，不冒充 menu；aria-expanded 与可见状态同源。

const openMenu = ref(false)
const mobileOpen = ref(false)
const triggerRef = ref<HTMLButtonElement | null>(null)
const mobileBtnRef = ref<HTMLButtonElement | null>(null)
const dialogRef = ref<HTMLElement | null>(null)
const navRef = ref<HTMLElement | null>(null)

let inertTarget: HTMLElement | null = null

function closeMenu() {
  openMenu.value = false
}

function toggleMenu() {
  openMenu.value = !openMenu.value
}

function onMenuMouseEnter() {
  openMenu.value = true
}

function onMenuMouseLeave() {
  openMenu.value = false
}

function onMenuFocusOut(event: FocusEvent) {
  const wrap = event.currentTarget as HTMLElement
  if (!wrap.contains(event.relatedTarget as Node | null)) closeMenu()
}

function onMenuKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape' && openMenu.value) {
    event.preventDefault()
    closeMenu()
    triggerRef.value?.focus()
  }
}

function onDocumentClick(event: MouseEvent) {
  if (!openMenu.value) return
  if (navRef.value && !navRef.value.contains(event.target as Node)) closeMenu()
}

// ---- 手机菜单：模态焦点管理 ----
async function openMobile() {
  mobileOpen.value = true
  document.documentElement.classList.add('lm-scroll-lock')
  // 背景 inert：对话框 Teleport 到 body，#app 是其余全部内容
  inertTarget = document.getElementById('app')
  if (inertTarget) {
    inertTarget.setAttribute('inert', '')
    inertTarget.setAttribute('aria-hidden', 'true')
  }
  await nextTick()
  const first = dialogRef.value?.querySelector<HTMLElement>('[data-autofocus]')
  first?.focus()
}

function closeMobile(restoreFocus = true) {
  if (!mobileOpen.value) return
  mobileOpen.value = false
  document.documentElement.classList.remove('lm-scroll-lock')
  if (inertTarget) {
    inertTarget.removeAttribute('inert')
    inertTarget.removeAttribute('aria-hidden')
    inertTarget = null
  }
  if (restoreFocus) mobileBtnRef.value?.focus()
}

function toggleMobile() {
  if (mobileOpen.value) closeMobile()
  else void openMobile()
}

function onDialogKeydown(event: KeyboardEvent) {
  if (event.key === 'Escape') {
    event.preventDefault()
    closeMobile()
    return
  }
  if (event.key !== 'Tab' || !dialogRef.value) return
  const focusables = Array.from(
    dialogRef.value.querySelectorAll<HTMLElement>('a[href], button:not([disabled])'),
  ).filter((el) => el.offsetParent !== null || el === document.activeElement)
  if (!focusables.length) return
  const first = focusables[0]
  const last = focusables[focusables.length - 1]
  if (event.shiftKey && document.activeElement === first) {
    event.preventDefault()
    last.focus()
  } else if (!event.shiftKey && document.activeElement === last) {
    event.preventDefault()
    first.focus()
  }
}

let breakpoint: MediaQueryList | null = null
function onBreakpointChange(event: MediaQueryListEvent) {
  // 跨过 960 断点立即清理菜单状态，不残留
  if (!event.matches) closeMobile(false)
  closeMenu()
}

onMounted(() => {
  document.addEventListener('click', onDocumentClick)
  breakpoint = window.matchMedia('(max-width: 960px)')
  breakpoint.addEventListener?.('change', onBreakpointChange)
})

onUnmounted(() => {
  document.removeEventListener('click', onDocumentClick)
  breakpoint?.removeEventListener?.('change', onBreakpointChange)
  closeMobile(false)
})
</script>

<template>
  <nav ref="navRef" class="lm-nav" aria-label="主导航">
    <a class="lm-nav__brand" :href="withBase('/')" aria-label="LmDesk 首页">
      <img class="lm-nav__logo" :src="withBase('/logo-64.png')" alt="" width="32" height="32" />
      <span class="lm-nav__brand-name">LmDesk</span>
      <span class="lm-nav__badge">免费开源</span>
    </a>

    <div class="lm-nav__links">
      <a class="lm-nav__link" href="#scenes">功能场景</a>
      <div
        class="lm-nav__item"
        :class="{ 'is-open': openMenu }"
        @mouseenter="onMenuMouseEnter"
        @mouseleave="onMenuMouseLeave"
        @focusout="onMenuFocusOut"
        @keydown="onMenuKeydown"
      >
        <button
          ref="triggerRef"
          type="button"
          class="lm-nav__link lm-nav__trigger"
          :aria-expanded="openMenu ? 'true' : 'false'"
          aria-controls="lm-guide-menu"
          @click="toggleMenu"
        >
          使用教程
          <span class="lm-nav__chevron" aria-hidden="true" />
        </button>
        <!-- 显隐靠 .is-open 类 + CSS 过渡（opacity/位移/缩放），不用 v-show 硬切，展开收起都有动画 -->
        <div id="lm-guide-menu" class="lm-nav__dropdown">
          <div v-for="group in GUIDE_GROUPS" :key="group.title" class="lm-nav__group">
            <p class="lm-nav__group-title">{{ group.title }}</p>
            <a
              v-for="item in group.links"
              :key="item.link"
              class="lm-nav__dropdown-link"
              :href="withBase(item.link)"
              @click="closeMenu"
            >{{ item.label }}</a>
          </div>
          <a class="lm-nav__dropdown-all" href="#guides" @click="closeMenu">查看全部教程目录 →</a>
        </div>
      </div>
      <a class="lm-nav__link" :href="CHANGELOG_URL" target="_blank" rel="noreferrer">更新记录</a>
      <a class="lm-nav__link" :href="REPO_URL" target="_blank" rel="noreferrer">GitHub</a>
      <a class="lm-nav__cta" :href="withBase('/guide/install#choose')">选择安装包</a>
    </div>

    <button
      ref="mobileBtnRef"
      type="button"
      class="lm-nav__mobile-btn"
      :aria-expanded="mobileOpen ? 'true' : 'false'"
      aria-controls="lm-mobile-menu"
      :aria-label="mobileOpen ? '关闭导航菜单' : '打开导航菜单'"
      @click="toggleMobile"
    >
      <span aria-hidden="true" /><span aria-hidden="true" /><span aria-hidden="true" />
    </button>

    <Teleport to="body">
      <Transition name="lm-mobile">
      <div
        v-if="mobileOpen"
        id="lm-mobile-menu"
        ref="dialogRef"
        class="lm-mobile-menu"
        role="dialog"
        aria-modal="true"
        aria-label="导航菜单"
        @keydown="onDialogKeydown"
        @click.self="closeMobile()"
      >
        <div class="lm-mobile-menu__panel">
          <div class="lm-mobile-menu__head">
            <span class="lm-mobile-menu__brand">
              <img :src="withBase('/logo-64.png')" alt="" width="28" height="28" />
              LmDesk
            </span>
            <button
              type="button"
              class="lm-mobile-menu__close"
              data-autofocus
              aria-label="关闭导航菜单"
              @click="closeMobile()"
            >✕</button>
          </div>
          <a class="lm-mobile-menu__cta" :href="withBase('/guide/install#choose')" @click="closeMobile(false)">
            选择安装包
          </a>
          <a class="lm-mobile-menu__link" href="#guides" @click="closeMobile(false)">教程目录</a>
          <a class="lm-mobile-menu__link" href="#scenes" @click="closeMobile(false)">功能场景</a>
          <div v-for="group in GUIDE_GROUPS" :key="'m-' + group.title" class="lm-mobile-menu__group">
            <p class="lm-mobile-menu__group-title">{{ group.title }}</p>
            <a
              v-for="item in group.links"
              :key="item.link"
              class="lm-mobile-menu__link"
              :href="withBase(item.link)"
              @click="closeMobile(false)"
            >{{ item.label }}</a>
          </div>
          <div class="lm-mobile-menu__foot">
            <a :href="REPO_URL" target="_blank" rel="noreferrer">GitHub</a>
            <a :href="CHANGELOG_URL" target="_blank" rel="noreferrer">更新记录</a>
            <a :href="LICENSE_URL" target="_blank" rel="noreferrer">MIT 许可证</a>
          </div>
        </div>
      </div>
      </Transition>
    </Teleport>
  </nav>
</template>
