/**
 * Графики мониторинга.
 *  - Heartbeat: по полоске на проверку — статус (зелёный/красный) + подсказка при наведении.
 *    Цвет здесь — статус, а не категория; подпись статуса есть в карточке и в подсказке.
 *  - LatencyChart: задержка по времени, одна линия 2px, перекрестие с подсказкой,
 *    неудачные проверки — отметки на нулевой линии (у них нет задержки).
 */
import { useEffect, useMemo, useRef, useState, type KeyboardEvent, type MouseEvent } from 'react'
import { useTranslation } from 'react-i18next'
import type { MonitorSample } from '@shared/monitor-types'
import { cn } from '@/lib/cn'

const fmtTime = (ts: number, lang: string): string =>
  new Date(ts).toLocaleTimeString(lang, { hour: '2-digit', minute: '2-digit', second: '2-digit' })

export const fmtMs = (ms?: number | null): string =>
  ms === undefined || ms === null ? '—' : ms < 10 ? `${ms.toFixed(1)} ms` : `${Math.round(ms)} ms`

function Tip({ s, x, lang }: { s: MonitorSample; x: number; lang: string }): JSX.Element {
  const { t } = useTranslation()
  return (
    <div
      className="absolute bottom-full mb-1.5 z-30 -translate-x-1/2 pointer-events-none whitespace-nowrap rounded-control border border-border bg-surface px-2 py-1 text-[11px] shadow-elevate-2"
      style={{ left: x }}
    >
      <div className="text-muted tabular-nums">{fmtTime(s.ts, lang)}</div>
      <div className={cn('font-medium', s.ok ? 'text-fg' : 'text-danger')}>
        {s.ok ? `${t('monitor.ok')} · ${fmtMs(s.ms)}` : s.error ?? t('monitor.fail')}
        {s.code ? ` · ${s.code}` : ''}
      </div>
    </div>
  )
}

/** Последние `slots` проверок; пустые слоты слева — проверок ещё не было. */
export function Heartbeat({ history, slots = 60 }: { history: MonitorSample[]; slots?: number }): JSX.Element {
  const { i18n, t } = useTranslation()
  const items = history.slice(-slots)
  const pad = slots - items.length
  const [hover, setHover] = useState<number | null>(null)
  const box = useRef<HTMLDivElement>(null)
  const [tipX, setTipX] = useState(0)

  const show = (i: number, el: HTMLElement): void => {
    const b = box.current?.getBoundingClientRect()
    const r = el.getBoundingClientRect()
    setTipX(b ? r.left - b.left + r.width / 2 : 0)
    setHover(i)
  }

  return (
    <div
      ref={box}
      className="relative flex items-stretch gap-[2px] h-6"
      onMouseLeave={() => setHover(null)}
      role="img"
      aria-label={t('monitor.heartbeatLabel', { ok: items.filter((s) => s.ok).length, total: items.length })}
    >
      {Array.from({ length: pad }).map((_, i) => (
        <span key={`p${i}`} className="flex-1 min-w-[2px] max-w-[6px] rounded-full bg-surface-3/70" />
      ))}
      {items.map((s, i) => (
        <span
          key={s.ts + ':' + i}
          onMouseEnter={(e: MouseEvent<HTMLSpanElement>) => show(i, e.currentTarget)}
          className={cn(
            'flex-1 min-w-[2px] max-w-[6px] rounded-full transition-opacity',
            s.ok ? 'bg-ok' : 'bg-danger',
            hover !== null && hover !== i && 'opacity-60'
          )}
        />
      ))}
      {hover !== null && items[hover] && <Tip s={items[hover]} x={tipX} lang={i18n.language} />}
    </div>
  )
}

function niceMax(v: number): number {
  if (v <= 0) return 10
  const p = 10 ** Math.floor(Math.log10(v))
  const n = v / p
  return (n <= 1 ? 1 : n <= 2 ? 2 : n <= 5 ? 5 : 10) * p
}

