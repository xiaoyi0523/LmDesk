<template>
  <div class="async-state" role="status" aria-live="polite">
    <span class="spinner" aria-hidden="true"></span>
    <span>{{ $t('正在加载页面…') }}</span>
  </div>
</template>
<style scoped>
.async-state{height:100%;min-height:160px;display:flex;flex-direction:column;align-items:center;justify-content:center;gap:8px;color:var(--muted);font-size:12px}
.spinner{width:24px;height:24px;border-radius:50%;border:3px solid var(--border-soft);border-top-color:var(--primary);animation:spin .85s ease infinite}
@keyframes spin{to{transform:rotate(360deg)}}
</style>
