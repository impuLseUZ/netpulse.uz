/**
 * Вкладка «Туннели» SSH-сессии: сохранённые в профиле туннели + их живой статус.
 * Добавить → сохраняется в профиль и (по галочке) сразу запускается.
 */
import { useCallback, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  AlertTriangle,
  ArrowDownLeft,
  ArrowRight,
  ArrowUpRight,
  Cable,
  Pencil,
  Play,
  Plus,
  Square,
  Trash2
} from 'lucide-react'
import type { SshProfilePublic, TunnelKind, TunnelSpec, TunnelStatus } from '@shared/ssh-types'
import { Badge, Button, CopyButton, Input, Modal, Pill, PillGroup, Toggle } from '@/components/ui'
import { cn } from '@/lib/cn'
import { formatSize } from '@/components/sftp/format'
import { useSshStore } from '@/store/ssh'

const KIND_LETTER: Record<TunnelKind, string> = { local: 'L', remote: 'R', dynamic: 'D' }
const KIND_TONE: Record<TunnelKind, string> = {
  local: 'bg-sky-500/15 text-sky-500',
  remote: 'bg-violet-500/15 text-violet-500',
  dynamic: 'bg-amber-500/15 text-amber-500'
}

interface Preset {
  key: string
  kind: TunnelKind
  label: string
  port: number
}

/** Частые сценарии: сервис сервера на своём компьютере, сайт со своего компьютера на сервере, прокси. */
const PRESETS: Preset[] = [
  { key: 'mysql', kind: 'local', label: 'MySQL', port: 3306 },
  { key: 'postgres', kind: 'local', label: 'PostgreSQL', port: 5432 },
  { key: 'redis', kind: 'local', label: 'Redis', port: 6379 },
  { key: 'mongo', kind: 'local', label: 'MongoDB', port: 27017 },
  { key: 'web', kind: 'local', label: 'HTTP', port: 80 },
  { key: 'share', kind: 'remote', label: 'Dev server', port: 3000 },
  { key: 'socks', kind: 'dynamic', label: 'SOCKS', port: 1080 }
]

/** Локальный порт для сервиса: +10000, чтобы не столкнуться со своим MySQL/Postgres. */
const localPortFor = (port: number): number => (port < 55535 ? port + 10000 : port)

const newTunnelId = (): string => `tun-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 6)}`

function emptySpec(kind: TunnelKind = 'local'): TunnelSpec {
  return {
    id: newTunnelId(),
    kind,
    bindHost: '127.0.0.1',
    bindPort: kind === 'dynamic' ? 1080 : 0,
    targetHost: '127.0.0.1',
    targetPort: 0,
    autoStart: false
  }
}

function Endpoint({ host, port, place }: { host: string; port: number | string; place: string }): JSX.Element {
  return (
    <span className="inline-flex flex-col min-w-0">
      <span className="text-[10px] uppercase tracking-wider text-muted">{place}</span>
      <span className="font-mono text-xs text-fg truncate">
        {host}:{port}
      </span>
    </span>
  )
}