export function LatencyChart({ history, height = 140 }: { history: MonitorSample[]; height?: number }): JSX.Element {
  const { t, i18n } = useTranslation()
  const box = useRef<HTMLDivElement>(null)
  const [w, setW] = useState(600)
  const [hover, setHover] = useState<number | null>(null)
  const padL = 44
  const padR = 8
  const padT = 18
  const axisH = 18
  const plotH = height - padT - axisH

  // Рисуем в пикселях контейнера, чтобы текст и линии не растягивались.
  useEffect(() => {
    const el = box.current
    if (!el) return
    const ro = new ResizeObserver(([e]) => setW(Math.max(200, Math.round(e.contentRect.width))))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])

  const max = useMemo(() => niceMax(Math.max(1, ...history.filter((s) => s.ok && s.ms !== undefined).map((s) => s.ms as number))), [history])
  const n = history.length
  const x = (i: number): number => padL + (n <= 1 ? 0 : (i / (n - 1)) * (w - padL - padR))
  const y = (ms: number): number => padT + plotH - (ms / max) * plotH

  // Линия рвётся на неудачных проверках.
  const path = useMemo(() => {
    let d = ''
    let pen = false
    history.forEach((s, i) => {
      if (s.ok && s.ms !== undefined) {
        d += `${pen ? 'L' : 'M'}${x(i).toFixed(1)},${y(s.ms).toFixed(1)}`
        pen = true
      } else pen = false
    })
    return d
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [history, w, max])

  const onMove = (e: MouseEvent<SVGSVGElement>): void => {
    if (!n) return
    const r = e.currentTarget.getBoundingClientRect()
    const px = ((e.clientX - r.left) / r.width) * w
    const i = Math.round(((px - padL) / (w - padL - padR)) * (n - 1))
    setHover(Math.max(0, Math.min(n - 1, i)))
  }

  const onKey = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (!n) return
    if (e.key === 'ArrowLeft') setHover((h) => Math.max(0, (h ?? n) - 1))
    if (e.key === 'ArrowRight') setHover((h) => Math.min(n - 1, (h ?? -1) + 1))
  }

  const ticks = [0, max / 2, max]
  const hs = hover !== null ? history[hover] : undefined

  return (
    <div ref={box} className="relative outline-none focus-visible:shadow-focus-ring rounded-control" tabIndex={0} onKeyDown={onKey} onBlur={() => setHover(null)}>
      {n < 2 ? (
        <div className="flex items-center justify-center text-xs text-muted" style={{ height }}>
          {t('monitor.notEnoughData')}
        </div>
      ) : (
        <svg width="100%" height={height} viewBox={`0 0 ${w} ${height}`} onMouseMove={onMove} onMouseLeave={() => setHover(null)} className="block">
          {ticks.map((v) => (
            <g key={v}>
              <line x1={padL} x2={w - padR} y1={y(v)} y2={y(v)} stroke="rgb(var(--border))" strokeWidth={1} />
              <text x={padL - 6} y={y(v) + 3} textAnchor="end" fontSize={10} fill="rgb(var(--muted))" className="tabular-nums">
                {Math.round(v)}
              </text>
            </g>
          ))}
          <text x={padL - 6} y={9} textAnchor="end" fontSize={10} fill="rgb(var(--muted))">
            ms
          </text>
          <text x={padL} y={height - 4} fontSize={10} fill="rgb(var(--muted))">
            {fmtTime(history[0].ts, i18n.language)}
          </text>
          <text x={w - padR} y={height - 4} fontSize={10} textAnchor="end" fill="rgb(var(--muted))">
            {fmtTime(history[n - 1].ts, i18n.language)}
          </text>
          <path d={path} fill="none" stroke="rgb(var(--accent))" strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />
          {history.map((s, i) =>
            s.ok ? null : <rect key={i} x={x(i) - 1.5} y={padT + plotH - 6} width={3} height={6} rx={1.5} fill="rgb(var(--danger))" />
          )}
          {hs && hover !== null && (
            <g>
              <line x1={x(hover)} x2={x(hover)} y1={padT} y2={padT + plotH} stroke="rgb(var(--border-strong))" strokeWidth={1} />
              {hs.ok && hs.ms !== undefined && (
                <circle cx={x(hover)} cy={y(hs.ms)} r={4} fill="rgb(var(--accent))" stroke="rgb(var(--surface))" strokeWidth={2} />
              )}
            </g>
          )}
        </svg>
      )}
      {hs && hover !== null && <Tip s={hs} x={x(hover)} lang={i18n.language} />}
    </div>
  )
}
