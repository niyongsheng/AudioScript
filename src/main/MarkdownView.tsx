import type { ReactNode } from 'react'

function stripFrontmatter(markdown: string): string {
  const lines = markdown.split(/\r?\n/)
  if (lines[0]?.trimEnd() !== '---') return markdown
  const end = lines.findIndex((line, index) => index > 0 && line.trimEnd() === '---')
  if (end < 0) return markdown
  return lines.slice(end + 1).join('\n')
}

const INLINE_PATTERNS: RegExp[] = [
  /`([^`]+)`/,
  /\*\*([^*]+)\*\*/,
  /\[([^\]]+)\]\((https?:\/\/[^\s)]+|mailto:[^\s)]+)\)/,
  /\*([^*\n]+)\*/,
  /~~([^~]+)~~/,
]

function renderInlineMatch(kind: number, match: RegExpExecArray, key: string): ReactNode {
  switch (kind) {
    case 0:
      return (
        <code
          key={key}
          className="rounded bg-[var(--color-surface-2)] px-1 py-0.5 font-mono text-[0.75em] text-[var(--color-ink-0)]"
        >
          {match[1]}
        </code>
      )
    case 1:
      return (
        <strong key={key} className="font-semibold text-[var(--color-ink-0)]">
          {renderInline(match[1], key)}
        </strong>
      )
    case 2:
      return (
        <a key={key} href={match[2]} target="_blank" rel="noreferrer" className="text-[var(--color-accent)] underline">
          {match[1]}
        </a>
      )
    case 3:
      return (
        <em key={key} className="italic">
          {renderInline(match[1], key)}
        </em>
      )
    default:
      return (
        <del key={key} className="line-through opacity-70">
          {renderInline(match[1], key)}
        </del>
      )
  }
}

function renderInline(text: string, keyPrefix: string): ReactNode[] {
  const nodes: ReactNode[] = []
  let rest = text
  let serial = 0
  while (rest.length > 0) {
    let best: { kind: number; match: RegExpExecArray } | null = null
    for (let kind = 0; kind < INLINE_PATTERNS.length; kind++) {
      const match = INLINE_PATTERNS[kind].exec(rest)
      if (match && (best === null || match.index < best.match.index)) {
        best = { kind, match }
      }
    }
    if (!best) {
      nodes.push(rest)
      break
    }
    if (best.match.index > 0) nodes.push(rest.slice(0, best.match.index))
    const key = `${keyPrefix}-${serial++}`
    nodes.push(renderInlineMatch(best.kind, best.match, key))
    rest = rest.slice(best.match.index + best.match[0].length)
  }
  return nodes
}

function parseTranscriptLine(line: string): { speaker?: string; time: string; text: string } | null {
  const speakerMatch = /^\*\*([^*]+)\*\* \[([0-9:]+)\]\s*(.*)$/.exec(line)
  if (speakerMatch && !speakerMatch[1].startsWith('[')) {
    return { speaker: speakerMatch[1], time: speakerMatch[2], text: speakerMatch[3] }
  }
  const timeMatch = /^\*\*\[([0-9:]+)\]\*\*\s*(.*)$/.exec(line)
  if (timeMatch) return { time: timeMatch[1], text: timeMatch[2] }
  return null
}

function isBlockStart(line: string): boolean {
  const trimmed = line.trim()
  if (!trimmed) return true
  if (trimmed.startsWith('```')) return true
  if (/^#{1,6}\s/.test(trimmed)) return true
  if (trimmed.startsWith('>')) return true
  if (/^([-*+]|\d+\.)\s+/.test(trimmed)) return true
  if (/^(---+|\*\*\*+|___+)$/.test(trimmed)) return true
  return parseTranscriptLine(trimmed) !== null
}

const HEADING_CLASS = [
  'first:mt-0 mt-5 mb-2 font-semibold text-[var(--color-ink-0)] text-lg',
  'first:mt-0 mt-4 mb-2 font-semibold text-[var(--color-ink-0)] text-base',
  'first:mt-0 mt-3 mb-1.5 font-semibold text-[var(--color-ink-0)] text-sm',
  'first:mt-0 mt-2 mb-1 font-semibold text-[var(--color-ink-2)] text-xs uppercase tracking-wide',
]

function headingClass(level: number): string {
  return HEADING_CLASS[Math.min(Math.max(level, 1), 4) - 1]
}

