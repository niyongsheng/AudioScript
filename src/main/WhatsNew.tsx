import { useEffect, useId } from 'react'
import { type MessageKey, useI18n } from '@/shared/i18n'
import { type AppInfo, openUrl } from '@/shared/ipc'
import { Button } from '@/ui/Button'
import { Icon, type IconName } from '@/ui/Icon'
import appIcon from './app-icon.png'

export interface WhatsNewFeature {
  icon: IconName
  titleKey: MessageKey
  bodyKey: MessageKey
  available?: (info: AppInfo) => boolean
}

function macMajor(info: AppInfo): number {
  return Number.parseInt(info.osVersion?.split('.')[0] ?? '', 10)
}

const onMac = (info: AppInfo) => info.platform === 'macos'
const onWindows = (info: AppInfo) => info.platform === 'windows'

export const SEEN_VERSION_KEY = 'audioscript.seen-version'

const FEATURES_V030: readonly WhatsNewFeature[] = [
  {
    icon: 'waveform',
    titleKey: 'whatsNew.qwen3Title',
    bodyKey: 'whatsNew.qwen3Body',
  },
  {
    icon: 'translate',
    titleKey: 'whatsNew.macTranslateTitle',
    bodyKey: 'whatsNew.macTranslateBody',
    available: (info) => onMac(info) && macMajor(info) >= 26,
  },
  {
    icon: 'sparkle',
    titleKey: 'whatsNew.glowTitle',
    bodyKey: 'whatsNew.glowBody',
  },
]

const FEATURES_V050: readonly WhatsNewFeature[] = [
  {
    icon: 'waveform',
    titleKey: 'whatsNew.xAsrTitle',
    bodyKey: 'whatsNew.xAsrBody',
  },
  {
    icon: 'speaker',
    titleKey: 'whatsNew.nemotronTitle',
    bodyKey: 'whatsNew.nemotronBody',
  },
  {
    icon: 'translate',
    titleKey: 'whatsNew.lmtTitle',
    bodyKey: 'whatsNew.lmtBody',
  },
  {
    icon: 'border',
    titleKey: 'whatsNew.glowWidthTitle',
    bodyKey: 'whatsNew.glowWidthBody',
  },
]

const FEATURES_V061: readonly WhatsNewFeature[] = [
  {
    icon: 'translate',
    titleKey: 'whatsNew.localesTitle',
    bodyKey: 'whatsNew.localesBody',
  },
  {
    icon: 'external',
    titleKey: 'whatsNew.manualUpdateTitle',
    bodyKey: 'whatsNew.manualUpdateBody',
  },
  {
    icon: 'download',
    titleKey: 'whatsNew.offlinePackTitle',
    bodyKey: 'whatsNew.offlinePackBody',
  },
]

const FEATURES_V062: readonly WhatsNewFeature[] = [
  {
    icon: 'translate',
    titleKey: 'whatsNew.translateRecoveryTitle',
    bodyKey: 'whatsNew.translateRecoveryBody',
  },
  {
    icon: 'speaker',
    titleKey: 'whatsNew.multichannelMicTitle',
    bodyKey: 'whatsNew.multichannelMicBody',
    available: onWindows,
  },
]

const FEATURES_V070: readonly WhatsNewFeature[] = [
  {
    icon: 'overlay',
    titleKey: 'whatsNew.appAudioTitle',
    bodyKey: 'whatsNew.appAudioBody',
    available: (info) => info.appAudioSupported,
  },
  {
    icon: 'shield',
    titleKey: 'whatsNew.crashReportsTitle',
    bodyKey: 'whatsNew.crashReportsBody',
  },
]

const FEATURES_V071: readonly WhatsNewFeature[] = [
  {
    icon: 'speaker',
    titleKey: 'whatsNew.unsupportedAppTitle',
    bodyKey: 'whatsNew.unsupportedAppBody',
  },
  {
    icon: 'waveform',
    titleKey: 'whatsNew.appLiveStateTitle',
    bodyKey: 'whatsNew.appLiveStateBody',
    available: (info) => info.appAudioSupported,
  },
  {
    icon: 'overlay',
    titleKey: 'whatsNew.windowsAppNamesTitle',
    bodyKey: 'whatsNew.windowsAppNamesBody',
    available: onWindows,
  },
  {
    icon: 'info',
    titleKey: 'whatsNew.windowsSilenceHelpTitle',
    bodyKey: 'whatsNew.windowsSilenceHelpBody',
    available: onWindows,
  },
]

const FEATURES_V072: readonly WhatsNewFeature[] = [
  {
    icon: 'speaker',
    titleKey: 'whatsNew.teamsAudioTitle',
    bodyKey: 'whatsNew.teamsAudioBody',
    available: onWindows,
  },
  {
    icon: 'chip',
    titleKey: 'whatsNew.legacyCpuTitle',
    bodyKey: 'whatsNew.legacyCpuBody',
  },
  {
    icon: 'download',
    titleKey: 'whatsNew.manualUpdateTitle',
    bodyKey: 'whatsNew.manualUpdateBody',
  },
  {
    icon: 'info',
    titleKey: 'whatsNew.platformCleanupTitle',
    bodyKey: 'whatsNew.platformCleanupBody',
  },
]

