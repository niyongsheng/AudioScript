import { useCallback, useEffect, useMemo, useState } from 'react'
import { useStore } from '@/main/store'
import { useI18n } from '@/shared/i18n'
import { formatCmdError, glossaryDelete, glossaryList, glossaryUpsert } from '@/shared/ipc'
import type { GlossaryTerm } from '@/shared/types'
import { Button } from '@/ui/Button'
import { cn } from '@/ui/cn'
import { EmptyState } from '@/ui/EmptyState'
import { Icon } from '@/ui/Icon'
import { Select } from '@/ui/Select'
import { Spinner } from '@/ui/Spinner'
import { Switch } from '@/ui/Switch'

const INPUT_CLASS =
  'h-8 w-full rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)] px-2 text-[var(--color-ink-0)] text-xs outline-none focus:border-[var(--color-accent)]'

function directionLabel(term: { sourceLang: string; targetLang: string }): string {
  return `${term.sourceLang} → ${term.targetLang}`
}

export function GlossaryDictionary() {
  const { sourceLang, targetLang, setError } = useStore()
  const { t } = useI18n()
  const [terms, setTerms] = useState<GlossaryTerm[] | null>(null)
  const [query, setQuery] = useState('')
  const [direction, setDirection] = useState('all')
  const [formOpen, setFormOpen] = useState(false)
  const [editing, setEditing] = useState<GlossaryTerm | null>(null)
  const [source, setSource] = useState('')
  const [target, setTarget] = useState('')
  const [sourceLangInput, setSourceLangInput] = useState('')
  const [targetLangInput, setTargetLangInput] = useState('')
  const [note, setNote] = useState('')
  const [caseSensitive, setCaseSensitive] = useState(false)
  const [enabled, setEnabled] = useState(true)
  const [saving, setSaving] = useState(false)
  const [busyId, setBusyId] = useState<string | null>(null)
  const [pendingDeleteId, setPendingDeleteId] = useState<string | null>(null)

  const load = useCallback(async () => {
    try {
      setTerms(await glossaryList())
    } catch (e) {
      setTerms([])
      setError(formatCmdError(e))
    }
  }, [setError])

  useEffect(() => {
    void load()
  }, [load])

  const directionOptions = useMemo(() => {
    const seen = new Set<string>()
    for (const term of terms ?? []) {
      seen.add(`${term.sourceLang}>${term.targetLang}`)
    }
    return [
      { value: 'all', label: t('dictionary.glossaryAllDirections') },
      ...[...seen].sort().map((value) => ({ value, label: value.replace('>', ' → ') })),
    ]
  }, [terms, t])

  const visibleTerms = useMemo(() => {
    const needle = query.trim().toLowerCase()
    return (terms ?? []).filter((term) => {
      if (direction !== 'all' && `${term.sourceLang}>${term.targetLang}` !== direction) return false
      if (!needle) return true
      return [term.source, term.target, term.note ?? ''].some((value) => value.toLowerCase().includes(needle))
    })
  }, [terms, query, direction])

  function openAdd() {
    setEditing(null)
    setSource('')
    setTarget('')
    setSourceLangInput(sourceLang)
    setTargetLangInput(targetLang)
    setNote('')
    setCaseSensitive(false)
    setEnabled(true)
    setFormOpen(true)
    setPendingDeleteId(null)
  }

  function openEdit(term: GlossaryTerm) {
    setEditing(term)
    setSource(term.source)
    setTarget(term.target)
    setSourceLangInput(term.sourceLang)
    setTargetLangInput(term.targetLang)
    setNote(term.note ?? '')
    setCaseSensitive(term.caseSensitive ?? false)
    setEnabled(term.enabled)
    setFormOpen(true)
    setPendingDeleteId(null)
  }

  function closeForm() {
    setFormOpen(false)
    setEditing(null)
  }

  async function saveTerm() {
    if (saving) return
    const src = source.trim()
    const tgt = target.trim()
    const sl = sourceLangInput.trim()
    const tl = targetLangInput.trim()
    if (!src || !tgt || !sl || !tl) return
    setSaving(true)
    try {
      const list = await glossaryUpsert({
        id: editing?.id,
        source: src,
        target: tgt,
        sourceLang: sl,
        targetLang: tl,
        note: note.trim() || undefined,
        enabled,
        caseSensitive,
      })
      setTerms(list)
      closeForm()
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setSaving(false)
    }
  }

  async function toggleEnabled(term: GlossaryTerm) {
    if (busyId) return
    setBusyId(term.id)
    try {
      setTerms(
        await glossaryUpsert({
          id: term.id,
          source: term.source,
          target: term.target,
          sourceLang: term.sourceLang,
          targetLang: term.targetLang,
          note: term.note,
          enabled: !term.enabled,
          caseSensitive: term.caseSensitive ?? false,
        }),
      )
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setBusyId(null)
    }
  }

  async function deleteTerm(id: string) {
    if (busyId) return
    setBusyId(id)
    try {
      setTerms(await glossaryDelete(id))
      setPendingDeleteId(null)
      if (editing?.id === id) closeForm()
    } catch (e) {
      setError(formatCmdError(e))
    } finally {
      setBusyId(null)
    }
  }

  const canSave = !saving && !!source.trim() && !!target.trim() && !!sourceLangInput.trim() && !!targetLangInput.trim()

  return (
    <div className="space-y-4">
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
            placeholder={t('dictionary.glossarySearchPlaceholder')}
            aria-label={t('dictionary.glossarySearchPlaceholder')}
            className="h-8 w-56 rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] ps-8 pe-2.5 text-[var(--color-ink-0)] text-xs outline-none transition placeholder:text-[var(--color-ink-2)] focus:border-[var(--color-accent)]"
          />
        </div>
        <Select
          label={t('dictionary.glossaryDirection')}
          value={direction}
          options={directionOptions}
          onChange={setDirection}
          variant="compact"
        />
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
          onClick={() => (formOpen ? closeForm() : openAdd())}
        >
          {t('dictionary.glossaryAdd')}
        </Button>
        <span className="ms-auto rounded-full border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] px-2.5 py-1 font-mono text-[var(--color-ink-2)] text-[0.65rem]">
          {t('dictionary.glossaryCount', { count: visibleTerms.length })}
        </span>
      </div>

      {formOpen && (
        <div className="space-y-2.5 rounded-[var(--radius-card)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-3">
          <div className="flex items-center justify-between gap-2">
            <h3 className="font-medium text-[var(--color-ink-0)] text-xs">
              {editing ? t('dictionary.glossaryEdit') : t('dictionary.glossaryAdd')}
            </h3>
            <button
              type="button"
              onClick={closeForm}
              aria-label={t('common.close')}
              className="rounded p-1 text-[var(--color-ink-2)] transition hover:bg-[var(--color-surface-2)] hover:text-[var(--color-ink-0)]"
            >
              <Icon name="close" size={12} />
            </button>
          </div>
          <div className="grid gap-2 sm:grid-cols-2">
            <input
              value={source}
              onChange={(e) => setSource(e.target.value)}
              placeholder={t('dictionary.glossarySource')}
              aria-label={t('dictionary.glossarySource')}
              className={INPUT_CLASS}
            />
            <input
              value={target}
              onChange={(e) => setTarget(e.target.value)}
              placeholder={t('dictionary.glossaryTarget')}
              aria-label={t('dictionary.glossaryTarget')}
              className={INPUT_CLASS}
            />
          </div>
          <div className="grid gap-2 sm:grid-cols-[5rem_5rem_minmax(0,1fr)]">
            <input
              value={sourceLangInput}
              onChange={(e) => setSourceLangInput(e.target.value)}
              placeholder="en"
              title={t('dictionary.glossarySourceLang')}
              aria-label={t('dictionary.glossarySourceLang')}
              className={INPUT_CLASS}
            />
            <input
              value={targetLangInput}
              onChange={(e) => setTargetLangInput(e.target.value)}
              placeholder="zh"
              title={t('dictionary.glossaryTargetLang')}
              aria-label={t('dictionary.glossaryTargetLang')}
              className={INPUT_CLASS}
            />
            <input
              value={note}
              onChange={(e) => setNote(e.target.value)}
              placeholder={t('dictionary.glossaryNote')}
              aria-label={t('dictionary.glossaryNote')}
              className={INPUT_CLASS}
            />
          </div>
          <div className="flex flex-wrap items-center gap-x-4 gap-y-2">
            <div className="inline-flex items-center gap-1.5 text-[var(--color-ink-1)] text-xs">
              <Switch
                label={t('dictionary.glossaryCaseSensitive')}
                checked={caseSensitive}
                onChange={setCaseSensitive}
              />
              <span>{t('dictionary.glossaryCaseSensitive')}</span>
            </div>
            <div className="inline-flex items-center gap-1.5 text-[var(--color-ink-1)] text-xs">
              <Switch label={t('dictionary.glossaryEnabled')} checked={enabled} onChange={setEnabled} />
              <span>{t('dictionary.glossaryEnabled')}</span>
            </div>
            <div className="ms-auto flex items-center gap-1.5">
              <Button variant="primary" size="sm" disabled={!canSave} onClick={() => void saveTerm()}>
                {saving ? t('history.saving') : t('dictionary.glossarySave')}
              </Button>
              <Button size="sm" disabled={saving} onClick={closeForm}>
                {t('common.cancel')}
              </Button>
            </div>
          </div>
        </div>
      )}

      {terms === null ? (
        <div className="flex items-center gap-2 text-[var(--color-ink-2)] text-sm">
          <Spinner />
          {t('common.loading')}
        </div>
      ) : terms.length === 0 ? (
        <EmptyState icon="book">{t('dictionary.glossaryEmptyDetail')}</EmptyState>
      ) : visibleTerms.length === 0 ? (
        <EmptyState icon="search">{t('dictionary.searchEmpty')}</EmptyState>
      ) : (
        <div className="divide-y divide-[var(--color-border-subtle)] overflow-hidden rounded-[var(--radius-card)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-0)]">
          {visibleTerms.map((term) => (
            <div
              key={term.id}
              className={cn('flex flex-wrap items-start gap-3 px-4 py-3', !term.enabled && 'opacity-60')}
            >
              <div className="min-w-0 flex-1">
                <div className="flex flex-wrap items-center gap-x-2 gap-y-1">
                  <span className="break-words font-medium text-[var(--color-ink-0)] text-sm">{term.source}</span>
                  <Icon name="arrowRight" size={11} className="shrink-0 text-[var(--color-ink-2)]" />
                  <span className="break-words text-[var(--color-ink-1)] text-sm">{term.target}</span>
                  <span className="rounded-full border border-[var(--color-border-subtle)] px-1.5 py-0.5 font-mono text-[0.6rem] text-[var(--color-ink-2)] leading-none">
                    {directionLabel(term)}
                  </span>
                </div>
                {term.note && (
                  <p className="mt-1 text-[var(--color-ink-2)] text-[0.7rem] leading-relaxed">{term.note}</p>
                )}
              </div>
              <div className="flex shrink-0 items-start gap-2">
                <Switch
                  label={t('dictionary.glossaryEnabled')}
                  checked={term.enabled}
                  disabled={busyId === term.id}
                  onChange={() => void toggleEnabled(term)}
                />
                {pendingDeleteId === term.id ? (
                  <div className="flex items-center gap-1.5">
                    <span className="hidden text-[0.65rem] text-[var(--color-ink-2)] sm:inline">
                      {t('dictionary.glossaryDeleteConfirm')}
                    </span>
                    <Button
                      variant="danger"
                      size="sm"
                      disabled={busyId === term.id}
                      onClick={() => void deleteTerm(term.id)}
                    >
                      {busyId === term.id ? t('history.deleting') : t('history.delete')}
                    </Button>
                    <Button size="sm" disabled={busyId === term.id} onClick={() => setPendingDeleteId(null)}>
                      {t('common.cancel')}
                    </Button>
                  </div>
                ) : (
                  <>
                    <Button
                      size="sm"
                      variant="ghost"
                      icon="edit"
                      title={t('dictionary.glossaryEdit')}
                      ariaLabel={t('dictionary.glossaryEdit')}
                      onClick={() => openEdit(term)}
                    />
                    <Button
                      size="sm"
                      variant="ghost"
                      icon="trash"
                      className="hover:text-[var(--color-danger)]"
                      title={t('history.delete')}
                      ariaLabel={t('history.delete')}
                      onClick={() => {
                        setPendingDeleteId(term.id)
                        setFormOpen(false)
                      }}
                    />
                  </>
                )}
              </div>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}
