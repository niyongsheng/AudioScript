import { useI18n } from '@/shared/i18n'
import { openUrl } from '@/shared/ipc'
import { DOWNLOAD_URL } from '@/shared/links'
import { TaskStatus } from '@/shared/types'
import { Button } from '@/ui/Button'
import { Icon } from '@/ui/Icon'
import { ProgressBar } from '@/ui/ProgressBar'
import { Spinner } from '@/ui/Spinner'
import { useStore } from './store'

interface Props {
  hidden: boolean
}

const CARD =
  'space-y-2 rounded-[var(--radius-card)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-2.5'

export function UpdateNotice({ hidden }: Props) {
  const { t } = useI18n()
  const {
    status,
    updateInfo,
    updatePhase,
    updateProgress,
    updateError,
    installedVersion,
    checkUpdate,
    installUpdate,
    restartApp,
  } = useStore()
  const version = updateInfo?.version
  if (hidden || !updateInfo?.available || !version) return null

  const capturing = status === TaskStatus.Capturing
  const percent =
    updateProgress?.total != null
      ? Math.min(100, Math.floor((updateProgress.downloaded / updateProgress.total) * 100))
      : null

  if (updatePhase === 'checking') {
    return (
      <div className={CARD}>
        <div className="flex items-center gap-2 text-[0.7rem] text-[var(--color-ink-1)]">
          <Spinner size={12} className="shrink-0" />
          <span className="min-w-0 truncate">{t('about.updateChecking')}</span>
        </div>
      </div>
    )
  }

  if (updatePhase === 'downloading') {
    return (
      <div className={CARD}>
        <div className="flex items-center gap-2 text-[0.7rem] text-[var(--color-ink-1)]">
          <Icon name="download" size={13} className="shrink-0 text-[var(--color-accent)]" />
          <span className="min-w-0 truncate">{t('about.downloading')}</span>
          {percent != null && (
            <span className="ms-auto shrink-0 font-mono text-[0.65rem] text-[var(--color-ink-2)] tabular-nums">
              {percent}%
            </span>
          )}
        </div>
        <ProgressBar value={percent} label={t('about.updateProgress')} />
      </div>
    )
  }

  if (updatePhase === 'ready') {
    const done = installedVersion ?? version
    return (
      <div className={CARD}>
        <p className="text-[0.7rem] text-[var(--color-ink-1)] leading-snug">
          {capturing ? t('about.updateReadyCapturing', { version: done }) : t('about.updateReady', { version: done })}
        </p>
        <Button
          size="sm"
          variant="primary"
          icon="refresh"
          disabled={capturing}
          className="w-full justify-center"
          onClick={() => void restartApp()}
        >
          {t('common.restart')}
        </Button>
      </div>
    )
  }

  if (updatePhase === 'error') {
    return (
      <div className={CARD}>
        <p className="break-words text-[0.7rem] text-[var(--color-danger-ink)] leading-snug">
          {t('about.updateError', { error: updateError ?? t('about.unknownError') })}
        </p>
        <div className="flex flex-wrap gap-1.5">
          <Button size="sm" variant="primary" icon="refresh" disabled={capturing} onClick={() => void checkUpdate()}>
            {t('common.retry')}
          </Button>
          <Button size="sm" variant="ghost" onClick={() => void openUrl(DOWNLOAD_URL).catch(() => {})}>
            {t('about.manualUpdate')}
          </Button>
        </div>
      </div>
    )
  }

  return (
    <div className={CARD}>
      <div className="flex items-start gap-2 text-[0.7rem] text-[var(--color-ink-1)] leading-snug">
        <Icon name="download" size={13} className="mt-0.5 shrink-0 text-[var(--color-accent)]" />
        <span className="min-w-0 break-words">{t('about.updateAvailable', { version })}</span>
      </div>
      <Button
        size="sm"
        variant="primary"
        icon="download"
        disabled={capturing}
        className="w-full justify-center"
        title={capturing ? t('about.updateAvailableCapturing') : undefined}
        onClick={() => void installUpdate()}
      >
        {t('app.updateNow')}
      </Button>
    </div>
  )
}