export function TunnelsPanel({
  sessionId,
  profile,
  active
}: {
  sessionId: string
  profile?: SshProfilePublic
  active: boolean
}): JSX.Element {
  const { t } = useTranslation()
  const loadProfiles = useSshStore((s) => s.loadProfiles)
  const [running, setRunning] = useState<TunnelStatus[]>([])
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [editing, setEditing] = useState<TunnelSpec | null>(null)
  const [isNew, setIsNew] = useState(false)
  const [startNow, setStartNow] = useState(true)
  const [formError, setFormError] = useState<string | null>(null)
  const saved = useMemo(() => profile?.tunnels ?? [], [profile])

  const refresh = useCallback(async () => {
    const res = await window.netpulse.ssh.tunnelList(sessionId)
    if (res.ok) setRunning(res.data)
  }, [sessionId])

  useEffect(() => {
    if (!active) return
    void refresh()
    const id = window.setInterval(() => void refresh(), 1000)
    const off = window.netpulse.ssh.onTunnels((ev) => {
      if (ev.sessionId !== sessionId) return
      if (ev.error) setError(ev.error)
      void refresh()
    })
    return () => {
      window.clearInterval(id)
      off()
    }
  }, [active, refresh, sessionId])

  // Сохранённые + запущенные вручную (если их нет в профиле).
  const rows = useMemo(() => {
    const byId = new Map(running.map((r) => [r.id, r]))
    const list: { spec: TunnelSpec; status?: TunnelStatus }[] = saved.map((s) => ({ spec: s, status: byId.get(s.id) }))
    for (const r of running) {
      if (!saved.some((s) => s.id === r.id)) {
        list.push({
          spec: { id: r.id, kind: r.kind, bindHost: r.bindHost, bindPort: r.boundPort, targetHost: r.targetHost, targetPort: r.targetPort, label: r.label, autoStart: false },
          status: r
        })
      }
    }
    return list
  }, [saved, running])

  const persist = async (tunnels: TunnelSpec[]): Promise<boolean> => {
    if (!profile) return false
    const res = await window.netpulse.ssh.saveTunnels(profile.id, tunnels)
    if (!res.ok) {
      setFormError(res.error.message)
      return false
    }
    await loadProfiles()
    return true
  }

  const start = async (spec: TunnelSpec): Promise<void> => {
    setBusy(spec.id)
    setError(null)
    const res = await window.netpulse.ssh.tunnelStart(sessionId, spec)
    setBusy(null)
    if (!res.ok) setError(res.error.message)
    void refresh()
  }

  const stop = async (id: string): Promise<void> => {
    setBusy(id)
    await window.netpulse.ssh.tunnelStop(sessionId, id)
    setBusy(null)
    void refresh()
  }

  const remove = async (spec: TunnelSpec): Promise<void> => {
    if (running.some((r) => r.id === spec.id)) await stop(spec.id)
    await persist(saved.filter((s) => s.id !== spec.id))
  }

  const toggleAuto = (spec: TunnelSpec, autoStart: boolean): void => {
    void persist(saved.map((s) => (s.id === spec.id ? { ...s, autoStart } : s)))
  }

  const openNew = (preset?: Preset): void => {
    const spec = emptySpec(preset?.kind)
    if (preset) {
      spec.label = preset.label
      if (preset.kind === 'local') {
        spec.targetPort = preset.port
        spec.bindPort = localPortFor(preset.port)
      } else if (preset.kind === 'remote') {
        spec.targetPort = preset.port
        spec.bindPort = 8080
      } else spec.bindPort = preset.port
    }
    setEditing(spec)
    setIsNew(true)
    setStartNow(true)
    setFormError(null)
  }

  const submit = async (): Promise<void> => {
    if (!editing) return
    const spec: TunnelSpec = { ...editing, label: editing.label?.trim() || undefined, targetHost: editing.targetHost.trim(), bindHost: editing.bindHost.trim() }
    const next = isNew ? [...saved, spec] : saved.map((s) => (s.id === spec.id ? spec : s))
    if (!(await persist(next))) return
    setEditing(null)
    const isRunning = running.some((r) => r.id === spec.id)
    if (isRunning && !isNew) {
      // Изменили работающий — перезапускаем с новыми параметрами.
      await stop(spec.id)
      await start(spec)
    } else if (isNew && startNow) await start(spec)
  }

  const describe = (spec: TunnelSpec, status?: TunnelStatus): JSX.Element => {
    const bindPort = status?.boundPort || spec.bindPort || t('tunnels.auto')
    if (spec.kind === 'local')
      return (
        <>
          <Endpoint place={t('tunnels.place.here')} host={spec.bindHost} port={bindPort} />
          <ArrowRight size={14} className="text-muted shrink-0" />
          <Endpoint place={t('tunnels.place.fromServer')} host={spec.targetHost} port={spec.targetPort} />
        </>
      )
    if (spec.kind === 'remote')
      return (
        <>
          <Endpoint place={t('tunnels.place.onServer')} host={spec.bindHost || '127.0.0.1'} port={bindPort} />
          <ArrowRight size={14} className="text-muted shrink-0" />
          <Endpoint place={t('tunnels.place.fromHere')} host={spec.targetHost} port={spec.targetPort} />
        </>
      )
    return (
      <>
        <Endpoint place={t('tunnels.place.socks')} host={spec.bindHost} port={bindPort} />
        <ArrowRight size={14} className="text-muted shrink-0" />
        <span className="text-xs text-muted">{t('tunnels.anyViaServer')}</span>
      </>
    )
  }

  return (
    <div className="absolute inset-0 overflow-y-auto bg-bg">
      <div className="max-w-4xl mx-auto p-6 space-y-4">
        <div className="flex items-start gap-3">
          <Cable size={18} className="text-accent mt-0.5" />
          <div className="flex-1 min-w-0">
            <h3 className="text-sm font-semibold">{t('tunnels.title')}</h3>
            <p className="text-xs text-muted mt-0.5">{t('tunnels.subtitle')}</p>
          </div>
          <Button variant="primary" size="sm" onClick={() => openNew()} disabled={!profile}>
            <Plus size={14} /> {t('tunnels.add')}
          </Button>
        </div>

        {error && (
          <div className="px-3 py-2 rounded-control border border-danger/40 bg-danger/10 text-xs text-danger flex items-start gap-2">
            <AlertTriangle size={13} className="shrink-0 mt-px" /> <span className="flex-1">{error}</span>
            <button onClick={() => setError(null)} className="opacity-70 hover:opacity-100">
              ✕
            </button>
          </div>
        )}

        {rows.length === 0 ? (
          <div className="rounded-card border border-dashed border-border p-6 space-y-4">
            <div className="grid gap-3 md:grid-cols-3">
              {(['local', 'remote', 'dynamic'] as TunnelKind[]).map((k) => (
                <div key={k} className="space-y-1">
                  <div className="flex items-center gap-2">
                    <span className={cn('w-5 h-5 rounded text-[10px] font-bold flex items-center justify-center', KIND_TONE[k])}>{KIND_LETTER[k]}</span>
                    <span className="text-xs font-medium">{t(`tunnels.kind.${k}`)}</span>
                  </div>
                  <p className="text-[11px] text-muted leading-relaxed">{t(`tunnels.kindHint.${k}`)}</p>
                </div>
              ))}
            </div>
            <div>
              <p className="text-[11px] text-muted mb-2">{t('tunnels.presets')}</p>
              <div className="flex flex-wrap gap-1.5">
                {PRESETS.map((p) => (
                  <button
                    key={p.key}
                    onClick={() => openNew(p)}
                    disabled={!profile}
                    className="px-2.5 py-1 rounded-control border border-border text-xs text-muted hover:text-fg hover:border-border-strong flex items-center gap-1.5"
                  >
                    <span className={cn('w-4 h-4 rounded text-[9px] font-bold flex items-center justify-center', KIND_TONE[p.kind])}>{KIND_LETTER[p.kind]}</span>
                    {t(`tunnels.preset.${p.key}`, { defaultValue: p.label })}
                  </button>
                ))}
              </div>
            </div>
          </div>
        ) : (
          <div className="space-y-2">
            {rows.map(({ spec, status }) => {
              const on = !!status
              const addr = status ? `${spec.kind === 'remote' ? spec.bindHost || '127.0.0.1' : spec.bindHost}:${status.boundPort}` : ''
              const inSaved = saved.some((s) => s.id === spec.id)
              return (
                <div key={spec.id} className={cn('rounded-card border bg-surface p-3', on ? 'border-ok/40' : 'border-border')}>
                  <div className="flex items-center gap-3">
                    <span className={cn('w-7 h-7 shrink-0 rounded-control text-xs font-bold flex items-center justify-center', KIND_TONE[spec.kind])} title={t(`tunnels.kind.${spec.kind}`)}>
                      {KIND_LETTER[spec.kind]}
                    </span>
                    <div className="min-w-0 flex-1">
                      <div className="flex items-center gap-2">
                        <span className="text-sm font-medium truncate">{spec.label || t(`tunnels.kind.${spec.kind}`)}</span>
                        {on ? (
                          <Badge tone="ok">
                            <span className="w-1.5 h-1.5 rounded-full bg-ok" /> {t('tunnels.running')}
                          </Badge>
                        ) : (
                          <Badge>{t('tunnels.stopped')}</Badge>
                        )}
                      </div>
                      <div className="flex items-center gap-2 mt-1.5 min-w-0">{describe(spec, status)}</div>
                    </div>
                    <div className="flex items-center gap-1 shrink-0">
                      {on && spec.kind !== 'remote' && <CopyButton value={addr} />}
                      {on ? (
                        <Button size="sm" variant="secondary" onClick={() => void stop(spec.id)} disabled={busy === spec.id}>
                          <Square size={11} className="fill-current" /> {t('tunnels.stop')}
                        </Button>
                      ) : (
                        <Button size="sm" variant="secondary" onClick={() => void start(spec)} disabled={busy === spec.id}>
                          <Play size={12} className="fill-current" /> {t('tunnels.start')}
                        </Button>
                      )}
                      {inSaved && (
                        <>
                          <button
                            onClick={() => {
                              setEditing(spec)
                              setIsNew(false)
                              setFormError(null)
                            }}
                            className="p-1.5 rounded text-muted hover:text-fg hover:bg-surface-2"
                            aria-label={t('tunnels.edit')}
                            title={t('tunnels.edit')}
                          >
                            <Pencil size={13} />
                          </button>
                          <button
                            onClick={() => void remove(spec)}
                            className="p-1.5 rounded text-muted hover:text-danger hover:bg-surface-2"
                            aria-label={t('tunnels.delete')}
                            title={t('tunnels.delete')}
                          >
                            <Trash2 size={13} />
                          </button>
                        </>
                      )}
                    </div>
                  </div>
                  <div className="flex items-center gap-4 mt-2.5 pt-2 border-t border-border/60 text-[11px] text-muted">
                    {on ? (
                      <>
                        <span className="tabular-nums">{t('tunnels.connections', { active: status.activeConnections, total: status.totalConnections })}</span>
                        <span className="flex items-center gap-1 tabular-nums">
                          <ArrowUpRight size={11} /> {formatSize(status.bytesSent)}
                        </span>
                        <span className="flex items-center gap-1 tabular-nums">
                          <ArrowDownLeft size={11} /> {formatSize(status.bytesReceived)}
                        </span>
                        {spec.kind === 'dynamic' && <span>{t('tunnels.socksHint', { addr })}</span>}
                      </>
                    ) : (
                      <span>{t(`tunnels.kindHint.${spec.kind}`)}</span>
                    )}
                    {inSaved && (
                      <label className="ml-auto flex items-center gap-2 cursor-pointer shrink-0">
                        {t('tunnels.autoStart')}
                        <Toggle checked={spec.autoStart} onChange={(v) => toggleAuto(spec, v)} label={t('tunnels.autoStart')} />
                      </label>
                    )}
                  </div>
                  {status?.lastError && <p className="text-[11px] text-warn mt-1.5">{status.lastError}</p>}
                </div>
              )
            })}
          </div>
        )}
      </div>

      <Modal
        open={!!editing}
        onClose={() => setEditing(null)}
        title={isNew ? t('tunnels.newTitle') : t('tunnels.editTitle')}
        widthClassName="max-w-lg"
        footer={
          <>
            <Button variant="ghost" onClick={() => setEditing(null)}>
              {t('tunnels.cancel')}
            </Button>
            <Button variant="primary" onClick={() => void submit()}>
              {isNew ? (startNow ? t('tunnels.saveStart') : t('tunnels.save')) : t('tunnels.save')}
            </Button>
          </>
        }
      >
        {editing && <TunnelForm spec={editing} onChange={setEditing} />}
        {editing && isNew && (
          <label className="flex items-center gap-2 mt-4 text-xs cursor-pointer">
            <input type="checkbox" checked={startNow} onChange={(e) => setStartNow(e.target.checked)} className="accent-[rgb(var(--accent))]" />
            {t('tunnels.startNow')}
          </label>
        )}
        {formError && <p className="text-xs text-danger mt-3">{formError}</p>}
      </Modal>
    </div>
  )
}

