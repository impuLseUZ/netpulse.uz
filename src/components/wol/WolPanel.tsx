/**
 * Wake-on-LAN: сохранённые устройства и включение одним нажатием.
 * Открывается из «Сканера сети»; найденный хост с MAC можно добавить сюда сразу.
 */
import { useCallback, useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Check, Pencil, Power, Plus, Trash2 } from 'lucide-react'
import type { WolDevice } from '@shared/wol-types'
import { Button, Input, Modal } from '@/components/ui'
import { cn } from '@/lib/cn'

const emptyDevice = (p?: Partial<WolDevice>): WolDevice => ({ id: '', name: '', mac: '', port: 9, ...p })

export function useWolDevices(): {
  devices: WolDevice[]
  reload: () => Promise<void>
  save: (d: WolDevice) => Promise<string | null>
} {
  const [devices, setDevices] = useState<WolDevice[]>([])
  const reload = useCallback(async () => {
    const res = await window.netpulse.wol.list()
    if (res.ok) setDevices(res.data)
  }, [])
  const save = useCallback(
    async (d: WolDevice) => {
      const res = await window.netpulse.wol.save(d)
      if (!res.ok) return res.error.message
      await reload()
      return null
    },
    [reload]
  )
  useEffect(() => {
    void reload()
  }, [reload])
  return { devices, reload, save }
}

export function WolPanel({
  open,
  onClose,
  draft
}: {
  open: boolean
  onClose: () => void
  /** Предзаполненное устройство (из результатов сканера). */
  draft?: Partial<WolDevice> | null
}): JSX.Element {
  const { t, i18n } = useTranslation()
  const { devices, reload, save } = useWolDevices()
  const [editing, setEditing] = useState<WolDevice | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [sent, setSent] = useState<Record<string, string>>({})

  useEffect(() => {
    if (!open) return
    void reload()
    setError(null)
    setEditing(draft ? emptyDevice(draft) : null)
  }, [open, draft, reload])

  const wake = async (d: WolDevice): Promise<void> => {
    setError(null)
    const res = await window.netpulse.wol.wake({ id: d.id })
    if (!res.ok) return setError(res.error.message)
    setSent((s) => ({ ...s, [d.id]: res.data.sentTo.join(', ') }))
    window.setTimeout(() => setSent((s) => {
      const { [d.id]: _, ...rest } = s
      return rest
    }), 4000)
    void reload()
  }

  const submit = async (): Promise<void> => {
    if (!editing) return
    const err = await save(editing)
    if (err) setError(err)
    else {
      setEditing(null)
      setError(null)
    }
  }

  return (
    <Modal open={open} onClose={onClose} title="Wake-on-LAN" widthClassName="max-w-xl">
      <p className="text-xs text-muted mb-3">{t('wol.intro')}</p>

      {editing ? (
        <div className="space-y-3 rounded-card border border-border p-3">
          <div className="grid grid-cols-2 gap-2">
            <label className="block">
              <span className="text-[11px] text-muted mb-1 block">{t('wol.name')}</span>
              <Input value={editing.name} onChange={(e) => setEditing({ ...editing, name: e.target.value })} mono={false} className="h-8 text-xs" placeholder={t('wol.namePh')} autoFocus />
            </label>
            <label className="block">
              <span className="text-[11px] text-muted mb-1 block">MAC</span>
              <Input value={editing.mac} onChange={(e) => setEditing({ ...editing, mac: e.target.value })} className="h-8 text-xs" placeholder="AA:BB:CC:DD:EE:FF" spellCheck={false} />
            </label>
          </div>
          <div className="grid grid-cols-[1fr_90px] gap-2">
            <label className="block">
              <span className="text-[11px] text-muted mb-1 block">{t('wol.broadcast')}</span>
              <Input value={editing.broadcast ?? ''} onChange={(e) => setEditing({ ...editing, broadcast: e.target.value })} className="h-8 text-xs" placeholder={t('wol.broadcastPh')} spellCheck={false} />
            </label>
            <label className="block">
              <span className="text-[11px] text-muted mb-1 block">{t('wol.port')}</span>
              <select
                value={editing.port}
                onChange={(e) => setEditing({ ...editing, port: Number(e.target.value) })}
                className="w-full h-8 px-2 rounded-control bg-surface-2 border border-border text-xs font-mono outline-none focus:border-accent"
              >
                <option value={9}>9</option>
                <option value={7}>7</option>
              </select>
            </label>
          </div>
          <p className="text-[10px] text-muted">{t('wol.broadcastHint')}</p>
          <div className="flex justify-end gap-2">
            <Button size="sm" variant="ghost" onClick={() => setEditing(null)}>
              {t('wol.cancel')}
            </Button>
            <Button size="sm" variant="primary" onClick={() => void submit()}>
              {t('wol.save')}
            </Button>
          </div>
        </div>
      ) : (
        <Button size="sm" variant="secondary" onClick={() => setEditing(emptyDevice())}>
          <Plus size={13} /> {t('wol.add')}
        </Button>
      )}

      {error && <p className="text-xs text-danger mt-3">{error}</p>}

      <div className="mt-4 divide-y divide-border rounded-card border border-border">
        {devices.length === 0 && <p className="text-xs text-muted p-4 text-center">{t('wol.empty')}</p>}
        {devices.map((d) => (
          <div key={d.id} className="flex items-center gap-3 p-3">
            <div className="min-w-0 flex-1">
              <div className="text-sm font-medium truncate">{d.name}</div>
              <div className="text-[11px] text-muted font-mono">
                {d.mac}
                {d.broadcast ? ` → ${d.broadcast}` : ''}:{d.port}
              </div>
              {sent[d.id] ? (
                <div className="text-[11px] text-ok flex items-center gap-1 mt-0.5">
                  <Check size={11} /> {t('wol.sent', { to: sent[d.id] })}
                </div>
              ) : (
                d.lastSentAt && <div className="text-[10px] text-muted mt-0.5">{t('wol.lastSent', { at: new Date(d.lastSentAt).toLocaleString(i18n.language) })}</div>
              )}
            </div>
            <Button size="sm" variant="primary" onClick={() => void wake(d)} className={cn(sent[d.id] && 'bg-ok')}>
              <Power size={13} /> {t('wol.wake')}
            </Button>
            <button onClick={() => setEditing({ ...d })} className="p-1.5 rounded text-muted hover:text-fg hover:bg-surface-2" aria-label={t('wol.edit')} title={t('wol.edit')}>
              <Pencil size={13} />
            </button>
            <button
              onClick={() => void window.netpulse.wol.delete(d.id).then(reload)}
              className="p-1.5 rounded text-muted hover:text-danger hover:bg-surface-2"
              aria-label={t('wol.delete')}
              title={t('wol.delete')}
            >
              <Trash2 size={13} />
            </button>
          </div>
        ))}
      </div>
    </Modal>
  )
}
