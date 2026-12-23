import { open } from '@tauri-apps/plugin-dialog'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { MarkdownView } from '@/main/MarkdownView'
import { useStore } from '@/main/store'
import { type MessageKey, useI18n } from '@/shared/i18n'
import {
  EVENT,
  formatCmdError,
  libraryDelete,
  libraryImportAudio,
  libraryPostprocess,
  libraryRead,
  libraryRenameSpeaker,
  librarySaveMarkdown,
  librarySearch,
  librarySpeakers,
  libraryUpdateTitle,
  on,
  revealPath,
} from '@/shared/ipc'
import { displayNameFormatter } from '@/shared/languages'
import { type LibraryItem, type LibrarySearchHit, MAX_SPEAKER_COUNT, type SpeakerSummary } from '@/shared/types'
import { Alert } from '@/ui/Alert'
import { Button } from '@/ui/Button'
import { cn } from '@/ui/cn'
import { Icon } from '@/ui/Icon'
import { Select } from '@/ui/Select'
import { Spinner } from '@/ui/Spinner'

function formatDuration(ms: number): string {
  const total = Math.max(0, Math.round(ms / 1000))
  const h = Math.floor(total / 3600)
  const m = Math.floor((total % 3600) / 60)
  const s = total % 60
  const pad = (n: number) => String(n).padStart(2, '0')
  return h > 0 ? `${h}:${pad(m)}:${pad(s)}` : `${pad(m)}:${pad(s)}`
}

function formatDate(value: string, locale: string): string {
  const date = new Date(value)
  if (Number.isNaN(date.getTime())) return value
  try {
    return date.toLocaleString(locale, {
      year: 'numeric',
      month: '2-digit',
      day: '2-digit',
      hour: '2-digit',
      minute: '2-digit',
    })
  } catch {
    return value
  }
}

type ViewMode = 'reading' | 'source'
type SaveStatus = 'idle' | 'pending' | 'saving' | 'saved' | 'error'

const AUTOSAVE_DELAY_MS = 600

function sourceLabel(source: string | undefined, t: (key: MessageKey) => string): string | null {
  switch (source) {
    case 'loopback':
      return t('audio.sourceLoopbackLabel')
    case 'app':
      return t('audio.sourceAppLabel')
    case 'mic':
      return t('audio.sourceMicLabel')
    case 'mix':
      return t('audio.sourceMixLabel')
    case 'file':
      return t('audio.sourceFileLabel')
    case undefined:
    case '':
      return null
    default:
      return source
  }
}

