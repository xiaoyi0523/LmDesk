import gsap from 'gsap'
import { ScrollTrigger } from 'gsap/ScrollTrigger'

gsap.registerPlugin(ScrollTrigger)

const EASE = {
  out: 'power3.out',
  outExpo: 'expo.out',
  nav: 'power4.out',
  spring: 'back.out(1.35)',
  springSoft: 'back.out(1.15)',
} as const

const SCROLL_START = 'top bottom'

function refreshTriggersLater() {
  requestAnimationFrame(() => ScrollTrigger.refresh())
  window.addEventListener('load', () => ScrollTrigger.refresh(), { once: true })
}

function prefersReducedMotion(): boolean {
  return window.matchMedia('(prefers-reduced-motion: reduce)').matches
}

function shouldSkipReveal(el: HTMLElement): boolean {
  if (el.closest('.section-final-cta')) return true
  if (el.matches('.security-card, .process-card, .faq-item, .cli-visual')) return true
  if (el.dataset.reveal === 'mission') return true
  return false
}

function revealInstant(root: ParentNode) {
  gsap.set(root.querySelectorAll('.lm-anim, .lm-reveal, .client-strip__item, .terminal-event, .terminal-ready, .terminal-cursor, .hero-title__line, .process-card, .faq-item, .security-card'), {
    autoAlpha: 1,
    x: 0,
    y: 0,
    scale: 1,
    rotate: 0,
    rotateX: 0,
    clipPath: 'none',
    clearProps: 'transform,filter,clipPath',
  })
  gsap.set(root.querySelectorAll('.terminal-type'), { width: '20ch' })
  gsap.set(root.querySelector('.lm-nav'), { autoAlpha: 1, y: 0 })
  gsap.set(root.querySelector('.lm-nav__actions'), { autoAlpha: 1 })
  gsap.set(root.querySelector('.feature-ticker__track'), { x: 0 })
  gsap.set(root.querySelectorAll('[data-reveal="mission"] .trust-panel, [data-reveal="mission"] blockquote, .section-final-cta .final-cta-title, .section-final-cta .final-cta-desc, .section-final-cta .hero-cta-stack'), { autoAlpha: 1 })
}

let heroTailPlayed = false
let onHeroTypewriterComplete: (() => void) | undefined

export function completeHeroTypewriter() {
  onHeroTypewriterComplete?.()
}

function playHeroTailEntrance() {
  if (heroTailPlayed) return
  heroTailPlayed = true

  const tl = gsap.timeline({
    defaults: { ease: EASE.out },
    onComplete: () => ScrollTrigger.refresh(),
  })

  tl.fromTo(
    '.section-hero .hero-cta-stack',
    { autoAlpha: 0, y: 36, scale: 0.88 },
    { autoAlpha: 1, y: 0, scale: 1, duration: 0.95, ease: EASE.spring, clearProps: 'transform' },
  )
    .fromTo(
      '.section-hero .hero-ghost-link span',
      { x: -10, autoAlpha: 0 },
      { x: 0, autoAlpha: 1, duration: 0.55, ease: EASE.out, clearProps: 'transform' },
      '-=0.45',
    )
    .fromTo(
      '.section-hero .client-strip',
      { autoAlpha: 0, y: 24 },
      { autoAlpha: 1, y: 0, duration: 0.75, clearProps: 'transform' },
      '-=0.35',
    )
    .fromTo(
      '.section-hero .client-strip__item',
      { autoAlpha: 0, y: 18, scale: 0.9, filter: 'blur(6px)' },
      {
        autoAlpha: 1,
        y: 0,
        scale: 1,
        filter: 'blur(0px)',
        duration: 0.65,
        stagger: 0.07,
        ease: EASE.out,
        clearProps: 'transform,filter',
      },
      '-=0.55',
    )

  return tl
}