function renderBlocks(body: string): ReactNode[] {
  const lines = body.split(/\r?\n/)
  const blocks: ReactNode[] = []
  let key = 0
  let i = 0
  while (i < lines.length) {
    const line = lines[i]
    const trimmed = line.trim()
    if (!trimmed) {
      i++
      continue
    }
    const blockKey = key++
    if (trimmed.startsWith('```')) {
      const codeLines: string[] = []
      i++
      while (i < lines.length && !lines[i].trim().startsWith('```')) {
        codeLines.push(lines[i])
        i++
      }
      if (i < lines.length) i++
      blocks.push(
        <pre
          key={blockKey}
          className="my-3 overflow-auto rounded-[var(--radius-ctl)] border border-[var(--color-border-subtle)] bg-[var(--color-surface-1)] p-3 font-mono text-xs text-[var(--color-ink-1)] leading-relaxed"
        >
          <code>{codeLines.join('\n')}</code>
        </pre>,
      )
      continue
    }
    const heading = /^(#{1,6})\s+(.*)$/.exec(trimmed)
    if (heading) {
      blocks.push(
        <div key={blockKey} className={headingClass(heading[1].length)}>
          {renderInline(heading[2], `h${blockKey}`)}
        </div>,
      )
      i++
      continue
    }
    if (/^(---+|\*\*\*+|___+)$/.test(trimmed)) {
      blocks.push(<hr key={blockKey} className="my-3 border-[var(--color-border-subtle)]" />)
      i++
      continue
    }
    if (trimmed.startsWith('>')) {
      const quoteLines: { id: string; text: string }[] = []
      while (i < lines.length && lines[i].trim().startsWith('>')) {
        quoteLines.push({
          id: `${blockKey}-q${quoteLines.length}`,
          text: lines[i].trim().replace(/^>\s?/, ''),
        })
        i++
      }
      blocks.push(
        <blockquote
          key={blockKey}
          className="my-1.5 border-[var(--color-accent)] border-s-2 ps-3 text-[0.82rem] text-[var(--color-ink-1)] leading-relaxed"
        >
          {quoteLines.map((quote) => (
            <p key={quote.id}>{renderInline(quote.text, quote.id)}</p>
          ))}
        </blockquote>,
      )
      continue
    }
    if (/^\s*([-*+])\s+/.test(line)) {
      const items: { id: string; text: string }[] = []
      while (i < lines.length && /^\s*([-*+])\s+/.test(lines[i])) {
        items.push({
          id: `${blockKey}-li${items.length}`,
          text: lines[i].trim().replace(/^[-*+]\s+/, ''),
        })
        i++
      }
      blocks.push(
        <ul key={blockKey} className="my-2 list-disc space-y-1 ps-5 text-sm text-[var(--color-ink-0)]">
          {items.map((item) => (
            <li key={item.id}>{renderInline(item.text, item.id)}</li>
          ))}
        </ul>,
      )
      continue
    }
    if (/^\s*\d+\.\s+/.test(line)) {
      const items: { id: string; text: string }[] = []
      while (i < lines.length && /^\s*\d+\.\s+/.test(lines[i])) {
        items.push({
          id: `${blockKey}-oli${items.length}`,
          text: lines[i].trim().replace(/^\d+\.\s+/, ''),
        })
        i++
      }
      blocks.push(
        <ol key={blockKey} className="my-2 list-decimal space-y-1 ps-5 text-sm text-[var(--color-ink-0)]">
          {items.map((item) => (
            <li key={item.id}>{renderInline(item.text, item.id)}</li>
          ))}
        </ol>,
      )
      continue
    }
    const transcript = parseTranscriptLine(trimmed)
    if (transcript) {
      blocks.push(
        <div key={blockKey} className="flex items-baseline gap-2.5 py-1.5">
          <span className="shrink-0 rounded-[var(--radius-ctl)] bg-[var(--color-surface-2)] px-1.5 py-0.5 font-mono text-[0.65rem] text-[var(--color-ink-2)] tabular-nums">
            {transcript.time}
          </span>
          {transcript.speaker && (
            <span className="shrink-0 font-semibold text-[var(--color-accent)] text-xs">{transcript.speaker}</span>
          )}
          <span className="min-w-0 whitespace-pre-wrap break-words text-[var(--color-ink-0)] text-sm leading-relaxed">
            {renderInline(transcript.text, `${blockKey}-t`)}
          </span>
        </div>,
      )
      i++
      continue
    }
    const paragraph: { id: string; text: string }[] = [{ id: `${blockKey}-p0`, text: trimmed }]
    i++
    while (i < lines.length && !isBlockStart(lines[i])) {
      const next = lines[i].trim()
      if (next) paragraph.push({ id: `${blockKey}-p${paragraph.length}`, text: next })
      i++
    }
    blocks.push(
      <p key={blockKey} className="my-1.5 text-[var(--color-ink-0)] text-sm leading-relaxed">
        {paragraph.map((part, position) => (
          <span key={part.id}>
            {position > 0 && <br />}
            {renderInline(part.text, part.id)}
          </span>
        ))}
      </p>,
    )
  }
  return blocks
}

interface Props {
  markdown: string
}

export function MarkdownView({ markdown }: Props) {
  return <div>{renderBlocks(stripFrontmatter(markdown))}</div>
}
