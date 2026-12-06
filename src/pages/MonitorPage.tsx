/**
 * Мониторинг доступности: цели (ping / TCP / HTTP) проверяются в фоне по
 * расписанию; падение и восстановление — системное уведомление.
 */
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Activity, Bell, BellOff, Plus } from 'lucide-react'
import type { MonitorKind, MonitorTarget } from '@shared/monitor-types'
import { Button, Input, Modal, Pill, PillGroup } from '@/components/ui'
import { cn } from '@/lib/cn'
import { useMonitorStore } from '@/store/monitor'
import { MonitorCard } from '@/components/monitor/MonitorCard'
import { ExportButtons } from '@/components/ExportButtons'

const INTERVALS = [10, 30, 60, 300, 900, 3600]

const empty = (): MonitorTarget => ({
  id: '',
  name: '',
  kind: 'http',
  target: '',
  intervalSec: 60,
  timeoutMs: 5000,
  enabled: true
})

export function MonitorPage(): JSX.Element {
  const { t } = useTranslation()
  const { monitors, notify, loaded, error, init, save, setNotify } = useMonitorStore()
  const [editing, setEditing] = useState<MonitorTarget | null>(null)
  const [formError, setFormError] = useState<string | null>(null)

  useEffect(() => {
    void init()
  }, [init])

  const up = monitors.filter((m) => m.live.health === 'up').length
  const down = monitors.filter((m) => m.live.health === 'down').length
  const paused = monitors.filter((m) => m.live.health === 'paused').length

  const submit = async (): Promise<void> => {
    if (!editing) return
    const err = await save(editing)
    if (err) setFormError(err)
    else setEditing(null)
  }

  const intervalLabel = (s: number): string => (s < 60 ? t('monitor.dur.s', { n: s }) : s < 3600 ? t('monitor.dur.m', { n: s / 60 }) : t('monitor.dur.hOnly', { n: s / 3600 }))

  return (
    <div className="p-6 lg:p-8 mx-auto w-full max-w-5xl">
      <div className="flex items-center gap-2.5 mb-5">
        <Activity size={18} className="text-accent" />
        <h2 className="text-lg font-semibold tracking-tight">{t('nav.monitor')}</h2>
        {monitors.length > 0 && (
          <span className="text-xs text-muted ml-2">
            <span className="text-ok font-medium">{t('monitor.summaryUp', { count: up })}</span>
            {down > 0 && <span className="text-danger font-medium"> · {t('monitor.summaryDown', { count: down })}</span>}
            {paused > 0 && <span> · {t('monitor.summaryPaused', { count: paused })}</span>}
          </span>
        )}
        <div className="ml-auto flex items-center gap-1.5">
          {monitors.length > 0 && (
            <ExportButtons
              name="monitoring"
              header={['Name', 'Kind', 'Target', 'Health', 'Time', 'OK', 'ms', 'Code', 'Error']}
              rows={() =>
                monitors.flatMap((m) =>
                  m.live.history.map((h) => [m.target.name, m.target.kind, m.target.kind === 'tcp' ? `${m.target.target}:${m.target.port}` : m.target.target, m.live.health, new Date(h.ts).toISOString(), h.ok, h.ms, h.code, h.error])
                )
              }
              json={() => monitors}
            />
          )}
          <Button variant="ghost" size="sm" onClick={() => void setNotify(!notify)} title={t('monitor.notifyHint')}>
            {notify ? <Bell size={14} /> : <BellOff size={14} />}
            {notify ? t('monitor.notifyOn') : t('monitor.notifyOff')}
          </Button>
          <Button
            variant="primary"
            size="sm"
            onClick={() => {
              setEditing(empty())
              setFormError(null)
            }}
          >
            <Plus size={14} /> {t('monitor.add')}
          </Button>
        </div>
      </div>

      {error && <p className="text-sm text-danger mb-4">{error}</p>}

      {loaded && monitors.length === 0 ? (
        <div className="flex flex-col items-center text-center gap-2 py-16 text-muted">
          <Activity size={30} strokeWidth={1.4} className="text-muted/40" />
          <p className="text-sm">{t('monitor.emptyTitle')}</p>
          <p className="text-xs text-muted/80 max-w-md">{t('monitor.emptyHint')}</p>
          <Button
            variant="secondary"
            size="sm"
            className="mt-3"
            onClick={() => {
              setEditing(empty())
              setFormError(null)
            }}
          >
            <Plus size={14} /> {t('monitor.addFirst')}
          </Button>
        </div>
      ) : (
        <div className="grid gap-3 lg:grid-cols-2 items-start">
          {monitors.map((m) => (
            <MonitorCard
              key={m.target.id}
              v={m}
              onEdit={() => {
                setEditing({ ...m.target })
                setFormError(null)
              }}
            />
          ))}
        </div>
      )}

      <Modal
        open={!!editing}
        onClose={() => setEditing(null)}
        title={editing?.id ? t('monitor.editTitle') : t('monitor.newTitle')}
        widthClassName="max-w-lg"
        footer={
          <>
            <Button variant="ghost" onClick={() => setEditing(null)}>
              {t('monitor.cancel')}
            </Button>
            <Button variant="primary" onClick={() => void submit()}>
              {editing?.id ? t('monitor.save') : t('monitor.create')}
            </Button>
          </>
        }
      >
        {editing && (
          <div className="space-y-4">
            <PillGroup>
              {(['http', 'tcp', 'ping'] as MonitorKind[]).map((k) => (
                <Pill key={k} active={editing.kind === k} onClick={() => setEditing({ ...editing, kind: k })}>
                  {t(`monitor.kind.${k}`)}
                </Pill>
              ))}
            </PillGroup>
            <p className="text-[11px] text-muted">{t(`monitor.kindHint.${editing.kind}`)}</p>
            <label className="block">
              <span className="text-[11px] text-muted mb-1 block">{t('monitor.f.name')}</span>
              <Input value={editing.name} onChange={(e) => setEditing({ ...editing, name: e.target.value })} mono={false} className="h-8 text-xs" placeholder={t('monitor.f.namePh')} />
            </label>
            <div className={cn('grid gap-2', editing.kind === 'tcp' ? 'grid-cols-[1fr_100px]' : 'grid-cols-1')}>
              <label className="block">
                <span className="text-[11px] text-muted mb-1 block">{editing.kind === 'http' ? t('monitor.f.url') : t('monitor.f.host')}</span>
                <Input
                  value={editing.target}
                  onChange={(e) => setEditing({ ...editing, target: e.target.value })}
                  placeholder={editing.kind === 'http' ? 'https://example.com/health' : 'example.com'}
                  className="h-8 text-xs"
                  spellCheck={false}
                />
              </label>
              {editing.kind === 'tcp' && (
                <label className="block">
                  <span className="text-[11px] text-muted mb-1 block">{t('monitor.f.port')}</span>
                  <Input
                    value={editing.port ?? ''}
                    onChange={(e) => setEditing({ ...editing, port: Number(e.target.value.replace(/\D/g, '')) || undefined })}
                    placeholder="443"
                    className="h-8 text-xs"
                  />
                </label>
              )}
            </div>
            {editing.kind === 'http' && (
              <label className="block">
                <span className="text-[11px] text-muted mb-1 block">{t('monitor.f.keyword')}</span>
                <Input value={editing.keyword ?? ''} onChange={(e) => setEditing({ ...editing, keyword: e.target.value })} mono={false} className="h-8 text-xs" placeholder={t('monitor.f.keywordPh')} />
              </label>
            )}
            <div className="grid grid-cols-2 gap-2">
              <label className="block">
                <span className="text-[11px] text-muted mb-1 block">{t('monitor.f.interval')}</span>
                <select
                  value={editing.intervalSec}
                  onChange={(e) => setEditing({ ...editing, intervalSec: Number(e.target.value) })}
                  className="w-full h-8 px-2 rounded-control bg-surface-2 border border-border text-xs outline-none focus:border-accent"
                >
                  {INTERVALS.map((s) => (
                    <option key={s} value={s}>
                      {intervalLabel(s)}
                    </option>
                  ))}
                </select>
              </label>
              <label className="block">
                <span className="text-[11px] text-muted mb-1 block">{t('monitor.f.timeout')}</span>
                <select
                  value={editing.timeoutMs}
                  onChange={(e) => setEditing({ ...editing, timeoutMs: Number(e.target.value) })}
                  className="w-full h-8 px-2 rounded-control bg-surface-2 border border-border text-xs outline-none focus:border-accent"
                >
                  {[2000, 5000, 10000, 20000].map((ms) => (
                    <option key={ms} value={ms}>
                      {t('monitor.dur.s', { n: ms / 1000 })}
                    </option>
                  ))}
                </select>
              </label>
            </div>
            <p className="text-[11px] text-muted">{t('monitor.f.thresholdHint')}</p>
            {formError && <p className="text-xs text-danger">{formError}</p>}
          </div>
        )}
      </Modal>
    </div>
  )
}