function initHeroEntrance(): () => void {
  const nav = document.querySelector('.lm-nav')
  if (nav) {
    gsap.fromTo(
      nav,
      { autoAlpha: 0, y: -28, filter: 'blur(10px)' },
      { autoAlpha: 1, y: 0, filter: 'blur(0px)', duration: 0.9, ease: EASE.nav, clearProps: 'transform,filter' },
    )
  }

  const author = document.querySelector('.lm-nav__actions')
  if (author) {
    gsap.fromTo(
      author,
      { autoAlpha: 0 },
      {
        autoAlpha: 1,
        duration: 0.6,
        ease: EASE.out,
        delay: 0.28,
      },
    )
  }

  gsap.set('.hero-aurora, .hero-light-pillar, .dither-field', { autoAlpha: 0, scale: 1.14 })
  gsap.to('.hero-aurora', { autoAlpha: 0.9, scale: 1, duration: 2, ease: 'power2.out' }, 0)
  gsap.to('.hero-light-pillar', { autoAlpha: 0.65, scale: 1, duration: 1.7, ease: 'power2.out' }, 0.08)
  gsap.to('.dither-field', { autoAlpha: 0.72, scale: 1.08, duration: 2.2, ease: 'power3.out' }, 0.04)

  const tl = gsap.timeline({ defaults: { ease: EASE.out } })

  tl.fromTo(
    '.hero-kicker',
    { autoAlpha: 0, y: 18, letterSpacing: '0.42em', clipPath: 'inset(0 100% 0 0)' },
    { autoAlpha: 1, y: 0, letterSpacing: '0.22em', clipPath: 'inset(0 0% 0 0)', duration: 1.05, ease: EASE.outExpo },
    0.18,
  )
    .fromTo(
      '.hero-title__line',
      { autoAlpha: 0, filter: 'blur(10px)' },
      {
        autoAlpha: 1,
        filter: 'blur(0px)',
        duration: 1,
        stagger: 0.16,
        ease: EASE.outExpo,
        clearProps: 'filter',
      },
      0.32,
    )

  let tailStarted = false
  const startTail = () => {
    if (tailStarted) return
    tailStarted = true
    playHeroTailEntrance()
  }

  onHeroTypewriterComplete = startTail
  const fallbackTimer = window.setTimeout(startTail, 9000)

  return () => {
    onHeroTypewriterComplete = undefined
    window.clearTimeout(fallbackTimer)
  }
}

function isMobileViewport(): boolean {
  return window.matchMedia('(max-width: 960px)').matches
}

function initHeroParallax() {
  const hero = document.querySelector('.section-hero')
  if (!hero) return

  const mobile = isMobileViewport()
  const scrub = { trigger: hero, start: 'top top', end: 'bottom top', scrub: mobile ? 0.8 : 1.4 }

  gsap.fromTo('.hero-aurora', { y: 0 }, { y: mobile ? 48 : 90, ease: 'none', scrollTrigger: scrub })
  gsap.fromTo(
    '.hero-light-pillar',
    { y: 0, opacity: 0.65 },
    { y: mobile ? 64 : 130, opacity: mobile ? 0.35 : 0.15, ease: 'none', scrollTrigger: scrub },
  )
  gsap.fromTo(
    '.dither-field',
    { y: 0, scale: 1.08 },
    { y: mobile ? 56 : 110, scale: mobile ? 1.04 : 1.02, ease: 'none', scrollTrigger: scrub },
  )

  // 用 opacity 而非 autoAlpha，避免滚回顶部后 visibility 卡在 hidden
  // 小屏减弱淡出，避免 Hero 文案过早消失
  gsap.fromTo(
    '.hero-kicker, .hero-title, .hero-subtitle',
    { y: 0, opacity: 1 },
    {
      y: mobile ? -24 : -60,
      opacity: mobile ? 0.72 : 0,
      ease: 'none',
      scrollTrigger: {
        trigger: hero,
        start: 'top top',
        end: mobile ? '50% top' : '65% top',
        scrub: mobile ? 0.55 : 0.8,
      },
    },
  )
}

