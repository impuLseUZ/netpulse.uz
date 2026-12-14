/**
 * TracerPage — страница трассировки маршрута (Модуль 2).
 *
 * v2: убран график (заменён inline-баром задержки), улучшена таблица,
 * добавлены: пустое состояние, индикатор мониторинга, копирование IP,
 * экспорт в CSV, подсветка строк с потерями, счётчик пакетов.
 */

import { useEffect, useCallback, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Play, Square, Download, Route, CheckCircle2, AlertTriangle, Info, TrendingUp, CircleCheck } from 'lucide-react'
import { useTracerStore } from '@/store/tracer'
import { Button, Input, CopyButton, EmptyState, PulseTrace, MetricSecondary, TableShell, Table, THead, TH } from '@/components/ui'
import type { TraceHop } from '@shared/trace-types'
import type { IpInfo } from '@shared/iplocation-types'
import { Flag } from '@/components/iplocation/geo'
import { analyzeRoute, MIN_SAMPLES, type Finding } from '@/components/tracer/analysis'
import { download, fileSafe, ts } from '@/lib/export'

// ── Утилиты ───────────────────────────────────────────────────────────────────

function fmtMs(v: number | undefined): string {
  return v == null ? '—' : `${v}`
}

function fmtLoss(v: number): string {
  return `${v}%`
}