function Field({ label, children, hint }: { label: string; children: React.ReactNode; hint?: string }): JSX.Element {
  return (
    <label className="block">
      <span className="text-[11px] text-muted mb-1 block">{label}</span>
      {children}
      {hint && <span className="text-[10px] text-muted/80 mt-1 block">{hint}</span>}
    </label>
  )
}

function TunnelForm({ spec, onChange }: { spec: TunnelSpec; onChange: (s: TunnelSpec) => void }): JSX.Element {
  const { t } = useTranslation()
  const set = (p: Partial<TunnelSpec>): void => onChange({ ...spec, ...p })
  const port = (v: string): number => Math.max(0, Math.min(65535, Number(v.replace(/\D/g, '')) || 0))
  const exposed = spec.kind !== 'remote' ? spec.bindHost === '0.0.0.0' || spec.bindHost === '::' : spec.bindHost === '0.0.0.0'

  return (
    <div className="space-y-4">
      <PillGroup>
        {(['local', 'remote', 'dynamic'] as TunnelKind[]).map((k) => (
          <Pill
            key={k}
            active={spec.kind === k}
            onClick={() => set({ kind: k, bindPort: k === 'dynamic' && !spec.bindPort ? 1080 : spec.bindPort })}
          >
            {KIND_LETTER[k]} · {t(`tunnels.kind.${k}`)}
          </Pill>
        ))}
      </PillGroup>
      <p className="text-[11px] text-muted leading-relaxed">{t(`tunnels.kindHint.${spec.kind}`)}</p>

      <Field label={t('tunnels.f.label')}>
        <Input value={spec.label ?? ''} onChange={(e) => set({ label: e.target.value })} mono={false} className="h-8 text-xs" placeholder={t('tunnels.f.labelPh')} />
      </Field>

      <div className="grid grid-cols-[1fr_110px] gap-2">
        <Field label={spec.kind === 'remote' ? t('tunnels.f.bindRemote') : t('tunnels.f.bindLocal')}>
          <select
            value={spec.bindHost}
            onChange={(e) => set({ bindHost: e.target.value })}
            className="w-full h-8 px-2 rounded-control bg-surface-2 border border-border text-xs font-mono outline-none focus:border-accent"
          >
            <option value="127.0.0.1">127.0.0.1 — {t('tunnels.f.onlyThis')}</option>
            <option value="0.0.0.0">0.0.0.0 — {t('tunnels.f.allIfaces')}</option>
          </select>
        </Field>
        <Field label={t('tunnels.f.port')}>
          <Input value={spec.bindPort || ''} onChange={(e) => set({ bindPort: port(e.target.value) })} placeholder={t('tunnels.auto')} className="h-8 text-xs" />
        </Field>
      </div>
      {exposed && (
        <p className="text-[11px] text-warn flex items-start gap-1.5">
          <AlertTriangle size={12} className="shrink-0 mt-px" /> {spec.kind === 'remote' ? t('tunnels.f.exposedRemote') : t('tunnels.f.exposedLocal')}
        </p>
      )}

      {spec.kind !== 'dynamic' && (
        <div className="grid grid-cols-[1fr_110px] gap-2">
          <Field
            label={spec.kind === 'local' ? t('tunnels.f.targetFromServer') : t('tunnels.f.targetFromHere')}
            hint={spec.kind === 'local' ? t('tunnels.f.targetFromServerHint') : t('tunnels.f.targetFromHereHint')}
          >
            <Input value={spec.targetHost} onChange={(e) => set({ targetHost: e.target.value })} className="h-8 text-xs" spellCheck={false} />
          </Field>
          <Field label={t('tunnels.f.port')}>
            <Input value={spec.targetPort || ''} onChange={(e) => set({ targetPort: port(e.target.value) })} className="h-8 text-xs" />
          </Field>
        </div>
      )}

      <label className="flex items-center justify-between gap-3 text-xs">
        <span>
          {t('tunnels.autoStart')}
          <span className="block text-[11px] text-muted">{t('tunnels.autoStartHint')}</span>
        </span>
        <Toggle checked={spec.autoStart} onChange={(autoStart) => set({ autoStart })} label={t('tunnels.autoStart')} />
      </label>
    </div>
  )
}