function initScrollReveals(root: ParentNode) {
  root.querySelectorAll<HTMLElement>('.lm-reveal').forEach((el) => {
    if (shouldSkipReveal(el)) return

    const delay = Number.parseInt(el.dataset.stagger ?? '0', 10) / 1000
    const isHeading = el.matches('h2, .security-title, .section-kicker')

    gsap.fromTo(
      el,
      {
        autoAlpha: 0,
        y: isHeading ? 48 : 36,
        clipPath: isHeading ? 'inset(100% 0 0 0)' : 'inset(0 0 0 0)',
        filter: isHeading ? 'blur(0px)' : 'blur(5px)',
      },
      {
        autoAlpha: 1,
        y: 0,
        clipPath: 'inset(0% 0 0 0)',
        filter: 'blur(0px)',
        duration: isHeading ? 1.05 : 0.95,
        delay,
        ease: EASE.outExpo,
        clearProps: 'filter',
        scrollTrigger: {
          trigger: el,
          start: SCROLL_START,
          once: true,
        },
      },
    )

    if (el.matches('.security-kicker')) {
      const line = el.querySelector('i')
      if (line) {
        gsap.fromTo(
          line,
          { scaleX: 0, transformOrigin: 'left center' },
          {
            scaleX: 1,
            duration: 0.9,
            delay: delay + 0.15,
            ease: EASE.outExpo,
            scrollTrigger: { trigger: el, start: SCROLL_START, once: true },
          },
        )
      }
    }
  })
}

function initSecurityCards(root: ParentNode) {
  const cards = root.querySelectorAll<HTMLElement>('.security-card')
  if (!cards.length) return

  ScrollTrigger.batch(cards, {
    start: SCROLL_START,
    once: true,
    onEnter: (batch) => {
      gsap.fromTo(
        batch,
        {
          autoAlpha: 0,
          y: 64,
          rotateX: 14,
          transformPerspective: 900,
          transformOrigin: 'center top',
        },
        {
          autoAlpha: 1,
          y: 0,
          rotateX: 0,
          duration: 1.05,
          stagger: 0.16,
          ease: EASE.out,
        },
      )

      batch.forEach((card, index) => {
        const inner = card.querySelectorAll('.pill, .workspace-box, .audit-entry, .folder-node, .pollution-badge, .ledger-badge')
        if (!inner.length) return

        gsap.fromTo(
          inner,
          { autoAlpha: 0, y: 14, scale: 0.88 },
          {
            autoAlpha: 1,
            y: 0,
            scale: 1,
            duration: 0.55,
            stagger: 0.06,
            delay: 0.35 + index * 0.08,
            ease: EASE.springSoft,
          },
        )

        const diagram = card.querySelector('.zero-diagram, .workspace-diagram, .audit-diagram')
        if (diagram) {
          gsap.delayedCall(1.05 + index * 0.12, () => startSecurityDiagramLoop(diagram))
        }
      })
    },
  })
}

function startSecurityDiagramLoop(diagram: Element) {
  if (diagram.classList.contains('diagram-live')) return
  diagram.classList.add('diagram-live')

  if (diagram.classList.contains('zero-diagram')) {
    startZeroDiagramLoop(diagram)
  } else if (diagram.classList.contains('workspace-diagram')) {
    startWorkspaceDiagramLoop(diagram)
  } else if (diagram.classList.contains('audit-diagram')) {
    startAuditDiagramLoop(diagram)
  }
}

function startZeroDiagramLoop(diagram: Element) {
  const dot = diagram.querySelector('.zero-flow-dot')
  const pulses = diagram.querySelectorAll('.zero-sync-pulse')
  const pills = diagram.querySelectorAll('.pill')

  if (dot) {
    gsap.timeline({ repeat: -1 })
      .set(dot, { top: 38, opacity: 0, scale: 0.5 })
      .to(dot, { top: 86, opacity: 1, scale: 1, duration: 0.85, ease: 'power1.in' })
      .to(dot, { top: 130, opacity: 0, scale: 0.5, duration: 0.85, ease: 'power1.out' })
      .to({}, { duration: 0.45 })
  }

  pulses.forEach((pulse, index) => {
    gsap.fromTo(
      pulse,
      { scaleX: 0, opacity: 0 },
      {
        scaleX: 1,
        opacity: 0.95,
        duration: 0.5,
        repeat: -1,
        yoyo: true,
        repeatDelay: 1.2,
        delay: index * 0.4,
        ease: 'power2.inOut',
        transformOrigin: pulse.classList.contains('zero-sync-pulse--r') ? 'left center' : 'right center',
      },
    )
  })

  pills.forEach((pill, index) => {
    if (pill.classList.contains('pill-bottom')) {
      gsap.to(pill, {
        y: -3,
        xPercent: -50,
        duration: 1.8,
        repeat: -1,
        yoyo: true,
        ease: 'sine.inOut',
        delay: index * 0.15,
      })
    } else {
      gsap.to(pill, {
        y: -4,
        duration: 1.6 + index * 0.1,
        repeat: -1,
        yoyo: true,
        ease: 'sine.inOut',
        delay: index * 0.2,
      })
    }
    gsap.to(pill, {
      borderColor: 'rgb(30 144 255 / 0.55)',
      duration: 1.3,
      repeat: -1,
      yoyo: true,
      ease: 'sine.inOut',
      delay: index * 0.25,
    })
  })
}

