/** Карточка цели: статус, задержка, доступность, полоса проверок; раскрывается в подробности. */
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  ChevronDown,
  CircleAlert,
  CircleCheck,
  CircleDashed,
  CirclePause,
  Pause,
  Pencil,
  Play,
  RefreshCw,
  Trash2
} from 'lucide-react'
import type { Health, MonitorView } from '@shared/monitor-types'
import { cn } from '@/lib/cn'
import { avgLatency, uptimePercent, useMonitorStore } from '@/store/monitor'
import { fmtMs, Heartbeat, LatencyChart } from './charts'

const HEALTH: Record<Health, { icon: typeof CircleCheck; cls: string }> = {
  up: { icon: CircleCheck, cls: 'text-ok' },
  down: { icon: CircleAlert, cls: 'text-danger' },
  unknown: { icon: CircleDashed, cls: 'text-muted' },
  paused: { icon: CirclePause, cls: 'text-muted' }
}

function duration(ms: number, t: (k: string, o?: Record<string, unknown>) => string): string {
  const s = Math.max(0, Math.round(ms / 1000))
  if (s < 60) return t('monitor.dur.s', { n: s })
  const m = Math.round(s / 60)
  if (m < 60) return t('monitor.dur.m', { n: m })
  const h = Math.floor(m / 60)
  if (h < 24) return t('monitor.dur.h', { n: h, m: m % 60 })
  return t('monitor.dur.d', { n: Math.floor(h / 24), h: h % 24 })
}

export function targetLabel(v: MonitorView): string {
  const t = v.target
  return t.kind === 'tcp' ? `${t.target}:${t.port}` : t.target
}

function Stat({ label, value }: { label: string; value: string }): JSX.Element {
  return (
    <div className="min-w-0">
      <div className="text-[10px] uppercase tracking-wider text-muted">{label}</div>
      <div className="text-sm font-medium text-fg truncate">{value}</div>
    </div>
  )
}