export function HistoryView() {
  const { setError, speakerCount, setSpeakerCount } = useStore()
  const { locale, t } = useI18n()
  const [hits, setHits] = useState<LibrarySearchHit[] | null>(null)
  const [query, setQuery] = useState('')
  const [refreshToken, setRefreshToken] = useState(0)
  const [reloadToken, setReloadToken] = useState(0)
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [content, setContent] = useState<string | null>(null)
  const [draft, setDraft] = useState<string | null>(null)
  const [saveStatus, setSaveStatus] = useState<SaveStatus>('idle')
  const [loading, setLoading] = useState(false)
  const [loadingContent, setLoadingContent] = useState(false)
  const [deletingId, setDeletingId] = useState<string | null>(null)
  const [pendingDeleteId, setPendingDeleteId] = useState<string | null>(null)
  const [editingTitleId, setEditingTitleId] = useState<string | null>(null)
  const titleInputRef = useRef<HTMLInputElement>(null)
  const [titleDraft, setTitleDraft] = useState('')
  const [titleSaving, setTitleSaving] = useState(false)
  const [speakers, setSpeakers] = useState<SpeakerSummary[]>([])
  const [renamingSpeaker, setRenamingSpeaker] = useState<string | null>(null)
  const [speakerName, setSpeakerName] = useState('')
  const [speakerSaving, setSpeakerSaving] = useState(false)
  const [processingIds, setProcessingIds] = useState<Set<string>>(() => new Set())
  const [importing, setImporting] = useState(false)
  const [viewMode, setViewMode] = useState<ViewMode>('reading')
  const sourceRef = useRef<HTMLTextAreaElement>(null)
  const draftRef = useRef<string | null>(null)
  const savedRef = useRef<string | null>(null)
  const selectedIdRef = useRef<string | null>(null)
  const savingRef = useRef(false)
  const saveTimerRef = useRef<number | null>(null)
  const saveSourceRef = useRef<() => Promise<void>>(async () => {})

  const displayName = useMemo(() => displayNameFormatter(locale), [locale])
  const selected = hits?.find((hit) => hit.item.id === selectedId)?.item ?? null
  const selectedSource = sourceLabel(selected?.source, t)
  const postprocessing = selectedId !== null && processingIds.has(selectedId)
  const speakerCountOptions = [
    { value: '0', label: t('history.speakerCountAuto') },
    ...Array.from({ length: MAX_SPEAKER_COUNT }, (_, index) => {
      const count = index + 1
      return { value: String(count), label: String(count) }
    }),
  ]
  const totalSpeechSeconds = speakers.reduce((sum, speaker) => sum + speaker.speechSeconds, 0)
  const dominantSpeakerShare =
    totalSpeechSeconds > 0 ? Math.max(...speakers.map((speaker) => speaker.speechSeconds)) / totalSpeechSeconds : 0
  const speakerCountLooksLow = speakerCount > 1 && speakers.length > 0 && dominantSpeakerShare >= 0.8
  const saveLabel =
    saveStatus === 'saving'
      ? t('history.saving')
      : saveStatus === 'saved'
        ? t('history.autoSaved')
        : saveStatus === 'error'
          ? t('history.saveFailed')
          : t('history.autoSaveHint')

  const clearSaveTimer = useCallback(() => {
    if (saveTimerRef.current !== null) {
      window.clearTimeout(saveTimerRef.current)
      saveTimerRef.current = null
    }
  }, [])

  useEffect(() => {
    selectedIdRef.current = selectedId
  }, [selectedId])

  useEffect(() => {
    let cancelled = false
    void refreshToken
    const delay = query.trim() ? 180 : 0
    const timer = setTimeout(() => {
      setLoading(true)
      librarySearch(query)
        .then((list) => {
          if (cancelled) return
          setHits(list)
          setSelectedId((current) => {
            if (current && list.some((hit) => hit.item.id === current)) return current
            return list[0]?.item.id ?? null
          })
        })
        .catch((e) => {
          if (!cancelled) setError(formatCmdError(e))
        })
        .finally(() => {
          if (!cancelled) setLoading(false)
        })
    }, delay)
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [query, refreshToken, setError])

  useEffect(() => {
    let cancelled = false
    let unlisten: (() => void) | null = null
    const bump = () => {
      setRefreshToken((value) => value + 1)
      setReloadToken((value) => value + 1)
    }
    const updated = (id: string) => {
      setProcessingIds((prev) => {
        if (!prev.has(id)) return prev
        const next = new Set(prev)
        next.delete(id)
        return next
      })
      bump()
    }
    Promise.all([on<string>(EVENT.saved, bump), on<string>(EVENT.libraryUpdated, updated)]).then((fns) => {
      if (cancelled) {
        for (const fn of fns) fn()
      } else {
        unlisten = () => {
          for (const fn of fns) fn()
        }
      }
    })
    return () => {
      cancelled = true
      unlisten?.()
    }
  }, [])

  useEffect(() => {
    void reloadToken
    clearSaveTimer()
    draftRef.current = null
    setDraft(null)
    setSaveStatus('idle')
    setPendingDeleteId(null)
    if (!selectedId) {
      setContent(null)
      return
    }
    let cancelled = false
    setLoadingContent(true)
    libraryRead(selectedId)
      .then((result) => {
        if (!cancelled) {
          savedRef.current = result.content
          setContent(result.content)
        }
      })
      .catch((e) => {
        if (!cancelled) {
          setContent(null)
          setError(formatCmdError(e))
        }
      })
      .finally(() => {
        if (!cancelled) setLoadingContent(false)
      })
    return () => {
      cancelled = true
    }
  }, [selectedId, reloadToken, setError, clearSaveTimer])

  useEffect(() => {
    if (editingTitleId) titleInputRef.current?.focus()
  }, [editingTitleId])

  useEffect(() => {
    void reloadToken
    setRenamingSpeaker(null)
    setSpeakerName('')
    if (!selectedId) {
      setSpeakers([])
      return
    }
    let cancelled = false
    librarySpeakers(selectedId)
      .then((list) => {
        if (!cancelled) setSpeakers(list)
      })
      .catch(() => {
        if (!cancelled) setSpeakers([])
      })
    return () => {
      cancelled = true
    }
  }, [selectedId, reloadToken])

  const reload = useCallback(() => {
    setRefreshToken((value) => value + 1)
    setReloadToken((value) => value + 1)
  }, [])

  const saveSource = useCallback(async () => {
    if (savingRef.current) return
    const id = selectedIdRef.current
    const value = draftRef.current
    if (!id || value === null || value === savedRef.current) return
    savingRef.current = true
    setSaveStatus('saving')
    let completed = false
    try {
      await librarySaveMarkdown(id, value)
      completed = true
      setRefreshToken((current) => current + 1)
      if (selectedIdRef.current === id) {
        savedRef.current = value
        setContent(value)
        if (draftRef.current === value) {
          draftRef.current = null
          setDraft(null)
          setSaveStatus('saved')
        } else {
          setSaveStatus('pending')
        }
      }
    } catch (e) {
      if (selectedIdRef.current === id) {
        setSaveStatus('error')
        setError(formatCmdError(e))
      }
    } finally {
      savingRef.current = false
      if (
        completed &&
        selectedIdRef.current &&
        draftRef.current !== null &&
        draftRef.current !== savedRef.current &&
        saveTimerRef.current === null
      ) {
        saveTimerRef.current = window.setTimeout(() => {
          saveTimerRef.current = null
          void saveSourceRef.current()
        }, AUTOSAVE_DELAY_MS)
      }
    }
  }, [setError])

  useEffect(() => {
    saveSourceRef.current = saveSource
  }, [saveSource])

  const flushSource = useCallback(() => {
    clearSaveTimer()
    if (draftRef.current !== null && draftRef.current !== savedRef.current) {
      void saveSourceRef.current()
    }
  }, [clearSaveTimer])

  useEffect(() => {
    void content
    if (!selectedId || draft === null || draft === savedRef.current) return
    clearSaveTimer()
    saveTimerRef.current = window.setTimeout(() => {
      saveTimerRef.current = null
      void saveSourceRef.current()
    }, AUTOSAVE_DELAY_MS)
    return clearSaveTimer
  }, [selectedId, draft, content, clearSaveTimer])

  useEffect(() => {
    void content
    void draft
    void selectedId
    if (viewMode !== 'source') return
    const fit = () => {
      const el = sourceRef.current
      if (!el) return
      el.style.height = 'auto'
      el.style.height = `${el.scrollHeight}px`
    }
    fit()
    window.addEventListener('resize', fit)
    return () => window.removeEventListener('resize', fit)
  }, [viewMode, content, draft, selectedId])

  useEffect(
    () => () => {
      clearSaveTimer()
      const id = selectedIdRef.current
      const value = draftRef.current
      if (id && value !== null && value !== savedRef.current) {
        void librarySaveMarkdown(id, value).catch(() => {})
      }
    },
    [clearSaveTimer],
  )

  async function saveTitle() {
    if (!editingTitleId || titleSaving) return
    const title = titleDraft.trim()
    if (!title) return
    const item = hits?.find((hit) => hit.item.id === editingTitleId)?.item
    if (item && title === item.title) {
      setEditingTitleId(null)
      return
    }
    setTitleSaving(true)
    try {
      await libraryUpdateTitle(editingTitleId, title)
      setEditingTitleId(null)
      reload()
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setTitleSaving(false)
    }
  }

  async function saveSpeakerName() {
    if (!selectedId || !renamingSpeaker || speakerSaving) return
    const name = speakerName.trim()
    if (!name || name === renamingSpeaker) return
    setSpeakerSaving(true)
    try {
      const updated = await libraryRenameSpeaker(selectedId, renamingSpeaker, name)
      setSpeakers(updated)
      setRenamingSpeaker(null)
      reload()
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setSpeakerSaving(false)
    }
  }

  async function runPostprocess() {
    if (!selectedId || processingIds.has(selectedId)) return
    const id = selectedId
    setProcessingIds((prev) => new Set(prev).add(id))
    try {
      await libraryPostprocess(id)
    } catch (e) {
      setProcessingIds((prev) => {
        const next = new Set(prev)
        next.delete(id)
        return next
      })
      setError(formatCmdError(e))
    }
  }

  async function importAudio() {
    if (importing) return
    let picked: string | string[] | null
    try {
      picked = await open({
        multiple: false,
        filters: [
          {
            name: 'Audio',
            extensions: ['wav', 'mp3', 'm4a', 'aac', 'flac', 'ogg', 'oga', 'aiff', 'aif', 'caf', 'opus'],
          },
        ],
      })
    } catch (e) {
      setError(formatCmdError(e))
      return
    }
    const path = Array.isArray(picked) ? picked[0] : picked
    if (!path) return
    flushSource()
    setImporting(true)
    try {
      const { id } = await libraryImportAudio(path)
      setProcessingIds((prev) => new Set(prev).add(id))
      selectedIdRef.current = id
      setSelectedId(id)
      setPendingDeleteId(null)
      setEditingTitleId(null)
      setRefreshToken((value) => value + 1)
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setImporting(false)
    }
  }

  async function deleteItem(id: string) {
    if (deletingId) return
    setDeletingId(id)
    if (selectedId === id) {
      clearSaveTimer()
      selectedIdRef.current = null
      draftRef.current = null
      setDraft(null)
      setSaveStatus('idle')
    }
    try {
      await libraryDelete(id)
      if (selectedId === id) {
        setContent(null)
        setSpeakers([])
        setSelectedId(null)
      }
      setProcessingIds((prev) => {
        if (!prev.has(id)) return prev
        const next = new Set(prev)
        next.delete(id)
        return next
      })
      setPendingDeleteId(null)
      reload()
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setDeletingId(null)
    }
  }

  function selectItem(item: LibraryItem) {
    if (item.id === selectedId) return
    flushSource()
    selectedIdRef.current = item.id
    setSelectedId(item.id)
  }

  function changeSource(value: string) {
    if (value === savedRef.current) {
      draftRef.current = null
      setDraft(null)
      setSaveStatus('idle')
      return
    }
    draftRef.current = value
    setDraft(value)
    setSaveStatus('pending')
  }

  function changeViewMode(next: ViewMode) {
    if (next === viewMode) return
    if (viewMode === 'source') flushSource()
    setViewMode(next)
  }

  function startTitleEdit(item: LibraryItem) {
    setEditingTitleId(item.id)
    setTitleDraft(item.title || item.date)
    setPendingDeleteId(null)
  }

  const list = hits ?? []

  return (
    <>
      <div className="flex flex-wrap items-center gap-2">
        <div className="relative">
          <Icon
            name="search"
            size={13}
            className="pointer-events-none absolute start-2.5 top-1/2 -translate-y-1/2 text-[var(--color-ink-2)]"
          />
          <input
            type="search"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            placeholder={t('history.searchPlaceholder')}
            aria-label={t('history.searchPlaceholder')}
            className="h-8 w-64 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] ps-8 pe-2.5 text-[var(--color-ink-0)] text-xs outline-none transition placeholder:text-[var(--color-ink-2)] focus:border-[var(--color-accent)]"
          />
        </div>
        <Button
          icon="refresh"
          size="sm"
          disabled={loading}
          title={t('common.refresh')}
          ariaLabel={t('common.refresh')}
          onClick={reload}
        />
        <Button
          icon="folder"
          size="sm"
          disabled={importing}
          title={t('history.importHint')}
          onClick={() => void importAudio()}
        >
          {importing ? t('history.importing') : t('history.importAudio')}
        </Button>
        {selected?.audioPath && (
          <div className="flex flex-wrap items-center gap-1.5" title={t('history.speakerCountHint')}>
            <span className="text-[0.65rem] text-[var(--color-ink-2)]">{t('history.speakerCount')}</span>
            <Select
              label={t('history.speakerCount')}
              value={String(speakerCount)}
              options={speakerCountOptions}
              onChange={(value) => setSpeakerCount(Number(value))}
              disabled={postprocessing}
              className="w-[5.25rem]"
            />
            <span className="text-[0.65rem] text-[var(--color-ink-2)]">{t('history.speakerCountHint')}</span>
          </div>
        )}
        {selected?.audioPath && (
          <Button
            icon="voices"
            size="sm"
            variant="primary"
            pending={postprocessing}
            disabled={postprocessing}
            title={t('history.postprocessHint')}
            onClick={() => void runPostprocess()}
          >
            {postprocessing ? t('history.postprocessing') : t('history.postprocess')}
          </Button>
        )}
        {hits && (
          <button
            type="button"
            disabled={!selected}
            title={t('history.openLocation')}
            aria-label={t('history.openLocation')}
            onClick={() => selected && void revealPath(selected.path).catch((e) => setError(formatCmdError(e)))}
            className="ms-auto inline-flex items-center gap-1.5 rounded-full border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] px-2.5 py-1 font-mono text-[var(--color-ink-2)] text-[0.65rem] transition hover:border-[var(--color-accent)] hover:text-[var(--color-ink-0)] disabled:cursor-not-allowed disabled:opacity-50 disabled:hover:border-[var(--color-border-subtle)] disabled:hover:text-[var(--color-ink-2)]"
          >
            <Icon name="folder" size={12} />
            {t('history.count', { count: hits.length })}
          </button>
        )}
      </div>

      {loading && !hits && (
        <div className="flex items-center gap-2 text-[var(--color-ink-2)] text-sm">
          <Spinner />
          {t('common.loading')}
        </div>
      )}

      {hits && list.length === 0 && (
        <Alert tone="info" title={query.trim() ? t('history.searchEmpty') : t('history.emptyTitle')}>
          {query.trim() ? undefined : t('history.emptyDetail')}
        </Alert>
      )}

      {list.length > 0 && (
        <div className="grid grid-cols-[minmax(0,280px)_minmax(0,1fr)] overflow-hidden rounded-[var(--radius-card)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)]">
          <aside className="min-w-0 border-[var(--color-border-subtle)] border-e bg-[var(--color-surface-1)] p-2">
            <ul className="max-h-[70vh] space-y-1 overflow-y-auto [scrollbar-width:none] [&::-webkit-scrollbar]:hidden">
              {list.map(({ item, snippet }) => (
                <li key={item.id} className="group relative">
                  {editingTitleId === item.id ? (
                    <div className="rounded-[var(--radius-ctl)] bg-[var(--color-surface-0)] px-3 py-2.5 text-xs shadow-[var(--shadow-ctl)]">
                      <div className="flex items-center gap-1">
                        <input
                          ref={titleInputRef}
                          value={titleDraft}
                          onChange={(e) => setTitleDraft(e.target.value)}
                          placeholder={t('history.titlePlaceholder')}
                          aria-label={t('history.editTitle')}
                          onKeyDown={(e) => {
                            if (e.key === 'Enter') void saveTitle()
                            if (e.key === 'Escape') setEditingTitleId(null)
                          }}
                          className="h-7 min-w-0 flex-1 rounded-[var(--radius-ctl)] border border-[var(--color-accent)] bg-[var(--color-surface-1)] px-2 text-[var(--color-ink-0)] text-xs outline-none"
                        />
                        <button
                          type="button"
                          disabled={titleSaving || !titleDraft.trim()}
                          title={t('history.save')}
                          aria-label={t('history.save')}
                          onClick={() => void saveTitle()}
                          className="rounded p-1 text-[var(--color-accent)] transition hover:bg-[var(--color-surface-2)] disabled:opacity-40"
                        >
                          <Icon name="check" size={12} />
                        </button>
                        <button
                          type="button"
                          disabled={titleSaving}
                          title={t('common.cancel')}
                          aria-label={t('common.cancel')}
                          onClick={() => setEditingTitleId(null)}
                          className="rounded p-1 text-[var(--color-ink-2)] transition hover:bg-[var(--color-surface-2)]"
                        >
                          <Icon name="close" size={12} />
                        </button>
                      </div>
                      <div className="mt-1.5 flex items-center justify-between gap-2 text-[0.65rem] text-[var(--color-ink-2)]">
                        <span className="truncate">{formatDate(item.date, locale)}</span>
                        <span className="shrink-0 font-mono tabular-nums">{formatDuration(item.durationMs)}</span>
                      </div>
                    </div>
                  ) : (
                    <button
                      type="button"
                      onClick={() => selectItem(item)}
                      aria-current={item.id === selectedId ? 'true' : undefined}
                      className={cn(
                        'w-full rounded-[var(--radius-ctl)] px-3 py-2.5 text-start text-xs transition',
                        item.id === selectedId
                          ? 'bg-[var(--color-surface-0)] shadow-[var(--shadow-ctl)]'
                          : 'hover:bg-[var(--color-surface-0)]',
                      )}
                    >
                      <div className="flex items-center pe-12">
                        <span className="min-w-0 truncate font-medium text-[0.8rem] text-[var(--color-ink-0)] leading-snug">
                          {item.title || item.date}
                        </span>
                      </div>
                      <div className="mt-1 flex items-end justify-between gap-2">
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center gap-1.5 text-[0.65rem] text-[var(--color-ink-2)]">
                            <span className="truncate">{formatDate(item.date, locale)}</span>
                            {item.postprocessPending && (
                              <span className="shrink-0 rounded-full bg-[var(--color-warn-bg)] px-1.5 py-0.5 font-medium text-[0.6rem] text-[var(--color-warn-ink)] leading-none">
                                {t('history.postprocessPending')}
                              </span>
                            )}
                          </div>
                          {snippet && (
                            <div className="mt-1 line-clamp-2 text-[0.65rem] text-[var(--color-ink-1)] leading-snug">
                              {snippet}
                            </div>
                          )}
                        </div>
                        <span className="shrink-0 pb-0.5 font-mono text-[0.65rem] text-[var(--color-ink-2)] tabular-nums">
                          {formatDuration(item.durationMs)}
                        </span>
                      </div>
                    </button>
                  )}
                  {editingTitleId !== item.id && (
                    <div
                      className={cn(
                        'absolute end-1.5 top-1.5 flex items-center gap-0.5 transition group-hover:opacity-100 group-focus-within:opacity-100',
                        item.id === selectedId
                          ? 'opacity-100'
                          : 'pointer-events-none opacity-0 group-hover:pointer-events-auto group-focus-within:pointer-events-auto',
                      )}
                    >
                      <button
                        type="button"
                        title={t('history.editTitle')}
                        aria-label={t('history.editTitle')}
                        onClick={(e) => {
                          e.stopPropagation()
                          startTitleEdit(item)
                        }}
                        className="rounded p-1 text-[var(--color-ink-2)] transition hover:bg-[var(--color-surface-2)] hover:text-[var(--color-ink-0)]"
                      >
                        <Icon name="edit" size={12} />
                      </button>
                      <button
                        type="button"
                        title={t('history.delete')}
                        aria-label={t('history.delete')}
                        onClick={() => {
                          setPendingDeleteId(item.id)
                          setEditingTitleId(null)
                        }}
                        className="rounded p-1 text-[var(--color-ink-2)] transition hover:bg-[var(--color-surface-2)] hover:text-[var(--color-danger)]"
                      >
                        <Icon name="trash" size={12} />
                      </button>
                    </div>
                  )}
                  {pendingDeleteId === item.id && editingTitleId !== item.id && (
                    <div className="mx-1 mb-1.5 flex items-center justify-between gap-2 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)] px-2 py-1.5 shadow-[var(--shadow-ctl)]">
                      <span className="min-w-0 truncate text-[0.65rem] text-[var(--color-ink-1)]">
                        {t('history.deleteCellConfirm')}
                      </span>
                      <div className="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          disabled={deletingId === item.id}
                          onClick={() => void deleteItem(item.id)}
                          className="rounded-[var(--radius-ctl)] bg-[var(--color-danger)] px-1.5 py-0.5 text-[0.65rem] text-[var(--color-accent-ink)] transition hover:brightness-110 disabled:opacity-50"
                        >
                          {deletingId === item.id ? t('history.deleting') : t('history.delete')}
                        </button>
                        <button
                          type="button"
                          disabled={deletingId === item.id}
                          onClick={() => setPendingDeleteId(null)}
                          className="rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] px-1.5 py-0.5 text-[0.65rem] text-[var(--color-ink-1)] transition hover:bg-[var(--color-surface-1)]"
                        >
                          {t('common.cancel')}
                        </button>
                      </div>
                    </div>
                  )}
                </li>
              ))}
            </ul>
          </aside>

          <section className="min-w-0 bg-[var(--color-surface-0)] p-5">
            {selected && (
              <div className="mb-4 flex flex-wrap items-start justify-between gap-3 border-[var(--color-border-subtle)] border-b pb-4">
                <div className="min-w-0">
                  <h3
                    className="truncate font-semibold text-[var(--color-ink-0)] text-base leading-snug"
                    title={selected.title || selected.date}
                  >
                    {selected.title || selected.date}
                  </h3>
                  <div className="mt-1.5 flex flex-wrap items-center gap-x-1.5 gap-y-1 text-[0.7rem] text-[var(--color-ink-2)]">
                    <span>{formatDate(selected.date, locale)}</span>
                    <span aria-hidden="true" className="opacity-50">
                      ·
                    </span>
                    <span className="font-mono tabular-nums">{formatDuration(selected.durationMs)}</span>
                    <span aria-hidden="true" className="opacity-50">
                      ·
                    </span>
                    <span>{displayName(selected.language)}</span>
                    {selected.targetLanguage && selected.targetLanguage !== selected.language && (
                      <>
                        <span aria-hidden="true">→</span>
                        <span>{displayName(selected.targetLanguage)}</span>
                      </>
                    )}
                    {selectedSource && (
                      <>
                        <span aria-hidden="true" className="opacity-50">
                          ·
                        </span>
                        <span>{selectedSource}</span>
                      </>
                    )}
                  </div>
                </div>
                {content !== null && !loadingContent && (
                  <div className="flex shrink-0 items-center gap-2">
                    {viewMode === 'source' && (
                      <span
                        className={cn(
                          'text-[0.65rem]',
                          saveStatus === 'error' ? 'text-[var(--color-danger-ink)]' : 'text-[var(--color-ink-2)]',
                        )}
                      >
                        {saveLabel}
                      </span>
                    )}
                    <fieldset
                      aria-label={t('history.viewMode')}
                      className="m-0 flex shrink-0 items-center gap-0.5 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-0.5"
                    >
                      <button
                        type="button"
                        onClick={() => changeViewMode('reading')}
                        className={cn(
                          'inline-flex items-center gap-1 rounded px-2 py-1 text-[0.65rem] transition',
                          viewMode === 'reading'
                            ? 'bg-[var(--color-surface-0)] text-[var(--color-ink-0)] shadow-[var(--shadow-ctl)]'
                            : 'text-[var(--color-ink-2)] hover:text-[var(--color-ink-1)]',
                        )}
                      >
                        <Icon name="book" size={11} />
                        {t('history.viewReading')}
                      </button>
                      <button
                        type="button"
                        onClick={() => changeViewMode('source')}
                        className={cn(
                          'inline-flex items-center gap-1 rounded px-2 py-1 text-[0.65rem] transition',
                          viewMode === 'source'
                            ? 'bg-[var(--color-surface-0)] text-[var(--color-ink-0)] shadow-[var(--shadow-ctl)]'
                            : 'text-[var(--color-ink-2)] hover:text-[var(--color-ink-1)]',
                        )}
                      >
                        <Icon name="code" size={11} />
                        {t('history.viewSource')}
                      </button>
                    </fieldset>
                  </div>
                )}
              </div>
            )}
            {speakers.length > 0 && (
              <div className="mb-4 flex flex-wrap items-center gap-1.5">
                <span className="me-1 font-medium text-[0.65rem] text-[var(--color-ink-2)] uppercase tracking-wide">
                  {t('history.speakers')}
                </span>
                {speakers.map((speaker) => (
                  <button
                    key={speaker.label}
                    type="button"
                    onClick={() => {
                      setRenamingSpeaker(speaker.label)
                      setSpeakerName(speaker.label)
                    }}
                    title={t('history.speakerRenameHint')}
                    className={cn(
                      'rounded-full border px-2.5 py-1 text-[0.65rem] transition hover:bg-[var(--color-surface-2)]',
                      speaker.matchKind === 'auto'
                        ? 'border-[var(--color-accent)] bg-[var(--color-surface-selected)] text-[var(--color-accent)]'
                        : 'border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] text-[var(--color-ink-1)]',
                    )}
                  >
                    {speaker.label}
                    {speaker.matchKind === 'auto' ? ` · ${t('history.speakerAuto')}` : ''}
                  </button>
                ))}
              </div>
            )}
            {speakerCountLooksLow && (
              <Alert tone="info" className="mb-4">
                {t('history.speakerCountDominant', { percent: Math.round(dominantSpeakerShare * 100) })}
              </Alert>
            )}
            {renamingSpeaker && (
              <div className="mb-4 flex flex-wrap items-center gap-2 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-2.5">
                <span className="text-xs text-[var(--color-ink-1)]">
                  {t('history.renameSpeaker', { label: renamingSpeaker })}
                </span>
                <input
                  value={speakerName}
                  onChange={(e) => setSpeakerName(e.target.value)}
                  placeholder={t('history.speakerNamePlaceholder')}
                  aria-label={t('history.speakerNamePlaceholder')}
                  onKeyDown={(e) => {
                    if (e.key === 'Enter') void saveSpeakerName()
                    if (e.key === 'Escape') setRenamingSpeaker(null)
                  }}
                  className="h-7 w-40 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)] px-2 text-xs text-[var(--color-ink-0)] outline-none focus:border-[var(--color-accent)]"
                />
                <Button
                  size="sm"
                  disabled={speakerSaving || !speakerName.trim() || speakerName.trim() === renamingSpeaker}
                  onClick={() => void saveSpeakerName()}
                >
                  {speakerSaving ? t('history.saving') : t('history.save')}
                </Button>
                <Button size="sm" disabled={speakerSaving} onClick={() => setRenamingSpeaker(null)}>
                  {t('common.cancel')}
                </Button>
                <span className="text-[0.65rem] text-[var(--color-ink-2)]">{t('history.speakerRenameHint')}</span>
              </div>
            )}
            {selected && postprocessing && selected.postprocessPending ? (
              <div className="flex min-h-[320px] flex-col items-center justify-center gap-2 text-[var(--color-ink-2)] text-sm">
                <Spinner />
                {t('history.processingAudio')}
              </div>
            ) : loadingContent ? (
              <div className="flex min-h-[160px] items-center justify-center gap-2 text-[var(--color-ink-2)] text-sm">
                <Spinner />
                {t('common.loading')}
              </div>
            ) : content ? (
              viewMode === 'reading' ? (
                <MarkdownView markdown={draft ?? content} />
              ) : (
                <textarea
                  ref={sourceRef}
                  value={draft ?? content}
                  onChange={(e) => changeSource(e.target.value)}
                  onBlur={flushSource}
                  spellCheck={false}
                  onKeyDown={(e) => {
                    if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 's') {
                      e.preventDefault()
                      flushSource()
                    }
                  }}
                  className="min-h-[52vh] w-full resize-none overflow-hidden whitespace-pre-wrap break-words bg-transparent font-mono text-[0.7rem] text-[var(--color-ink-1)] leading-relaxed outline-none"
                />
              )
            ) : (
              <div className="flex min-h-[320px] items-center justify-center">
                <p className="text-center text-[var(--color-ink-2)] text-sm">{t('history.selectHint')}</p>
              </div>
            )}
          </section>
        </div>
      )}
    </>
  )
}
