import { type CSSProperties, useCallback, useEffect, useRef, useState } from 'react'
import { GLOW_PALETTE } from '@/shared/glow'
import { useI18n } from '@/shared/i18n'
import { cn } from './cn'
import { Icon } from './Icon'
import { Spinner } from './Spinner'

interface Props {
  capturing: boolean
  pending: boolean
  activeDevice: string | null
  recording: boolean
  onToggle: () => void
  onRecordToggle: () => void
}

const GLIDE = 9
const WHEEL_GLIDE = 2.4
const MASK_OFFSET = 102
const WHEEL_OFFSET = 130
const MASK_START = 102
const WHEEL_START = 130

const BLUR: CSSProperties = {
  position: 'absolute',
  inset: -12,
  filter: 'blur(2px)',
  transform: 'translateZ(0)',
  backfaceVisibility: 'hidden',
  pointerEvents: 'none',
}

const CLIP: CSSProperties = {
  position: 'absolute',
  inset: 10,
  borderRadius: '999px',
  overflow: 'hidden',
  transform: 'translateZ(0)',
  backfaceVisibility: 'hidden',
}

const WEDGE: CSSProperties = {
  position: 'absolute',
  inset: 0,
  borderRadius: 'inherit',
  scale: '4 1.2',
}

const WHEEL: CSSProperties = {
  position: 'absolute',
  inset: 0,
  top: '50%',
  translate: '0 -50%',
  width: '100%',
  aspectRatio: '1 / 1',
  borderRadius: '50%',
  rotate: `var(--glow-spin, ${WHEEL_START}deg)`,
  background: `conic-gradient(${GLOW_PALETTE})`,
}

const WEDGE_SOFT: CSSProperties = {
  ...WEDGE,
  maskImage: `conic-gradient(from var(--glow-angle, ${MASK_START}deg), transparent 0 55%, #000 70% 75%, transparent 89%)`,
  WebkitMaskImage: `conic-gradient(from var(--glow-angle, ${MASK_START}deg), transparent 0 55%, #000 70% 75%, transparent 89%)`,
}

const WEDGE_SHARP: CSSProperties = {
  ...WEDGE,
  maskImage: `conic-gradient(from var(--glow-angle, ${MASK_START}deg), transparent 0 62%, #000 82%, transparent 89%)`,
  WebkitMaskImage: `conic-gradient(from var(--glow-angle, ${MASK_START}deg), transparent 0 62%, #000 82%, transparent 89%)`,
}

function useGlowFollow() {
  const ref = useRef<HTMLDivElement>(null)
  const s = useRef({ a: MASK_START, r: WHEEL_START, target: MASK_START, raf: 0, last: 0 })

  const glide = useCallback((now: number) => {
    const el = ref.current
    if (!el) return
    const st = s.current
    const dt = st.last ? Math.min(0.05, (now - st.last) / 1000) : 1 / 60
    st.last = now

    let da = st.target - st.a
    da -= Math.round(da / 360) * 360
    st.a += da * (1 - Math.exp(-dt * GLIDE))

    let dr = st.target - MASK_OFFSET + WHEEL_OFFSET - st.r
    dr -= Math.round(dr / 360) * 360
    st.r += dr * (1 - Math.exp(-dt * WHEEL_GLIDE))

    el.style.setProperty('--glow-angle', `${st.a.toFixed(2)}deg`)
    el.style.setProperty('--glow-spin', `${st.r.toFixed(2)}deg`)

    st.raf = Math.abs(da) > 0.2 || Math.abs(dr) > 0.2 ? requestAnimationFrame(glide) : 0
    if (!st.raf) st.last = 0
  }, [])

  const onPointerMove = useCallback(
    (e: React.PointerEvent<HTMLDivElement>) => {
      const el = ref.current
      if (!el) return
      const st = s.current
      const r = el.getBoundingClientRect()
      const spot = (Math.atan2(e.clientY - r.top - r.height / 2, e.clientX - r.left - r.width / 2) * 180) / Math.PI + 90
      st.target = spot + MASK_OFFSET
      if (!st.raf) st.raf = requestAnimationFrame(glide)
    },
    [glide],
  )

  useEffect(() => () => cancelAnimationFrame(s.current.raf), [])

  return { ref, onPointerMove }
}

function formatElapsed(ms: number): string {
  const total = Math.floor(ms / 1000)
  const seconds = String(total % 60).padStart(2, '0')
  const minutes = String(Math.floor(total / 60) % 60).padStart(2, '0')
  const hours = Math.floor(total / 3600)
  return hours > 0 ? `${hours}:${minutes}:${seconds}` : `${minutes}:${seconds}`
}

function useElapsed(capturing: boolean): number {
  const [elapsed, setElapsed] = useState(0)

  useEffect(() => {
    if (!capturing) {
      setElapsed(0)
      return
    }
    const startedAt = Date.now()
    const id = window.setInterval(() => setElapsed(Date.now() - startedAt), 1000)
    return () => window.clearInterval(id)
  }, [capturing])

  return elapsed
}