function startWorkspaceDiagramLoop(diagram: Element) {
  const down = diagram.querySelector('.tree-pulse--down')
  const left = diagram.querySelector('.tree-pulse--left')
  const right = diagram.querySelector('.tree-pulse--right')
  const tags = diagram.querySelectorAll<HTMLElement>('.ws-tag')
  const badge = diagram.querySelector('.pollution-badge')

  const flow = gsap.timeline({ repeat: -1, repeatDelay: 0.5 })
  if (down) {
    flow
      .fromTo(down, { top: 48, opacity: 0, scale: 0.6 }, { top: 82, opacity: 1, scale: 1, duration: 0.45, ease: 'none' })
      .to(down, { opacity: 0, duration: 0.12 })
  }
  if (left) {
    flow
      .fromTo(left, { left: '22%', opacity: 0 }, { left: '10%', opacity: 1, duration: 0.4, ease: 'none' }, '-=0.05')
      .to(left, { opacity: 0, duration: 0.12 })
  }
  if (right) {
    flow
      .fromTo(right, { right: '22%', opacity: 0 }, { right: '10%', opacity: 1, duration: 0.4, ease: 'none' }, '-=0.4')
      .to(right, { opacity: 0, duration: 0.12 })
  }

  if (tags.length) {
    let hotIndex = 0
    gsap.timeline({ repeat: -1 })
      .call(() => {
        tags.forEach((tag, i) => tag.classList.toggle('is-hot', i === hotIndex))
        hotIndex = (hotIndex + 1) % tags.length
      })
      .to({}, { duration: 0.75 })
  }

  if (badge) {
    gsap.to(badge, {
      boxShadow: '0 0 18px rgb(30 144 255 / 0.22)',
      borderColor: 'rgb(30 144 255 / 0.65)',
      duration: 1.3,
      repeat: -1,
      yoyo: true,
      ease: 'sine.inOut',
    })
  }
}

function startAuditDiagramLoop(diagram: Element) {
  const scan = diagram.querySelector('.audit-scan')
  const line = diagram.querySelector('.audit-line')
  const entries = diagram.querySelectorAll<HTMLElement>('.audit-entry')

  if (scan && line) {
    const lineEl = line as HTMLElement
    const travel = Math.max(lineEl.offsetHeight - 8, 96)
    gsap.timeline({ repeat: -1 })
      .set(scan, { top: 12, opacity: 0, scale: 0.55 })
      .to(scan, { top: 12 + travel * 0.45, opacity: 1, scale: 1, duration: 1, ease: 'power1.inOut' })
      .to(scan, { top: 12 + travel, opacity: 0.35, scale: 0.75, duration: 1, ease: 'power1.inOut' })
      .to({}, { duration: 0.35 })
  }

  if (entries.length) {
    let activeIndex = 0
    gsap.timeline({ repeat: -1, repeatDelay: 0.25 })
      .call(() => {
        entries.forEach((entry, index) => {
          const isActive = index === activeIndex
          entry.classList.toggle('active', isActive)
          entry.classList.toggle('ghost', index === 2 && !isActive)
          gsap.set(entry, { opacity: isActive ? 1 : index === 2 ? 0.42 : 0.62 })
        })
        activeIndex = (activeIndex + 1) % entries.length
      })
      .to({}, { duration: 1.65 })
  }
}

