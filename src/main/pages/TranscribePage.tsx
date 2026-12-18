import { save } from '@tauri-apps/plugin-dialog'
import { useEffect, useState } from 'react'
import { useStore } from '@/main/store'
import { useI18n } from '@/shared/i18n'
import { formatCmdError, revealPath, transcriptExport } from '@/shared/ipc'
import { TaskStatus } from '@/shared/types'
import { useTranscriptStream } from '@/shared/useTranscriptStream'
import { Alert } from '@/ui/Alert'
import { Button } from '@/ui/Button'
import { Page } from '@/ui/Page'
import { Segmented, type SegmentedOption } from '@/ui/Segmented'
import { SegmentList } from '@/ui/SegmentList'
import { HistoryView } from './HistoryPage'

function exportStamp(d = new Date()): string {
  const p = (n: number) => String(n).padStart(2, '0')
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())} ${p(d.getHours())}:${p(d.getMinutes())}`
}

type TranscriptView = 'live' | 'history'

export function TranscribePage() {
  const { segments, clear } = useTranscriptStream()
  const { status, clearAll, savedPath, setSavedPath, setError } = useStore()
  const { t } = useI18n()
  const [view, setView] = useState<TranscriptView>('live')
  const capturing = status === TaskStatus.Capturing
  const canExport = segments.some((s) => s.state !== 'partial')

  useEffect(() => {
    if (capturing) setView('live')
  }, [capturing])

  const viewOptions: SegmentedOption<TranscriptView>[] = [
    { value: 'live', label: t('transcribe.tabLive'), icon: 'waveform' },
    { value: 'history', label: t('transcribe.tabHistory'), icon: 'folder' },
  ]

  async function handleClear() {
    await clearAll()
    clear()
  }

  async function handleExport() {
    try {
      const stamp = exportStamp()
      const path = await save({
        defaultPath: t('transcribe.exportFileName', { stamp: stamp.replace(/:/g, '-') }),
        filters: [{ name: 'Markdown', extensions: ['md'] }],
      })
      if (!path) return
      const { path: saved } = await transcriptExport(stamp, path)
      await revealPath(saved)
    } catch (e) {
      setError(formatCmdError(e))
    }
  }

  return (
    <Page
      title={t('transcribe.title')}
      fluid
      actions={<Segmented label={t('transcribe.viewSwitch')} value={view} options={viewOptions} onChange={setView} />}
    >
      {view === 'history' ? (
        <HistoryView />
      ) : (
        <>
          <div className="flex items-center gap-2">
            <Button onClick={handleClear} disabled={capturing || segments.length === 0} size="sm">
              {t('common.clear')}
            </Button>
            <Button icon="download" size="sm" disabled={!canExport} onClick={() => void handleExport()}>
              {t('common.export')}
            </Button>
            <span className="ms-auto font-mono text-[var(--color-ink-2)] text-[0.7rem]">
              {t('common.segmentCount', { count: segments.length })}
            </span>
          </div>

          {savedPath && (
            <Alert
              tone="info"
              title={t('transcribe.savedTo')}
              onDismiss={() => setSavedPath(null)}
              actions={
                <Button
                  icon="external"
                  size="sm"
                  onClick={() => void revealPath(savedPath).catch((e) => setError(formatCmdError(e)))}
                >
                  {t('transcribe.openLocation')}
                </Button>
              }
            >
              <p className="break-all font-mono">{savedPath}</p>
            </Alert>
          )}

          <div className="max-h-[62vh] overflow-y-auto rounded-[var(--radius-panel)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)] p-4">
            {segments.length === 0 ? (
              <p className="py-8 text-center text-[var(--color-ink-2)] text-sm">
                {capturing ? t('transcribe.emptyCapturing') : t('transcribe.emptyIdle')}
              </p>
            ) : (
              <SegmentList segments={segments} />
            )}
          </div>

          {!capturing && segments.length > 0 && (
            <p className="text-[var(--color-ink-2)] text-[0.7rem]">{t('transcribe.keepHint')}</p>
          )}
        </>
      )}
    </Page>
  )
}