/** Экспортирует таблицу хопов в CSV и скачивает. */
function exportCsv(hops: TraceHop[], target: string, net: Record<string, IpInfo>): void {
  const header = ['#', 'IP', 'Hostname', 'ASN', 'Country', 'Loss%', 'Last(ms)', 'Avg(ms)', 'Min(ms)', 'Max(ms)', 'Jitter(ms)', 'StDev(ms)', 'Sent', 'Received']
  const q = (v: string): string => (/[",\n]/.test(v) ? `"${v.replace(/"/g, '""')}"` : v)
  const lines = hops.map((h) => {
    const n = h.ip ? net[h.ip] : undefined
    const asn = n?.asn ? `AS${n.asn.number} ${n.asn.organization ?? ''}`.trim() : ''
    return [h.hop, h.ip ?? '', q(h.hostname ?? ''), q(asn), n?.geo?.countryCode ?? '', h.lossPercent, h.lastMs ?? '', h.avg ?? '', h.min ?? '', h.max ?? '', h.jitter ?? '', h.stdev ?? '', h.sent, h.received].join(',')
  })
  const csv = [header.join(','), ...lines].join('\n')
  void download(`netpulse-trace-${fileSafe(target)}-${ts()}.csv`, csv, 'text/csv')
}

// ── Компонент: inline-бар задержки ────────────────────────────────────────────

/**
 * Горизонтальный бар, визуально показывающий задержку относительно max по всей трассе.
 * Цвет: зелёный <50ms, жёлтый <150ms, красный >150ms.
 */
function LatencyBar({ ms, maxMs }: { ms: number | undefined; maxMs: number }): JSX.Element {
  if (ms == null || maxMs === 0) {
    return <div className="w-16 h-1.5 rounded-full bg-surface-2" />
  }
  const pct = Math.min((ms / maxMs) * 100, 100)
  const color = ms < 50 ? 'bg-ok' : ms < 150 ? 'bg-warn' : 'bg-danger'
  return (
    <div className="w-16 h-1.5 rounded-full bg-surface-2 overflow-hidden">
      <div className={`h-full rounded-full ${color} transition-[width] duration-300 ease-out`} style={{ width: `${pct}%` }} />
    </div>
  )
}

// ── Компонент: строка хопа ────────────────────────────────────────────────────

function HopRow({ hop, maxMs, net }: { hop: TraceHop; maxMs: number; net?: IpInfo }): JSX.Element {
  const { t } = useTranslation()

  const isNoReply = !hop.ip
  const hasLoss = hop.lossPercent > 0
  const isBadLoss = hop.lossPercent >= 50

  const lossCls = isBadLoss ? 'text-danger font-semibold' : hasLoss ? 'text-warn' : 'text-muted'
  const rowCls = isBadLoss ? 'border-t border-border bg-danger/5' : 'border-t border-border hover:bg-surface-2/60 transition-colors'

  return (
    <tr className={rowCls}>
      <td className="px-3 py-2 text-muted text-xs w-8">{hop.hop}</td>

      <td className="px-3 py-2">
        {isNoReply ? (
          <span className="text-muted text-sm">{t('tracer.noReply')}</span>
        ) : (
          <div className="flex items-center gap-2 min-w-0">
            <span className="font-mono text-sm">{hop.ip}</span>
            {hop.hostname && <span className="text-muted text-xs truncate max-w-[200px]">· {hop.hostname}</span>}
            <CopyButton value={hop.ip!} className="opacity-0 group-hover:opacity-100 ml-auto shrink-0" size={12} />
          </div>
        )}
      </td>

      <td className="px-3 py-2 max-w-[200px]">
        {net?.asn || net?.geo?.countryCode ? (
          <div className="flex items-center gap-1.5 min-w-0 text-xs" title={net.asn ? `AS${net.asn.number} ${net.asn.organization ?? ''}` : undefined}>
            {net.geo?.countryCode && <Flag code={net.geo.countryCode} className="w-4" />}
            <span className="truncate text-muted">{net.asn ? `AS${net.asn.number} ${net.asn.organization ?? ''}` : net.geo?.countryCode}</span>
          </div>
        ) : (
          <span className="text-muted text-xs">—</span>
        )}
      </td>

      <td className={`px-3 py-2 text-right text-sm font-mono tabular-nums ${lossCls}`}>{fmtLoss(hop.lossPercent)}</td>

      <td className="px-3 py-2">
        <LatencyBar ms={hop.lastMs} maxMs={maxMs} />
      </td>

      <td className="px-3 py-2 text-right font-mono tabular-nums text-sm">{fmtMs(hop.lastMs)}</td>
      <td className="px-3 py-2 text-right font-mono tabular-nums text-sm text-muted">{fmtMs(hop.avg)}</td>
      <td className="px-3 py-2 text-right font-mono tabular-nums text-sm text-muted">{fmtMs(hop.min)}</td>
      <td className="px-3 py-2 text-right font-mono tabular-nums text-sm text-muted">{fmtMs(hop.max)}</td>
      <td className="px-3 py-2 text-right font-mono tabular-nums text-sm text-muted">{fmtMs(hop.jitter)}</td>
      <td className="px-3 py-2 text-right font-mono tabular-nums text-sm text-muted">{fmtMs(hop.stdev)}</td>

      <td className="px-3 py-2 text-right text-xs font-mono tabular-nums text-muted">{isNoReply ? '—' : `${hop.received}/${hop.sent}`}</td>
    </tr>
  )
}

// ── Главный компонент ─────────────────────────────────────────────────────────

export function TracerPage(): JSX.Element {
  const { t } = useTranslation()
  const { target, running, method, resolvedIp, hops, error, lastUpdated, setTarget, start, stop } = useTracerStore()

  // Останавливаем мониторинг при уходе со страницы
  useEffect(() => {
    return () => {
      if (useTracerStore.getState().running) {
        void useTracerStore.getState().stop()
      }
    }
  }, [])

  const handleStart = useCallback(() => void start(), [start])
  const handleStop = useCallback(() => void stop(), [stop])

  // Максимальная задержка по всем хопам (для нормализации баров)
  const maxMs = hops.reduce((m, h) => (h.lastMs != null ? Math.max(m, h.lastMs) : m), 0)

  // Статистика по трассе
  const totalHops = hops.filter((h) => h.ip).length
  const hopsWithLoss = hops.filter((h) => h.ip && h.lossPercent > 0).length
  const lastHop = hops[hops.length - 1]

  const hasResults = hops.length > 0

  // Провайдер и страна хопов — из офлайн-баз IP-локации (без сети, без PTR).
  const [net, setNet] = useState<Record<string, IpInfo>>({})
  const ipKey = hops.map((h) => h.ip ?? '').join(',')
  useEffect(() => {
    const ips = [...new Set(hops.map((h) => h.ip).filter((ip): ip is string => !!ip && !net[ip]))]
    if (!ips.length || !window.netpulse.iplocation) return
    let alive = true
    void window.netpulse.iplocation.lookup({ targets: ips, ptr: false }).then((res) => {
      if (!alive || !res.ok) return
      const add: Record<string, IpInfo> = {}
      for (const it of res.data) for (const ip of it.ips) add[ip.ip] = ip
      setNet((prev) => ({ ...prev, ...add }))
    })
    return () => {
      alive = false
    }
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [ipKey])

  const findings = useMemo(() => analyzeRoute(hops), [hops])
  const describeHop = (h: TraceHop): string => {
    const n = h.ip ? net[h.ip] : undefined
    const org = n?.asn?.organization ? ` (${n.asn.organization})` : ''
    return `#${h.hop} ${h.hostname ?? h.ip ?? ''}${org}`
  }
  const findingView = (f: Finding): { icon: typeof Info; tone: string; text: string } => {
    switch (f.kind) {
      case 'lossFromHop':
        return { icon: AlertTriangle, tone: 'border-danger/40 bg-danger/5 text-danger', text: t('tracer.findLossFromHop', { hop: describeHop(f.hop), loss: f.finalLoss }) }
      case 'rateLimited':
        return { icon: Info, tone: 'border-border bg-surface text-muted', text: t('tracer.findRateLimited', { hops: f.hops.map((h) => '#' + h.hop).join(', ') }) }
      case 'latencyJump':
        return { icon: TrendingUp, tone: 'border-warn/40 bg-warn/5 text-warn', text: t('tracer.findLatencyJump', { hop: describeHop(f.hop), ms: f.deltaMs }) }
      case 'targetSilent':
        return { icon: Info, tone: 'border-border bg-surface text-muted', text: t('tracer.findTargetSilent') }
      default:
        return { icon: CircleCheck, tone: 'border-ok/40 bg-ok/5 text-ok', text: t('tracer.findClean') }
    }
  }
  const enoughSamples = (lastHop?.sent ?? 0) >= MIN_SAMPLES

  return (
    <div className="p-6 max-w-6xl mx-auto w-full min-w-0">
      {/* Заголовок */}
      <div className="flex items-center justify-between mb-5">
        <h2 className="text-lg font-semibold tracking-tight flex items-center gap-2.5">
          <Route size={18} className="text-accent" />
          {t('nav.tracer')}
        </h2>

        {hasResults && !running && (
          <Button size="sm" variant="secondary" onClick={() => exportCsv(hops, target, net)}>
            <Download size={13} />
            CSV
          </Button>
        )}
      </div>

      {/* Строка ввода + кнопка */}
      <div className="flex gap-2 mb-4">
        <Input
          value={target}
          onChange={(e) => setTarget(e.target.value)}
          onKeyDown={(e) => {
            if (e.key === 'Enter' && !running) handleStart()
          }}
          placeholder={t('tracer.targetPlaceholder')}
          disabled={running}
        />
        {!running ? (
          <Button variant="primary" onClick={handleStart} disabled={!target.trim()} className="px-5">
            <Play size={15} />
            {t('tracer.start')}
          </Button>
        ) : (
          <Button variant="danger" onClick={handleStop} className="px-5">
            <Square size={15} />
            {t('tracer.stop')}
          </Button>
        )}
      </div>

      {/* Статус-строка */}
      {(method || running) && (
        <div className="flex items-center gap-3 text-xs text-muted mb-4">
          {running && (
            <span className="flex items-center gap-1.5 text-ok">
              <PulseTrace width={28} height={11} color="ok" />
              {t('tracer.monitoring')}
            </span>
          )}
          {!running && hasResults && (
            <span className="flex items-center gap-1.5">
              <CheckCircle2 size={13} className="text-ok" />
              <span className="text-ok">{t('tracer.done')}</span>
            </span>
          )}

          {resolvedIp && <span className="font-mono">{resolvedIp}</span>}

          {method && (
            <span className={method === 'system' ? 'text-warn' : 'text-ok'}>
              {method === 'raw' ? t('tracer.methodRaw') : method === 'api' ? t('tracer.methodApi') : t('tracer.methodSystem')}
            </span>
          )}

          {lastUpdated && <span className="ml-auto font-mono tabular-nums">{t('tracer.updatedAt')} {new Date(lastUpdated).toLocaleTimeString()}</span>}
        </div>
      )}

      {/* Ошибка */}
      {error && <div className="mb-4 px-4 py-3 rounded-control bg-danger/10 border border-danger/30 text-sm text-danger">{error}</div>}

      {/* Сводка по трассе (показывается когда есть результаты) */}
      {hasResults && (
        <div className="grid grid-cols-4 gap-2 mb-4">
          <MetricSecondary label={t('tracer.hops')} value={String(totalHops)} />
          <MetricSecondary label={t('tracer.hopsWithLoss')} value={String(hopsWithLoss)} active={hopsWithLoss > 0} />
          <MetricSecondary label={t('tracer.latencyFinal')} value={lastHop?.lastMs != null ? String(lastHop.lastMs) : '—'} unit={t('tracer.ms')} />
          <MetricSecondary label={t('tracer.avgFinal')} value={lastHop?.avg != null ? String(lastHop.avg) : '—'} unit={t('tracer.ms')} />
        </div>
      )}

      {/* Разбор маршрута (как читают mtr) — когда накопилось достаточно проб */}
      {hasResults && (
        <div className="space-y-1.5 mb-4">
          {enoughSamples ? (
            findings.map((f, i) => {
              const v = findingView(f)
              return (
                <div key={i} className={`flex items-start gap-2 px-3 py-2 rounded-control border text-xs ${v.tone}`}>
                  <v.icon size={14} className="shrink-0 mt-px" />
                  <span className="text-fg/90">{v.text}</span>
                </div>
              )
            })
          ) : (
            <p className="text-[11px] text-muted">{t('tracer.findCollecting', { n: MIN_SAMPLES })}</p>
          )}
        </div>
      )}

      {/* Таблица хопов */}
      {hasResults && (
        <TableShell className="overflow-x-auto">
          <Table className="min-w-[880px]">
            <THead>
              <tr className="sticky top-0">
                <TH className="w-8">#</TH>
                <TH>{t('tracer.host')}</TH>
                <TH>{t('tracer.network')}</TH>
                <TH className="text-right">{t('tracer.loss')}</TH>
                <TH className="w-20"></TH>
                <TH className="text-right">{t('tracer.last')}</TH>
                <TH className="text-right">avg</TH>
                <TH className="text-right">min</TH>
                <TH className="text-right">max</TH>
                <TH className="text-right">{t('tracer.jitter')}</TH>
                <TH className="text-right" title={t('tracer.stdevHint')}>σ</TH>
                <TH className="text-right">{t('tracer.recvSent')}</TH>
              </tr>
            </THead>
            <tbody className="group">
              {hops.map((h) => (
                <HopRow key={h.hop} hop={h} maxMs={maxMs} net={h.ip ? net[h.ip] : undefined} />
              ))}
            </tbody>
          </Table>
        </TableShell>
      )}

      {/* Пустое состояние — до первого запуска */}
      {!hasResults && !running && !error && (
        <EmptyState icon={Route} title={t('tracer.emptyHint')} hint={t('tracer.emptyExample')} />
      )}

      {/* Состояние загрузки — ждём первых хопов */}
      {!hasResults && running && (
        <div className="flex flex-col items-center justify-center py-20 text-center">
          <div className="flex gap-1 mb-4">
            {[0, 1, 2, 3].map((i) => (
              <div key={i} className="w-2 h-2 rounded-full bg-accent animate-bounce" style={{ animationDelay: `${i * 120}ms` }} />
            ))}
          </div>
          <p className="text-sm text-muted">{t('tracer.building')}</p>
        </div>
      )}
    </div>
  )
}