function startProcessVisualLoop(visual: Element) {
  if (visual.classList.contains('process-live')) return
  visual.classList.add('process-live')

  if (visual.classList.contains('process-visual-create')) {
    startCreateProcessLoop(visual)
  } else if (visual.classList.contains('process-visual-sync')) {
    startSyncProcessLoop(visual)
  } else if (visual.classList.contains('process-visual-deploy')) {
    startDeployProcessLoop(visual)
  }
}

function startCreateProcessLoop(visual: Element) {
  const back = visual.querySelector('.stack-card.back')
  const front = visual.querySelector('.stack-card.front')
  const lines = visual.querySelectorAll('.stack-card.front i, .stack-card.front b, .stack-card.front em')
  const avatar = visual.querySelector('.mini-avatar')

  if (back) {
    gsap.to(back, { rotation: -8, y: 10, duration: 2.2, repeat: -1, yoyo: true, ease: 'sine.inOut' })
  }
  if (front) {
    gsap.to(front, { y: -5, rotation: 3, duration: 1.9, repeat: -1, yoyo: true, ease: 'sine.inOut' })
  }
  if (avatar) {
    gsap.to(avatar, { scale: 1.1, duration: 1.3, repeat: -1, yoyo: true, ease: 'sine.inOut' })
  }

  if (lines.length) {
    gsap.timeline({ repeat: -1, repeatDelay: 1 })
      .set(lines, { scaleX: 0 })
      .to(lines, { scaleX: 1, duration: 0.35, stagger: 0.22, ease: 'power2.out' })
      .to({}, { duration: 0.9 })
  }
}

function startSyncProcessLoop(visual: Element) {
  const packets = visual.querySelectorAll('.sync-packet')
  const lockRing = visual.querySelector('.lock-node i')
  const dbNode = visual.querySelector('.mini-node.db')
  const cloudNode = visual.querySelector('.mini-node.cloud')

  packets.forEach((packet, index) => {
    gsap.timeline({ repeat: -1, repeatDelay: 0.35, delay: index * 0.85 })
      .set(packet, { left: '0%', opacity: 0 })
      .call(() => {
        if (index === 0) dbNode?.classList.add('is-active')
        else cloudNode?.classList.remove('is-active')
      })
      .to(packet, { left: '92%', opacity: 1, duration: 0.65, ease: 'none' })
      .call(() => {
        if (index === 0) {
          dbNode?.classList.remove('is-active')
          gsap.fromTo(lockRing, { scale: 0.85, opacity: 0.15 }, { scale: 1.15, opacity: 0.45, duration: 0.35, yoyo: true, repeat: 1 })
        } else {
          cloudNode?.classList.add('is-active')
        }
      })
      .to(packet, { opacity: 0, duration: 0.12 })
  })

  if (lockRing) {
    gsap.to(lockRing, { scale: 1.18, opacity: 0.35, duration: 1.4, repeat: -1, yoyo: true, ease: 'sine.inOut' })
  }
}

function startDeployProcessLoop(visual: Element) {
  const lights = visual.querySelectorAll('.deploy-light')
  const code = visual.querySelector<HTMLElement>('.deploy-code')
  const window = visual.querySelector('.deploy-window')

  if (lights.length >= 2) {
    gsap.timeline({ repeat: -1, repeatDelay: 0.4 })
      .to(lights[0], { opacity: 1, scale: 1.15, duration: 0.35 })
      .to(lights[0], { opacity: 0.55, scale: 1, duration: 0.35 })
      .to(lights[1], { opacity: 1, scale: 1.15, duration: 0.35 })
      .to(lights[1], { opacity: 0.35, scale: 1, duration: 0.35 })
  }

  if (code) {
    gsap.timeline({ repeat: -1, repeatDelay: 1.1 })
      .set(code, { width: 0 })
      .to(code, { width: '12ch', duration: 1.1, ease: 'steps(12)' })
      .to({}, { duration: 1.2 })
  }

  if (window) {
    gsap.to(window, {
      borderColor: 'rgb(30 144 255 / 0.52)',
      boxShadow: '0 12px 32px rgb(0 0 0 / 0.35), 0 0 18px rgb(30 144 255 / 0.18)',
      duration: 1.4,
      repeat: -1,
      yoyo: true,
      ease: 'sine.inOut',
    })
  }
}

