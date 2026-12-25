// 首页 GSAP 动效（原版恢复，审计口径收紧版）：
// - 动态 import + 空闲时加载，不进首屏关键路径；加载失败静默，正文照常可见。
// - 只做位移/缩放类装饰动画，不用 opacity 隐藏正文、标题与真实链接；
//   CSS 里也不预先隐藏任何内容，无 JS / 脚本失败时页面完整。
// - prefers-reduced-motion 时不启动；运行中切换到 reduced 立即清理。

type Cleanup = () => void

let heroTailPlayed = false
let onHeroTypewriterComplete: (() => void) | undefined

export function completeHeroTypewriter() {
  onHeroTypewriterComplete?.()
}

export function initHomeGsap(root: HTMLElement | null): Cleanup {
  if (!root || typeof window === 'undefined') return () => {}

  let destroyed = false
  let cleanupInner: Cleanup | undefined
  let idleId = 0
  let timeoutId = 0

  const motionQuery = window.matchMedia('(prefers-reduced-motion: reduce)')

  const teardown = () => {
    cleanupInner?.()
    cleanupInner = undefined
  }

  const onMotionChange = (event: MediaQueryListEvent) => {
    if (event.matches) teardown()
    else schedule()
  }
  motionQuery.addEventListener?.('change', onMotionChange)

  async function start() {
    if (destroyed || motionQuery.matches || cleanupInner) return
    if (document.visibilityState !== 'visible') return
    try {
      const [{ gsap }, { ScrollTrigger }] = await Promise.all([
        import('gsap'),
        import('gsap/ScrollTrigger'),
      ])
      if (destroyed || motionQuery.matches || !root.isConnected) return
      gsap.registerPlugin(ScrollTrigger)

      const ctx = gsap.context(() => {
        const q = gsap.utils.selector(root)

        // 首屏入场：只位移，不淡出正文与链接
        gsap.from(q('.hero-kicker'), { y: 18, duration: 0.7, ease: 'power3.out', clearProps: 'transform' })
        gsap.from(q('.hero-title__line'), {
          y: 34,
          duration: 0.85,
          stagger: 0.12,
          ease: 'expo.out',
          clearProps: 'transform',
        })
        gsap.from(q('.lm-decor-orb'), {
          scale: 0.92,
          duration: 1.1,
          stagger: 0.08,
          ease: 'power2.out',
          clearProps: 'transform',
        })
        // 打字机完成后再让 CTA 与数据源条入场；兜底定时器保证不会一直等
        const playTail = () => {
          if (heroTailPlayed) return
          heroTailPlayed = true
          gsap.from(q('.hero-cta-stack'), {
            y: 26,
            scale: 0.96,
            duration: 0.8,
            ease: 'back.out(1.4)',
            clearProps: 'transform',
          })
          gsap.from(q('.client-strip__item'), {
            y: 16,
            duration: 0.6,
            stagger: 0.06,
            ease: 'power3.out',
            clearProps: 'transform',
          })
          gsap.from(q('.hero-shot'), {
            y: 40,
            duration: 0.9,
            ease: 'power3.out',
            clearProps: 'transform',
          })
        }
        onHeroTypewriterComplete = playTail
        window.setTimeout(playTail, 5200)

        // 滚动显现：位移入场，元素默认可见，触发前不隐藏
        q('.lm-reveal').forEach((el) => {
          const delay = Number((el as HTMLElement).dataset.stagger || 0) / 1000
          gsap.from(el, {
            y: 30,
            duration: 0.8,
            delay,
            ease: 'power3.out',
            clearProps: 'transform',
            scrollTrigger: { trigger: el, start: 'top 90%', once: true },
          })
        })

        // 核心优势三卡：层叠错位入场 + 图示点亮
        q('.security-card').forEach((card, i) => {
          gsap.from(card, {
            y: 44 + i * 14,
            rotateX: 4,
            transformPerspective: 900,
            duration: 0.9,
            ease: 'power3.out',
            clearProps: 'transform',
            scrollTrigger: {
              trigger: card,
              start: 'top 88%',
              once: true,
              onEnter: () =>
                card.querySelector('.security-card__diagram > div')?.classList.add('diagram-live'),
            },
          })
        })

        // 图示装饰动画（aria-hidden 层，可用透明度）
        q('.zero-flow-dot').forEach((dot) => {
          gsap.fromTo(
            dot,
            { y: 0, opacity: 0 },
            {
              y: 96,
              opacity: 1,
              duration: 1.8,
              repeat: -1,
              repeatDelay: 0.6,
              ease: 'power1.inOut',
              scrollTrigger: { trigger: dot, start: 'top 95%' },
            },
          )
        })
        q('.tree-pulse--down').forEach((pulse) => {
          gsap.fromTo(
            pulse,
            { y: 0, opacity: 0 },
            {
              y: 34,
              opacity: 1,
              duration: 1.2,
              repeat: -1,
              repeatDelay: 0.8,
              ease: 'power1.inOut',
              scrollTrigger: { trigger: pulse, start: 'top 95%' },
            },
          )
        })
        q('.audit-scan').forEach((scan) => {
          gsap.fromTo(
            scan,
            { y: 0, opacity: 0 },
            {
              y: 120,
              opacity: 1,
              duration: 2.6,
              repeat: -1,
              repeatDelay: 0.5,
              ease: 'sine.inOut',
              scrollTrigger: { trigger: scan, start: 'top 95%' },
            },
          )
        })

        // 终端窗口：整体位移入场，命令文本本身不隐藏
        q('.terminal-window').forEach((win) => {
          gsap.from(win, {
            y: 36,
            rotateX: 5,
            transformPerspective: 1000,
            duration: 0.9,
            ease: 'power3.out',
            clearProps: 'transform',
            scrollTrigger: { trigger: win, start: 'top 88%', once: true },
          })
          gsap.from(win.querySelectorAll('.terminal-event, .terminal-ready'), {
            x: -14,
            duration: 0.55,
            stagger: 0.16,
            ease: 'power2.out',
            clearProps: 'transform',
            scrollTrigger: { trigger: win, start: 'top 82%', once: true },
          })
        })

        // 能力矩阵与统计：错位位移
        gsap.from(q('.platform-stat'), {
          y: 22,
          duration: 0.65,
          stagger: 0.06,
          ease: 'power3.out',
          clearProps: 'transform',
          scrollTrigger: { trigger: q('.platform-stats')[0], start: 'top 90%', once: true },
        })
        gsap.from(q('.platform-group'), {
          y: 34,
          duration: 0.8,
          stagger: 0.09,
          ease: 'power3.out',
          clearProps: 'transform',
          scrollTrigger: { trigger: q('.platform-grid')[0], start: 'top 90%', once: true },
        })
      }, root)

      const refresh = () => ScrollTrigger.refresh()
      requestAnimationFrame(refresh)
      window.addEventListener('load', refresh, { once: true })

      cleanupInner = () => {
        window.removeEventListener('load', refresh)
        ctx.revert()
        root
          .querySelectorAll('.diagram-live')
          .forEach((el) => el.classList.remove('diagram-live'))
      }
    } catch {
      /* 动效加载失败不影响内容与下载路径 */
    }
  }

  function schedule() {
    if (destroyed || motionQuery.matches) return
    if ('requestIdleCallback' in window) {
      idleId = window.requestIdleCallback(() => void start(), { timeout: 1600 })
    } else {
      timeoutId = window.setTimeout(() => void start(), 240)
    }
  }

  schedule()

  return () => {
    destroyed = true
    if (idleId && 'cancelIdleCallback' in window) window.cancelIdleCallback(idleId)
    if (timeoutId) window.clearTimeout(timeoutId)
    motionQuery.removeEventListener?.('change', onMotionChange)
    onHeroTypewriterComplete = undefined
    heroTailPlayed = false
    teardown()
  }
}