export function MonitorCard({ v, onEdit }: { v: MonitorView; onEdit: () => void }): JSX.Element {
  const { t, i18n } = useTranslation()
  const { checkNow, setEnabled, remove } = useMonitorStore()
  const [open, setOpen] = useState(false)
  const [checking, setChecking] = useState(false)
  const [confirmDel, setConfirmDel] = useState(false)
  const h = HEALTH[v.live.health]
  const last = v.live.history[v.live.history.length - 1]
  const up = uptimePercent(v)
  const avg = avgLatency(v)
  const paused = v.live.health === 'paused'

  const doCheck = async (): Promise<void> => {
    setChecking(true)
    await checkNow(v.target.id)
    setChecking(false)
  }

  return (
    <div className={cn('rounded-card border bg-surface', v.live.health === 'down' ? 'border-danger/50' : 'border-border')}>
      <div className="p-4 space-y-3">
        <div className="flex items-start gap-3">
          <h.icon size={20} className={cn('shrink-0 mt-0.5', h.cls)} aria-hidden />
          <div className="min-w-0 flex-1">
            <div className="flex items-center gap-2 flex-wrap">
              <span className="text-sm font-semibold truncate">{v.target.name}</span>
              <span className={cn('text-xs font-medium', h.cls)}>{t(`monitor.health.${v.live.health}`)}</span>
              {v.live.health !== 'unknown' && !paused && (
                <span className="text-[11px] text-muted">· {duration(Date.now() - v.live.since, t)}</span>
              )}
            </div>
            <div className="text-[11px] text-muted font-mono truncate mt-0.5">
              <span className="uppercase font-sans font-medium mr-1.5">{v.target.kind}</span>
              {targetLabel(v)}
            </div>
          </div>
          <div className="flex items-center gap-0.5 shrink-0">
            <button
              onClick={() => void doCheck()}
              disabled={checking}
              title={t('monitor.checkNow')}
              aria-label={t('monitor.checkNow')}
              className="p-1.5 rounded text-muted hover:text-fg hover:bg-surface-2 disabled:opacity-50"
            >
              <RefreshCw size={14} className={cn(checking && 'animate-spin')} />
            </button>
            <button
              onClick={() => void setEnabled(v.target.id, paused)}
              title={paused ? t('monitor.resume') : t('monitor.pause')}
              aria-label={paused ? t('monitor.resume') : t('monitor.pause')}
              className="p-1.5 rounded text-muted hover:text-fg hover:bg-surface-2"
            >
              {paused ? <Play size={14} /> : <Pause size={14} />}
            </button>
            <button onClick={onEdit} title={t('monitor.edit')} aria-label={t('monitor.edit')} className="p-1.5 rounded text-muted hover:text-fg hover:bg-surface-2">
              <Pencil size={14} />
            </button>
            {confirmDel ? (
              <button onClick={() => void remove(v.target.id)} onBlur={() => setConfirmDel(false)} autoFocus className="px-2 py-1 rounded text-[11px] text-danger hover:bg-danger/10">
                {t('monitor.confirmDelete')}
              </button>
            ) : (
              <button onClick={() => setConfirmDel(true)} title={t('monitor.delete')} aria-label={t('monitor.delete')} className="p-1.5 rounded text-muted hover:text-danger hover:bg-surface-2">
                <Trash2 size={14} />
              </button>
            )}
          </div>
        </div>

        <div className="grid grid-cols-3 gap-3">
          <Stat label={t('monitor.latency')} value={last?.ok ? fmtMs(last.ms) : '—'} />
          <Stat label={t('monitor.avg')} value={fmtMs(avg)} />
          <Stat label={t('monitor.uptime')} value={up === null ? '—' : `${up >= 99.95 ? '100' : up.toFixed(1)}%`} />
        </div>

        <Heartbeat history={v.live.history} />

        {v.live.health === 'down' && last?.error && <p className="text-[11px] text-danger">{last.error}</p>}

        <button
          onClick={() => setOpen((o) => !o)}
          aria-expanded={open}
          className="flex items-center gap-1 text-[11px] text-muted hover:text-fg"
        >
          <ChevronDown size={12} className={cn('transition-transform', open && 'rotate-180')} />
          {open ? t('monitor.less') : t('monitor.more')}
          <span className="ml-1">· {t('monitor.every', { interval: duration(v.target.intervalSec * 1000, t) })}</span>
        </button>
      </div>

      {open && (
        <div className="border-t border-border p-4 space-y-4">
          <LatencyChart history={v.live.history} />
          <div className="space-y-4">
            <div>
              <div className="text-[11px] font-medium text-muted mb-1.5">{t('monitor.events')}</div>
              {v.live.events.length ? (
                <ul className="space-y-1 text-xs">
                  {[...v.live.events].reverse().slice(0, 8).map((e, i) => (
                    <li key={i} className="flex items-center gap-2">
                      {e.health === 'down' ? <CircleAlert size={12} className="text-danger" /> : <CircleCheck size={12} className="text-ok" />}
                      <span className="tabular-nums text-muted">{new Date(e.ts).toLocaleString(i18n.language)}</span>
                      <span>{t(`monitor.health.${e.health}`)}</span>
                      {e.error && <span className="text-muted truncate">· {e.error}</span>}
                    </li>
                  ))}
                </ul>
              ) : (
                <p className="text-xs text-muted">{t('monitor.noEvents')}</p>
              )}
            </div>
            <div>
              <div className="text-[11px] font-medium text-muted mb-1.5">{t('monitor.recent')}</div>
              <table className="w-full text-xs">
                <tbody>
                  {[...v.live.history].reverse().slice(0, 8).map((s, i) => (
                    <tr key={i} className="border-b border-border/50 last:border-b-0">
                      <td className="py-1 pr-2 tabular-nums text-muted whitespace-nowrap">{new Date(s.ts).toLocaleTimeString(i18n.language)}</td>
                      <td className={cn('py-1 pr-2 whitespace-nowrap', s.ok ? 'text-ok' : 'text-danger')}>{s.ok ? t('monitor.ok') : t('monitor.fail')}</td>
                      <td className="py-1 tabular-nums text-right text-fg truncate">{s.ok ? fmtMs(s.ms) : s.error}</td>
                    </tr>
                  ))}
                </tbody>
              </table>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