function initProcessCards(root: ParentNode) {
  root.querySelectorAll<HTMLElement>('.process-card').forEach((card, index) => {
    const fromX = index % 2 === 0 ? -48 : 48

    gsap.fromTo(
      card,
      { autoAlpha: 0, x: fromX, y: 32, filter: 'blur(6px)' },
      {
        autoAlpha: 1,
        x: 0,
        y: 0,
        filter: 'blur(0px)',
        duration: 1,
        ease: EASE.outExpo,
        clearProps: 'filter',
        scrollTrigger: { trigger: card, start: SCROLL_START, once: true },
      },
    )

    const visual = card.querySelector('.process-visual')
    if (visual) {
      gsap.fromTo(
        visual,
        { autoAlpha: 0, scale: 0.88, y: 14 },
        {
          autoAlpha: 1,
          scale: 1,
          y: 0,
          duration: 0.85,
          delay: 0.25,
          ease: EASE.springSoft,
          scrollTrigger: { trigger: card, start: SCROLL_START, once: true },
          onComplete: () => {
            gsap.delayedCall(0.5 + index * 0.1, () => startProcessVisualLoop(visual))
          },
        },
      )
    }
  })
}

function initFaqItems(root: ParentNode) {
  root.querySelectorAll<HTMLElement>('.faq-item').forEach((el, index) => {
    gsap.fromTo(
      el,
      { autoAlpha: 0, x: 36, filter: 'blur(4px)' },
      {
        autoAlpha: 1,
        x: 0,
        filter: 'blur(0px)',
        duration: 0.75,
        delay: index * 0.06,
        ease: EASE.out,
        clearProps: 'filter',
        scrollTrigger: { trigger: el, start: SCROLL_START, once: true },
      },
    )
  })
}

function startTrustPanelLoop(panel: Element) {
  if (panel.classList.contains('trust-live')) return
  panel.classList.add('trust-live')

  const beam = panel.querySelector('.trust-scan-beam')
  const screen = panel.querySelector('.trust-screen')
  const rows = panel.querySelectorAll<HTMLElement>('.trust-row')
  const metrics = panel.querySelectorAll('.trust-metric')

  if (beam && screen) {
    const screenEl = screen as HTMLElement
    gsap.timeline({ repeat: -1, repeatDelay: 0.5 })
      .set(beam, { top: 10, opacity: 0 })
      .to(beam, { top: Math.max(screenEl.offsetHeight - 14, 40), opacity: 1, duration: 2.1, ease: 'power1.inOut' })
      .to(beam, { opacity: 0, duration: 0.25 })
  }

  if (rows.length) {
    let hotIndex = 0
    gsap.timeline({ repeat: -1, repeatDelay: 0.35 })
      .call(() => {
        rows.forEach((row, index) => row.classList.toggle('trust-row--hot', index === hotIndex))
        hotIndex = (hotIndex + 1) % rows.length
      })
      .to({}, { duration: 1.05 })
  }

  metrics.forEach((metric, index) => {
    gsap.to(metric, {
      scale: 1.05,
      duration: 0.45,
      repeat: -1,
      yoyo: true,
      repeatDelay: 2.2,
      delay: index * 0.55,
      ease: 'sine.inOut',
      transformOrigin: 'right center',
    })
  })
}

function initMissionVisual(root: ParentNode) {
  const visual = root.querySelector('[data-reveal="mission"]')
  if (!visual) return

  const panel = visual.querySelector('.trust-panel')

  const tl = gsap.timeline({
    scrollTrigger: { trigger: visual, start: SCROLL_START, once: true },
    defaults: { ease: EASE.out },
    onComplete: () => {
      if (panel) startTrustPanelLoop(panel)
    },
  })

  tl.fromTo(
    panel,
    { autoAlpha: 0, y: 48, scale: 0.92, rotateY: -8, transformPerspective: 1000 },
    { autoAlpha: 1, y: 0, scale: 1, rotateY: 0, duration: 1.1 },
  )
    .fromTo(
      visual.querySelectorAll('.trust-panel-top, .trust-screen > *, .trust-panel small'),
      { autoAlpha: 0, y: 18 },
      { autoAlpha: 1, y: 0, duration: 0.6, stagger: 0.08 },
      '-=0.55',
    )
    .fromTo(
      visual.querySelector('blockquote'),
      { autoAlpha: 0, x: -24, filter: 'blur(4px)' },
      { autoAlpha: 1, x: 0, filter: 'blur(0px)', duration: 0.85, clearProps: 'filter' },
      '-=0.35',
    )
}

