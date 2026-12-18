import { open } from '@tauri-apps/plugin-dialog'
import { useCallback, useEffect, useMemo, useState } from 'react'
import { useStore } from '@/main/store'
import { useI18n } from '@/shared/i18n'
import {
  formatCmdError,
  voiceprintsAdd,
  voiceprintsDelete,
  voiceprintsDeleteAll,
  voiceprintsList,
  voiceprintsRename,
} from '@/shared/ipc'
import type { VoicePrintSummary } from '@/shared/types'
import { Alert } from '@/ui/Alert'
import { Button } from '@/ui/Button'
import { EmptyState } from '@/ui/EmptyState'
import { Icon } from '@/ui/Icon'
import { Spinner } from '@/ui/Spinner'

const INPUT_CLASS =
  'h-8 w-full rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)] px-2 text-[var(--color-ink-0)] text-xs outline-none focus:border-[var(--color-accent)]'

const AUDIO_EXTENSIONS = ['wav', 'mp3', 'm4a', 'aac', 'flac', 'ogg', 'oga', 'aiff', 'aif', 'caf', 'opus']

function baseName(path: string): string {
  return path.split(/[\\/]/).pop() ?? path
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

export function VoiceprintDictionary() {
  const { setError } = useStore()
  const { locale, t } = useI18n()
  const [prints, setPrints] = useState<VoicePrintSummary[] | null>(null)
  const [query, setQuery] = useState('')
  const [editingId, setEditingId] = useState<string | null>(null)
  const [nameDraft, setNameDraft] = useState('')
  const [saving, setSaving] = useState(false)
  const [pendingDeleteId, setPendingDeleteId] = useState<string | null>(null)
  const [deletingId, setDeletingId] = useState<string | null>(null)
  const [confirmClear, setConfirmClear] = useState(false)
  const [clearing, setClearing] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const [formOpen, setFormOpen] = useState(false)
  const [newName, setNewName] = useState('')
  const [samplePath, setSamplePath] = useState<string | null>(null)
  const [adding, setAdding] = useState(false)

  const load = useCallback(async () => {
    try {
      setPrints(await voiceprintsList())
    } catch (e) {
      setPrints([])
      setError(formatCmdError(e))
    }
  }, [setError])

  useEffect(() => {
    void load()
  }, [load])

  const filtered = useMemo(() => {
    const needle = query.trim().toLowerCase()
    const list = prints ?? []
    if (!needle) return list
    return list.filter((print) => print.name.toLowerCase().includes(needle))
  }, [prints, query])

  function startEdit(print: VoicePrintSummary) {
    setEditingId(print.id)
    setNameDraft(print.name)
    setPendingDeleteId(null)
  }

  function openAdd() {
    setFormOpen(true)
    setNewName('')
    setSamplePath(null)
    setEditingId(null)
    setPendingDeleteId(null)
    setConfirmClear(false)
    setNote(null)
  }

  function closeAdd() {
    if (adding) return
    setFormOpen(false)
    setNewName('')
    setSamplePath(null)
  }

  async function pickSample() {
    try {
      const picked = await open({
        multiple: false,
        filters: [{ name: 'Audio', extensions: AUDIO_EXTENSIONS }],
      })
      const path = Array.isArray(picked) ? picked[0] : picked
      if (path) setSamplePath(path)
    } catch (e) {
      setError(formatCmdError(e))
    }
  }

  async function addVoiceprint() {
    if (adding || !newName.trim() || !samplePath) return
    setAdding(true)
    try {
      setPrints(await voiceprintsAdd(newName.trim(), samplePath))
      setFormOpen(false)
      setNewName('')
      setSamplePath(null)
      setNote(t('dictionary.voiceprintAdded'))
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setAdding(false)
    }
  }

  async function saveName() {
    if (!editingId || saving) return
    const name = nameDraft.trim()
    if (!name) return
    setSaving(true)
    try {
      setPrints(await voiceprintsRename(editingId, name))
      setEditingId(null)
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setSaving(false)
    }
  }

  async function deleteOne(id: string) {
    if (deletingId) return
    setDeletingId(id)
    try {
      setPrints(await voiceprintsDelete(id))
      setPendingDeleteId(null)
      if (editingId === id) setEditingId(null)
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setDeletingId(null)
    }
  }

  async function clearAll() {
    if (clearing) return
    setClearing(true)
    setNote(null)
    try {
      setPrints(await voiceprintsDeleteAll())
      setConfirmClear(false)
      setEditingId(null)
      setPendingDeleteId(null)
      setNote(t('dictionary.voiceprintsCleared'))
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setClearing(false)
    }
  }

  return (
    <div className="space-y-4">
      {note && (
        <Alert tone="info" onDismiss={() => setNote(null)}>
          {note}
        </Alert>
      )}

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
            placeholder={t('dictionary.voiceprintSearchPlaceholder')}
            aria-label={t('dictionary.voiceprintSearchPlaceholder')}
            className="h-8 w-64 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] ps-8 pe-2.5 text-[var(--color-ink-0)] text-xs outline-none transition placeholder:text-[var(--color-ink-2)] focus:border-[var(--color-accent)]"
          />
        </div>
        <Button
          icon="refresh"
          size="sm"
          title={t('common.refresh')}
          ariaLabel={t('common.refresh')}
          onClick={() => void load()}
        />
        <Button
          icon="plus"
          size="sm"
          variant={formOpen ? undefined : 'primary'}
          onClick={() => (formOpen ? closeAdd() : openAdd())}
        >
          {t('dictionary.addVoiceprint')}
        </Button>
        {prints &&
          prints.length > 0 &&
          (confirmClear ? (
            <div className="flex items-center gap-1.5">
              <Button variant="danger" size="sm" disabled={clearing} onClick={() => void clearAll()}>
                {clearing ? t('history.deleting') : t('dictionary.clearVoiceprintsConfirm')}
              </Button>
              <Button size="sm" disabled={clearing} onClick={() => setConfirmClear(false)}>
                {t('common.cancel')}
              </Button>
            </div>
          ) : (
            <Button variant="danger" size="sm" onClick={() => setConfirmClear(true)}>
              {t('dictionary.clearVoiceprints')}
            </Button>
          ))}
        <span className="ms-auto rounded-full border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] px-2.5 py-1 font-mono text-[var(--color-ink-2)] text-[0.65rem]">
          {t('dictionary.voiceprintsCount', { count: prints?.length ?? 0 })}
        </span>
      </div>

      {formOpen && (
        <div className="space-y-2.5 rounded-[var(--radius-card)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-3">
          <div className="flex items-center justify-between gap-2">
            <h3 className="font-medium text-[var(--color-ink-0)] text-xs">{t('dictionary.addVoiceprint')}</h3>
            <button
              type="button"
              onClick={closeAdd}
              aria-label={t('common.close')}
              className="rounded p-1 text-[var(--color-ink-2)] transition hover:bg-[var(--color-surface-2)] hover:text-[var(--color-ink-0)]"
            >
              <Icon name="close" size={12} />
            </button>
          </div>
          <div className="grid gap-2 sm:grid-cols-[minmax(0,1fr)_auto]">
            <input
              value={newName}
              onChange={(e) => setNewName(e.target.value)}
              placeholder={t('dictionary.voiceprintNamePlaceholder')}
              aria-label={t('dictionary.voiceprintName')}
              onKeyDown={(e) => {
                if (e.key === 'Enter') void addVoiceprint()
                if (e.key === 'Escape') closeAdd()
              }}
              className={INPUT_CLASS}
            />
            <Button
              size="sm"
              icon="folder"
              title={samplePath ?? t('dictionary.voiceprintPickSample')}
              onClick={() => void pickSample()}
            >
              <span className="max-w-48 truncate">
                {samplePath ? baseName(samplePath) : t('dictionary.voiceprintPickSample')}
              </span>
            </Button>
          </div>
          <div className="flex flex-wrap items-center gap-x-3 gap-y-2">
            <p className="min-w-0 flex-1 text-[0.65rem] text-[var(--color-ink-2)] leading-relaxed">
              {t('dictionary.voiceprintSampleHint')}
            </p>
            <div className="flex shrink-0 items-center gap-1.5">
              <Button
                variant="primary"
                size="sm"
                disabled={adding || !newName.trim() || !samplePath}
                onClick={() => void addVoiceprint()}
              >
                {adding ? t('history.saving') : t('dictionary.voiceprintSave')}
              </Button>
              <Button size="sm" disabled={adding} onClick={closeAdd}>
                {t('common.cancel')}
              </Button>
            </div>
          </div>
        </div>
      )}

      {prints === null ? (
        <div className="flex items-center gap-2 text-[var(--color-ink-2)] text-sm">
          <Spinner />
          {t('common.loading')}
        </div>
      ) : prints.length === 0 ? (
        <EmptyState icon="voices">{t('dictionary.voiceprintEmptyDetail')}</EmptyState>
      ) : filtered.length === 0 ? (
        <EmptyState icon="search">{t('dictionary.searchEmpty')}</EmptyState>
      ) : (
        <div className="divide-y divide-[var(--color-border-subtle)] overflow-hidden rounded-[var(--radius-card)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)]">
          {filtered.map((print) => (
            <div key={print.id} className="flex flex-wrap items-start gap-3 px-4 py-3">
              <span className="flex size-9 shrink-0 items-center justify-center rounded-full bg-[var(--color-surface-1)] text-[var(--color-ink-1)]">
                <Icon name="voices" size={16} />
              </span>
              <div className="min-w-0 flex-1">
                {editingId === print.id ? (
                  <input
                    value={nameDraft}
                    onChange={(e) => setNameDraft(e.target.value)}
                    placeholder={t('dictionary.voiceprintNamePlaceholder')}
                    aria-label={t('dictionary.renameVoiceprint')}
                    onKeyDown={(e) => {
                      if (e.key === 'Enter') void saveName()
                      if (e.key === 'Escape') setEditingId(null)
                    }}
                    className="h-8 w-full max-w-xs rounded-[var(--radius-ctl)] border border-[var(--color-accent)] bg-[var(--color-surface-1)] px-2 text-[var(--color-ink-0)] text-xs outline-none"
                  />
                ) : (
                  <div className="flex flex-wrap items-center gap-1.5">
                    <span className="font-medium text-[var(--color-ink-0)] text-sm">{print.name}</span>
                    {!print.compatible && (
                      <span className="rounded-full bg-[var(--color-warn-bg)] px-1.5 py-0.5 font-medium text-[0.6rem] text-[var(--color-warn-ink)] leading-none">
                        {t('dictionary.voiceprintOldModel')}
                      </span>
                    )}
                  </div>
                )}
                <div className="mt-1 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[0.65rem] text-[var(--color-ink-2)]">
                  <span>{t('dictionary.voiceprintMeetings', { count: print.meetings })}</span>
                  <span aria-hidden="true" className="opacity-50">
                    ·
                  </span>
                  <span>{t('dictionary.voiceprintLastHeard', { date: formatDate(print.lastHeardAt, locale) })}</span>
                </div>
              </div>
              {editingId === print.id ? (
                <div className="flex shrink-0 items-center gap-1">
                  <Button
                    size="sm"
                    icon="check"
                    disabled={saving || !nameDraft.trim()}
                    title={t('history.save')}
                    ariaLabel={t('history.save')}
                    onClick={() => void saveName()}
                  />
                  <Button
                    size="sm"
                    icon="close"
                    disabled={saving}
                    title={t('common.cancel')}
                    ariaLabel={t('common.cancel')}
                    onClick={() => setEditingId(null)}
                  />
                </div>
              ) : pendingDeleteId === print.id ? (
                <div className="flex w-full flex-wrap items-center justify-end gap-2 sm:w-auto">
                  <span className="text-[0.65rem] text-[var(--color-ink-2)]">
                    {t('dictionary.deleteVoiceprintHint')}
                  </span>
                  <Button
                    variant="danger"
                    size="sm"
                    disabled={deletingId === print.id}
                    onClick={() => void deleteOne(print.id)}
                  >
                    {deletingId === print.id ? t('history.deleting') : t('history.delete')}
                  </Button>
                  <Button size="sm" disabled={deletingId === print.id} onClick={() => setPendingDeleteId(null)}>
                    {t('common.cancel')}
                  </Button>
                </div>
              ) : (
                <div className="flex shrink-0 items-center gap-1">
                  <Button
                    size="sm"
                    variant="ghost"
                    icon="edit"
                    title={t('dictionary.renameVoiceprint')}
                    ariaLabel={t('dictionary.renameVoiceprint')}
                    onClick={() => startEdit(print)}
                  />
                  <Button
                    size="sm"
                    variant="ghost"
                    icon="trash"
                    className="hover:text-[var(--color-danger)]"
                    title={t('history.delete')}
                    ariaLabel={t('history.delete')}
                    onClick={() => {
                      setPendingDeleteId(print.id)
                      setEditingId(null)
                    }}
                  />
                </div>
              )}
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