export function PrimaryAction({ capturing, pending, activeDevice, recording, onToggle, onRecordToggle }: Props) {
  const { t } = useI18n()
  const { ref, onPointerMove } = useGlowFollow()
  const elapsed = useElapsed(capturing)
  const [menuOpen, setMenuOpen] = useState(false)
  const menuRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    if (capturing || pending) setMenuOpen(false)
  }, [capturing, pending])

  useEffect(() => {
    if (!menuOpen) return
    const onPointerDown = (event: PointerEvent) => {
      if (menuRef.current && !menuRef.current.contains(event.target as Node)) setMenuOpen(false)
    }
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') setMenuOpen(false)
    }
    window.addEventListener('pointerdown', onPointerDown)
    window.addEventListener('keydown', onKeyDown)
    return () => {
      window.removeEventListener('pointerdown', onPointerDown)
      window.removeEventListener('keydown', onKeyDown)
    }
  }, [menuOpen])

  const state = pending
    ? { label: capturing ? t('action.stopping') : t('action.starting'), dot: 'bg-[var(--color-warn)] animate-pulse' }
    : capturing
      ? { label: activeDevice ?? t('action.capturing'), dot: 'bg-[var(--color-danger)] animate-pulse' }
      : { label: t('action.ready'), dot: 'bg-[var(--color-success)]' }

  return (
    <div className="space-y-2">
      <div ref={menuRef} className="relative">
        <div
          ref={ref}
          onPointerMove={onPointerMove}
          className={cn(
            'group relative flex w-full items-stretch rounded-full transition',
            'duration-300 ease-[cubic-bezier(0.34,1.56,0.64,1)]',
            'motion-reduce:transition-none',
            !capturing && 'hover:-translate-y-[0.5px] hover:scale-[1.01] hover:shadow-[0_4px_12px_rgb(0_0_0/0.22)]',
            !capturing &&
              'motion-reduce:hover:translate-y-0 motion-reduce:hover:scale-100 motion-reduce:hover:shadow-none',
            pending && 'opacity-50',
            'text-[var(--color-accent-ink)]',
          )}
        >
          {!capturing && (
            <span
              aria-hidden="true"
              className="pointer-events-none absolute inset-0 rounded-[inherit] opacity-40 transition-opacity duration-300 group-hover:opacity-100"
            >
              <span style={BLUR}>
                <span style={CLIP}>
                  <span style={WEDGE_SOFT}>
                    <span style={WHEEL} />
                  </span>
                </span>
              </span>
              <span style={BLUR}>
                <span style={CLIP}>
                  <span style={WEDGE_SHARP}>
                    <span style={WHEEL} />
                  </span>
                </span>
              </span>
            </span>
          )}
          <span
            aria-hidden="true"
            className={cn(
              'absolute inset-0 rounded-[inherit]',
              capturing ? 'bg-[var(--color-danger)]' : 'bg-[var(--color-success)]',
            )}
          >
            <span className="absolute inset-0 rounded-[inherit] bg-[linear-gradient(to_bottom,rgba(255,255,255,0.18),rgba(255,255,255,0.04)_42%,rgba(0,0,0,0.08))] opacity-0 transition-opacity duration-200 group-hover:opacity-100" />
          </span>
          <button
            type="button"
            onClick={onToggle}
            disabled={pending}
            className="relative flex min-w-0 flex-1 items-center justify-center rounded-s-full px-3 py-2 font-medium text-sm disabled:cursor-not-allowed"
          >
            <span className="relative flex items-center justify-center gap-1.5">
              {pending ? <Spinner size={14} /> : <Icon name={capturing ? 'stop' : 'play'} size={14} />}
              {pending ? state.label : capturing ? t('action.stop') : t('action.start')}
            </span>
          </button>
          {!capturing && (
            <>
              <span aria-hidden="true" className="relative my-2 w-px shrink-0 bg-white/25" />
              <button
                type="button"
                aria-label={t('action.moreStartOptions')}
                aria-haspopup="menu"
                aria-expanded={menuOpen}
                disabled={pending}
                onClick={() => setMenuOpen((open) => !open)}
                className="relative flex w-8 shrink-0 items-center justify-center rounded-e-full px-1 transition hover:bg-black/10 disabled:cursor-not-allowed"
              >
                <Icon name="chevronDown" size={13} strokeWidth={2.25} />
              </button>
            </>
          )}
        </div>
        {menuOpen && !capturing && (
          <div
            role="menu"
            className="absolute end-0 top-full z-50 mt-1 w-32 rounded-[var(--radius-panel)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-1 shadow-[0_12px_32px_rgb(0_0_0/0.25)]"
          >
            <button
              role="menuitem"
              type="button"
              onClick={() => {
                setMenuOpen(false)
                onToggle()
              }}
              className="flex w-full items-center justify-between gap-2 rounded px-2 py-1.5 text-start font-medium text-[var(--color-ink-0)] text-xs transition hover:bg-[var(--color-surface-2)]"
            >
              <span>{t('action.startPlain')}</span>
              <Icon name="check" size={12} strokeWidth={2.25} />
            </button>
            <button
              role="menuitem"
              type="button"
              onClick={() => {
                setMenuOpen(false)
                onRecordToggle()
              }}
              className="block w-full rounded px-2 py-1.5 text-start font-medium text-[var(--color-ink-0)] text-xs transition hover:bg-[var(--color-surface-2)]"
            >
              {t('action.startMeeting')}
            </button>
          </div>
        )}
      </div>

      <p className="flex items-center gap-1.5 px-0.5 text-[var(--color-ink-2)] text-[0.7rem]">
        <span aria-hidden="true" className={cn('inline-block size-1.5 shrink-0 rounded-full', state.dot)} />
        {capturing ? (
          <>
            <span className="shrink-0 tabular-nums">{formatElapsed(elapsed)}</span>
            <span aria-hidden="true" className="shrink-0 opacity-60">
              ·
            </span>
            <span className="truncate">
              {state.label}
              {recording ? ` · ${t('action.recording')}` : ''}
            </span>
          </>
        ) : (
          <span className="truncate">{state.label}</span>
        )}
      </p>
    </div>
  )
}
