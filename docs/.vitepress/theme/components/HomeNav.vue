<script setup lang="ts">
import { onMounted, onUnmounted, ref } from 'vue'

type NavItem = {
  label: string
  link?: string
  external?: boolean
  children?: { label: string; link: string; external?: boolean }[]
}

const props = defineProps<{
  items: NavItem[]
}>()

const mobileOpen = ref(false)
const openMenu = ref<string | null>(null)

function toggleMobile() {
  mobileOpen.value = !mobileOpen.value
  document.documentElement.classList.toggle('lm-mobile-menu-open', mobileOpen.value)
}

function closeMobile() {
  mobileOpen.value = false
  document.documentElement.classList.remove('lm-mobile-menu-open')
}

function toggleDropdown(label: string) {
  openMenu.value = openMenu.value === label ? null : label
}

function onEsc(e: KeyboardEvent) {
  if (e.key === 'Escape') closeMobile()
}

onMounted(() => window.addEventListener('keydown', onEsc))
onUnmounted(() => {
  window.removeEventListener('keydown', onEsc)
  closeMobile()
})
</script>

<template>
  <nav class="lm-nav" :class="{ 'is-mobile-open': mobileOpen }" aria-label="主导航">
    <a class="lm-nav__brand" href="/LmDesk/">
      <img class="lm-nav__logo" :src="'/LmDesk/logo.png'" alt="LmDesk Logo" width="32" height="32" />
      <span class="lm-nav__brand-text">
        <span class="lm-nav__brand-name">LmDesk</span>
        <span class="lm-nav__brand-badge">开源免费</span>
      </span>
    </a>

    <div class="lm-nav__links">
      <template v-for="item in props.items" :key="item.label">
        <div
          v-if="item.children?.length"
          class="lm-nav__item lm-nav__item--menu"
          :class="{ 'is-open': openMenu === item.label }"
        >
          <button
            type="button"
            class="lm-nav__link lm-nav__trigger"
            :aria-expanded="openMenu === item.label ? 'true' : 'false'"
            @click="toggleDropdown(item.label)"
          >
            <span>{{ item.label }}</span>
            <span class="lm-nav__chevron" aria-hidden="true" />
          </button>
          <div class="lm-nav__dropdown" role="menu">
            <a
              v-for="child in item.children"
              :key="child.link"
              :href="child.link"
              :target="child.external ? '_blank' : undefined"
              :rel="child.external ? 'noreferrer' : undefined"
              role="menuitem"
              @click="closeMobile"
            >
              <span>{{ child.label }}</span>
              <span v-if="child.external" class="lm-nav__external" aria-hidden="true">↗</span>
            </a>
          </div>
        </div>
        <a
          v-else
          class="lm-nav__link"
          :href="item.link"
          :target="item.external ? '_blank' : undefined"
          :rel="item.external ? 'noreferrer' : undefined"
        >
          {{ item.label }}
        </a>
      </template>
    </div>

    <div class="lm-nav__actions"><a class="lm-nav__link" href="https://github.com/xiaoyi0523/LmDesk/releases" target="_blank" rel="noreferrer">下载</a></div>

    <button
      type="button"
      class="lm-nav__mobile-btn"
      :class="{ 'is-open': mobileOpen }"
      :aria-expanded="mobileOpen ? 'true' : 'false'"
      aria-controls="lm-mobile-menu"
      :aria-label="mobileOpen ? '关闭导航菜单' : '打开导航菜单'"
      @click="toggleMobile"
    >
      <span /><span /><span />
    </button>

    <Teleport to="body">
      <div
        v-if="mobileOpen"
        id="lm-mobile-menu"
        class="lm-nav__mobile is-open"
        role="dialog"
        aria-modal="true"
        aria-label="导航菜单"
        @click.self="closeMobile"
      >
        <div class="lm-nav__mobile-inner">
          <template v-for="item in props.items" :key="'m-' + item.label">
            <div v-if="item.children?.length" class="lm-nav__mobile-group">
              <p class="lm-nav__mobile-label">{{ item.label }}</p>
              <a
                v-for="child in item.children"
                :key="child.link"
                :href="child.link"
                :target="child.external ? '_blank' : undefined"
                :rel="child.external ? 'noreferrer' : undefined"
                @click="closeMobile"
              >
                {{ child.label }}
              </a>
            </div>
            <a
              v-else
              class="lm-nav__mobile-link"
              :href="item.link"
              :target="item.external ? '_blank' : undefined"
              :rel="item.external ? 'noreferrer' : undefined"
              @click="closeMobile"
            >
              {{ item.label }}
            </a>
          </template>
        </div>
      </div>
    </Teleport>
  </nav>
</template>
