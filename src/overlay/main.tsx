import { getCurrentWindow } from '@tauri-apps/api/window'
import { StrictMode, useState } from 'react'
import { createRoot } from 'react-dom/client'
import '@/shared/theme.css'
import { syncTrackingFromPrefs } from '@/shared/analytics'
import { useI18n } from '@/shared/i18n'
import { EVENT, overlayConfigGet, sessionStatus } from '@/shared/ipc'
import { initLocale } from '@/shared/locale'
import { type OverlayConfig, OverlayMode, TaskStatus } from '@/shared/types'
import { useBroadcastSnapshot } from '@/shared/useBroadcastSnapshot'
import { useTranscriptStream } from '@/shared/useTranscriptStream'
import { FloralBorder, useEggBloom } from './FloralBorder'
import { StreamView } from './StreamView'

const DEFAULT_CONFIG: OverlayConfig = {
  enable: true,
  mode: OverlayMode.Edit,
  alwaysOnTop: true,
  opacity: 60,
  fontSize: 22,
  fontColor: '#ffffff',
  bgColor: '#101018',
  maxLines: 6,
  showSpeaker: false,
  glow: false,
  glowSpeed: 0,
  glowWidth: 2,
}

void initLocale()
void syncTrackingFromPrefs()

function useCapturing(): boolean {
  const [capturing, setCapturing] = useState(false)

  useBroadcastSnapshot<TaskStatus>(
    EVENT.taskState,
    () => sessionStatus().then((info) => info.status),
    (status) => setCapturing(status === TaskStatus.Capturing),
  )

  return capturing
}

function OverlayApp() {
  const { segments } = useTranscriptStream()
  const capturing = useCapturing()
  const [config, setConfig] = useState<OverlayConfig>(DEFAULT_CONFIG)
  const { bloom, finish } = useEggBloom()

  useBroadcastSnapshot<OverlayConfig>(EVENT.overlayState, overlayConfigGet, setConfig)

  const panelStyle = bloom
    ? { left: bloom.margin, top: bloom.margin, width: bloom.width, height: bloom.height }
    : { inset: 0 }

  return (
    <div className="fixed inset-0">
      <div className="absolute" style={panelStyle}>
        <StreamView
          segments={segments}
          fontSize={config.fontSize}
          fontColor={config.fontColor}
          opacity={config.opacity}
          bgColor={config.bgColor}
          showSpeaker={config.showSpeaker}
          glow={config.glow && !bloom}
          glowSpeed={config.glowSpeed}
          glowWidth={config.glowWidth}
          streaming={capturing}
        />
      </div>
      {bloom && <FloralBorder bloom={bloom} bgColor={config.bgColor} onDone={() => finish(bloom.id)} />}
      {config.mode === OverlayMode.Edit && !bloom && <EditChrome />}
    </div>
  )
}

function EditChrome() {
  const { t } = useI18n()
  const win = getCurrentWindow()

  const drag = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    win.startDragging().catch((err) => console.error('failed to drag overlay window', err))
  }

  const resize = (e: React.MouseEvent) => {
    if (e.button !== 0) return
    e.preventDefault()
    const direction = document.documentElement.dir === 'rtl' ? 'SouthWest' : 'SouthEast'
    win.startResizeDragging(direction).catch((err) => console.error('failed to resize overlay window', err))
  }

  return (
    <>
      <div className="pointer-events-none absolute inset-0 rounded-[var(--radius-panel)] border border-[var(--color-accent)] border-dashed opacity-70" />

      <button
        type="button"
        aria-label={t('overlayWindow.move')}
        onMouseDown={drag}
        className="absolute inset-x-0 top-0 z-10 flex h-4 cursor-move items-center justify-center border-0 bg-transparent p-0"
      >
        <span className="h-1 w-10 rounded-full bg-[var(--color-accent)] opacity-60" />
      </button>

      <button
        type="button"
        aria-label={t('overlayWindow.resize')}
        onMouseDown={resize}
        className="absolute end-0 bottom-0 z-10 size-5 cursor-nwse-resize border-0 bg-transparent p-0"
      >
        <span className="absolute end-1 bottom-1 h-2.5 w-2.5 border-[var(--color-accent)] border-e-2 border-b-2 opacity-70" />
      </button>
    </>
  )
}

const root = document.getElementById('overlay-root')
if (!root) throw new Error('#overlay-root 未找到')

createRoot(root).render(
  <StrictMode>
    <OverlayApp />
  </StrictMode>,
)