function initFinalCta(root: ParentNode) {
  const section = root.querySelector('.section-final-cta')
  if (!section) return

  const h2 = section.querySelector('.final-cta-title')
  const p = section.querySelector('.final-cta-desc')
  const cta = section.querySelector('.hero-cta-stack')

  gsap.set([h2, p, cta].filter(Boolean), { autoAlpha: 0 })

  const tl = gsap.timeline({
    scrollTrigger: {
      trigger: section,
      start: SCROLL_START,
      once: true,
    },
    defaults: { ease: EASE.out },
  })

  if (h2) {
    tl.fromTo(
      h2,
      { autoAlpha: 0, y: 56, scale: 0.94, filter: 'blur(6px)' },
      { autoAlpha: 1, y: 0, scale: 1, filter: 'blur(0px)', duration: 1.05, ease: EASE.outExpo, clearProps: 'filter' },
    )
  }
  if (p) {
    tl.fromTo(
      p,
      { autoAlpha: 0, y: 28 },
      { autoAlpha: 1, y: 0, duration: 0.85 },
      '-=0.88',
    )
  }
  if (cta) {
    tl.fromTo(
      cta,
      { autoAlpha: 0, y: 24, scale: 0.92 },
      { autoAlpha: 1, y: 0, scale: 1, duration: 0.85, ease: EASE.spring },
      '-=0.65',
    )
  }
}

function initTerminalSequence(root: ParentNode) {
  const visual = root.querySelector('.cli-visual')
  if (!visual) return

  visual.classList.add('terminal-gsap')

  const terminalWindow = visual.querySelector('.terminal-window')
  const primaryType = visual.querySelector<HTMLElement>('.terminal-command-primary .terminal-type')
  const secondaryType = visual.querySelector<HTMLElement>('.terminal-command-secondary .terminal-type')
  const events = visual.querySelectorAll('.terminal-event')
  const ready = visual.querySelector('.terminal-ready')
  const cursor = visual.querySelector('.terminal-cursor')
  const cursorBar = visual.querySelector('.terminal-cursor i')
  const consoleDot = visual.querySelector('.console-pill i')

  const tl = gsap.timeline({ paused: true, defaults: { ease: EASE.out } })

  if (terminalWindow) {
    gsap.set(terminalWindow, { autoAlpha: 0, y: 40, scale: 0.94, filter: 'blur(8px)' })
    tl.to(terminalWindow, { autoAlpha: 1, y: 0, scale: 1, filter: 'blur(0px)', duration: 0.85, ease: EASE.outExpo, clearProps: 'filter' }, 0)
  }

  if (primaryType) {
    gsap.set(primaryType, { width: 0 })
    tl.to(primaryType, { width: '20ch', duration: 2.2, ease: 'steps(20)' }, 0.55)
  }

  if (events.length) {
    gsap.set(events, { autoAlpha: 0, x: -12 })
    tl.to(events, { autoAlpha: 1, x: 0, duration: 0.45, stagger: 0.55, ease: EASE.springSoft }, 1.15)
  }

  if (secondaryType) {
    gsap.set(secondaryType, { width: 0 })
    tl.to(secondaryType, { width: '20ch', duration: 1.8, ease: 'steps(18)' }, 2.85)
  }

  if (ready) {
    gsap.set(ready, { autoAlpha: 0, scale: 0.92 })
    tl.to(ready, { autoAlpha: 1, scale: 1, duration: 0.45, ease: EASE.springSoft }, 4.1)
  }

  if (cursor) {
    gsap.set(cursor, { autoAlpha: 0 })
    tl.to(cursor, { autoAlpha: 1, duration: 0.25 }, 4.65)
  }

  ScrollTrigger.create({
    trigger: visual,
    start: SCROLL_START,
    once: true,
    onEnter: () => {
      tl.play()
      if (cursorBar) {
        gsap.to(cursorBar, { autoAlpha: 0.2, duration: 0.55, repeat: -1, yoyo: true, ease: 'steps(2)' })
      }
      if (consoleDot) {
        gsap.to(consoleDot, { opacity: 0.35, duration: 1.1, repeat: -1, yoyo: true, ease: 'sine.inOut' })
      }
    },
  })
}