const FEATURES_V073: readonly WhatsNewFeature[] = [
  {
    icon: 'speaker',
    titleKey: 'whatsNew.callDeviceTitle',
    bodyKey: 'whatsNew.callDeviceBody',
    available: onWindows,
  },
  {
    icon: 'refresh',
    titleKey: 'whatsNew.deviceFallbackTitle',
    bodyKey: 'whatsNew.deviceFallbackBody',
  },
]

const FEATURES_V080: readonly WhatsNewFeature[] = [
  {
    icon: 'folder',
    titleKey: 'whatsNew.libraryTitle',
    bodyKey: 'whatsNew.libraryBody',
  },
  {
    icon: 'speaker',
    titleKey: 'whatsNew.diarizationTitle',
    bodyKey: 'whatsNew.diarizationBody',
  },
  {
    icon: 'play',
    titleKey: 'whatsNew.importAudioTitle',
    bodyKey: 'whatsNew.importAudioBody',
  },
  {
    icon: 'book',
    titleKey: 'whatsNew.glossaryTitle',
    bodyKey: 'whatsNew.glossaryBody',
  },
  {
    icon: 'shield',
    titleKey: 'whatsNew.guardTitle',
    bodyKey: 'whatsNew.guardBody',
  },
]

const WHATS_NEW: Record<string, readonly WhatsNewFeature[]> = {
  '0.3.0': FEATURES_V030,
  '0.5.0': FEATURES_V050,
  '0.6.1': FEATURES_V061,
  '0.6.2': FEATURES_V062,
  '0.7.0': FEATURES_V070,
  '0.7.1': FEATURES_V071,
  '0.7.2': FEATURES_V072,
  '0.7.3': FEATURES_V073,
  '0.8.0': FEATURES_V080,
}

export function whatsNewFor(version: string, info: AppInfo): readonly WhatsNewFeature[] | undefined {
  const features = WHATS_NEW[version]?.filter((feature) => !feature.available || feature.available(info))
  return features && features.length > 0 ? features : undefined
}

interface Props {
  version: string
  name: string
  features: readonly WhatsNewFeature[]
  onClose: () => void
}

export function WhatsNew({ version, name, features, onClose }: Props) {
  const { t } = useI18n()
  const titleId = useId()
  const notesUrl = `https://github.com/niyongsheng/AudioScript/releases/tag/v${version}`

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose()
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [onClose])

  return (
    <div
      className="fixed inset-0 z-[80] flex items-center justify-center bg-black/35 p-6 backdrop-blur-[2px]"
      role="dialog"
      aria-modal="true"
      aria-labelledby={titleId}
    >
      <div className="flex max-h-[calc(100vh-3rem)] w-full max-w-[520px] flex-col overflow-y-auto rounded-[var(--radius-panel)] bg-[var(--color-surface-0)] p-10 shadow-[0_24px_80px_rgb(0_0_0/0.35)]">
        <img
          src={appIcon}
          alt=""
          draggable={false}
          className="mx-auto size-20 rounded-[22px] shadow-[0_10px_30px_rgb(0_0_0/0.18)]"
        />

        <header className="mt-8 space-y-1.5">
          <h1 id={titleId} className="font-semibold text-2xl text-[var(--color-ink-0)] tracking-tight">
            <span className="text-[var(--color-accent)]">{t('whatsNew.welcome')}</span> {name}
          </h1>
          <p className="font-mono text-[var(--color-ink-2)] text-xs">{t('whatsNew.version', { version })}</p>
        </header>

        <ul className="mt-8 space-y-6">
          {features.map((feature) => (
            <li key={feature.titleKey} className="flex gap-4">
              <Icon name={feature.icon} size={20} className="mt-0.5 shrink-0 text-[var(--color-accent)]" />
              <div className="min-w-0">
                <p className="font-medium text-[var(--color-ink-0)] text-sm">{t(feature.titleKey)}</p>
                <p className="mt-1 text-[var(--color-ink-2)] text-xs leading-relaxed">{t(feature.bodyKey)}</p>
              </div>
            </li>
          ))}
        </ul>

        <div className="mt-10 flex items-center justify-between gap-3">
          <button
            type="button"
            onClick={() => void openUrl(notesUrl).catch(() => {})}
            className="text-[var(--color-ink-2)] text-xs underline underline-offset-4 transition hover:text-[var(--color-ink-1)]"
          >
            {t('whatsNew.viewNotes')}
          </button>
          <Button variant="primary" onClick={onClose} className="rounded-full px-5">
            {t('whatsNew.continue')}
          </Button>
        </div>
      </div>
    </div>
  )
}
