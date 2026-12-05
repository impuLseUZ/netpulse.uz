/**
 * Текст ответа с подсветкой JSON и поиском по совпадениям.
 * Подсветка — на регулярке поверх уже отформатированного JSON (не парсер),
 * для очень больших тел отключается, чтобы не плодить десятки тысяч узлов.
 */
import { useEffect, useMemo, useRef, type ReactNode } from 'react'
import { cn } from '@/lib/cn'

interface Segment {
  text: string
  cls: string
}

const HIGHLIGHT_LIMIT = 150_000
const MATCH_LIMIT = 2000

const TOKEN = /("(?:\\.|[^"\\])*")(\s*:)?|\b(true|false|null)\b|(-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?)/g

function highlightJson(text: string): Segment[] {
  const out: Segment[] = []
  let last = 0
  for (const m of text.matchAll(TOKEN)) {
    const at = m.index ?? 0
    if (at > last) out.push({ text: text.slice(last, at), cls: 'text-muted' })
    if (m[1] !== undefined) {
      out.push({ text: m[1], cls: m[2] !== undefined ? 'text-sky-500 dark:text-sky-400' : 'text-emerald-600 dark:text-emerald-400' })
      if (m[2]) out.push({ text: m[2], cls: 'text-muted' })
    } else if (m[3] !== undefined) out.push({ text: m[3], cls: 'text-violet-500 dark:text-violet-400' })
    else out.push({ text: m[0], cls: 'text-amber-600 dark:text-amber-400' })
    last = at + m[0].length
  }
  if (last < text.length) out.push({ text: text.slice(last), cls: 'text-muted' })
  return out
}

/** Диапазоны совпадений (без учёта регистра). */
export function findMatches(text: string, query: string): [number, number][] {
  if (!query) return []
  const hay = text.toLowerCase()
  const needle = query.toLowerCase()
  const out: [number, number][] = []
  let i = hay.indexOf(needle)
  while (i >= 0 && out.length < MATCH_LIMIT) {
    out.push([i, i + needle.length])
    i = hay.indexOf(needle, i + needle.length)
  }
  return out
}

export function BodyViewer({
  text,
  json,
  wrap,
  matches,
  current
}: {
  text: string
  json: boolean
  wrap: boolean
  matches: [number, number][]
  current: number
}): JSX.Element {
  const ref = useRef<HTMLPreElement>(null)
  const segments = useMemo<Segment[]>(
    () => (json && text.length <= HIGHLIGHT_LIMIT ? highlightJson(text) : [{ text, cls: '' }]),
    [text, json]
  )

  const nodes = useMemo(() => {
    const out: ReactNode[] = []
    let pos = 0
    let mi = 0
    let key = 0
    for (const seg of segments) {
      const segEnd = pos + seg.text.length
      let cursor = pos
      while (mi < matches.length && matches[mi][0] < segEnd) {
        const [ms, me] = matches[mi]
        const s = Math.max(ms, cursor)
        const e = Math.min(me, segEnd)
        if (s > cursor) out.push(<span key={key++} className={seg.cls}>{seg.text.slice(cursor - pos, s - pos)}</span>)
        out.push(
          <mark
            key={key++}
            data-m={mi}
            className={cn('rounded-sm text-fg', mi === current ? 'bg-accent/60 ring-1 ring-accent' : 'bg-warn/35')}
          >
            {seg.text.slice(s - pos, e - pos)}
          </mark>
        )
        cursor = e
        if (me <= segEnd) mi++
        else break
      }
      if (cursor < segEnd) out.push(<span key={key++} className={seg.cls}>{seg.text.slice(cursor - pos)}</span>)
      pos = segEnd
    }
    return out
  }, [segments, matches, current])

  useEffect(() => {
    ref.current?.querySelector(`mark[data-m="${current}"]`)?.scrollIntoView({ block: 'center', inline: 'nearest' })
  }, [current, matches])

  return (
    <pre
      ref={ref}
      className={cn(
        'text-xs font-mono leading-relaxed text-fg select-text p-3',
        wrap ? 'whitespace-pre-wrap break-all' : 'whitespace-pre'
      )}
    >
      {nodes}
    </pre>
  )
}