function initTicker(root: ParentNode) {
  const track = root.querySelector<HTMLElement>('.feature-ticker__track')
  if (!track) return

  track.classList.add('ticker-gsap')

  let scrollTween: gsap.core.Tween | null = null

  requestAnimationFrame(() => {
    const half = track.scrollWidth / 2
    if (half <= 0) return

    scrollTween = gsap.to(track, {
      x: -half,
      duration: 38,
      ease: 'none',
      repeat: -1,
    })
  })

  const ticker = root.querySelector('.feature-ticker')
  if (ticker) {
    ticker.addEventListener('mouseenter', () => {
      if (scrollTween) gsap.to(scrollTween, { timeScale: 0.35, duration: 0.4 })
    })
    ticker.addEventListener('mouseleave', () => {
      if (scrollTween) gsap.to(scrollTween, { timeScale: 1, duration: 0.4 })
    })
  }
}

function initCliSection(root: ParentNode) {
  const section = root.querySelector('.section-cli')
  if (!section) return

  gsap.fromTo(
    section.querySelector('.feature-badge'),
    { autoAlpha: 0, x: -20, scale: 0.9 },
    {
      autoAlpha: 1,
      x: 0,
      scale: 1,
      duration: 0.75,
      ease: EASE.springSoft,
      scrollTrigger: { trigger: section, start: SCROLL_START, once: true },
    },
  )
}

export function initHomeGsap(root: HTMLElement | null): () => void {
  if (!root || typeof window === 'undefined') return () => {}

  if (prefersReducedMotion()) {
    revealInstant(root)
    playHeroTailEntrance()
    return () => {}
  }

  root.classList.add('is-gsap')

  gsap.set(root.querySelectorAll('.lm-anim, .lm-reveal, .client-strip__item, .security-card, .process-card, .faq-item'), {
    autoAlpha: 0,
  })
  gsap.set(root.querySelector('.section-hero .hero-cta-stack'), { autoAlpha: 0 })
  gsap.set(root.querySelector('.section-hero .client-strip'), { autoAlpha: 0 })
  gsap.set(root.querySelectorAll('.hero-title__line'), { autoAlpha: 0, filter: 'blur(10px)' })
  gsap.set(root.querySelector('.hero-title'), { autoAlpha: 1 })
  gsap.set(root.querySelectorAll('[data-reveal="mission"] .trust-panel, [data-reveal="mission"] blockquote'), { autoAlpha: 0 })
  gsap.set(root.querySelectorAll('.section-final-cta .final-cta-title, .section-final-cta .final-cta-desc, .section-final-cta .hero-cta-stack'), { autoAlpha: 0 })

  let cleanupHeroEntrance: (() => void) | undefined

  const ctx = gsap.context(() => {
    cleanupHeroEntrance = initHeroEntrance()
    initHeroParallax()
    initScrollReveals(root)
    initSecurityCards(root)
    initProcessCards(root)
    initFaqItems(root)
    initMissionVisual(root)
    initFinalCta(root)
    initTerminalSequence(root)
    initCliSection(root)
    initTicker(root)
  }, root)

  ScrollTrigger.refresh()
  refreshTriggersLater()

  let resizeTimer = 0
  const onResize = () => {
    window.clearTimeout(resizeTimer)
    resizeTimer = window.setTimeout(() => ScrollTrigger.refresh(), 150)
  }
  window.addEventListener('resize', onResize)

  return () => {
    window.removeEventListener('resize', onResize)
    window.clearTimeout(resizeTimer)
    cleanupHeroEntrance?.()
    onHeroTypewriterComplete = undefined
    heroTailPlayed = false
    ctx.revert()
    root.classList.remove('is-gsap')
    root.querySelector('.cli-visual')?.classList.remove('terminal-gsap')
    root.querySelector('.feature-ticker__track')?.classList.remove('ticker-gsap')
  }
}
