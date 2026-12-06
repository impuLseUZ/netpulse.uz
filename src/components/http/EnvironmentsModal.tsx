/**
 * Окружения: наборы переменных `{{name}}` (например, Prod / Staging с разными
 * baseUrl и token). Секретные значения скрыты в интерфейсе и шифруются на диске.
 */
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Eye, EyeOff, Lock, Plus, Trash2 } from 'lucide-react'
import type { CollectionsDoc, EnvVar, HttpEnvironment } from '@shared/httpcol-types'
import { Button, Modal } from '@/components/ui'
import { cn } from '@/lib/cn'
import { useHttpInspectStore } from '@/store/httpinspect'
import { newId } from './model'

const blankVar = (): EnvVar => ({ key: '', value: '', secret: false, enabled: true })

export function EnvironmentsModal({ open, onClose }: { open: boolean; onClose: () => void }): JSX.Element {
  const { t } = useTranslation()
  const { doc, saveDoc } = useHttpInspectStore()
  const [work, setWork] = useState<CollectionsDoc>(doc)
  const [sel, setSel] = useState<string | null>(null)
  const [shown, setShown] = useState<Record<number, boolean>>({})
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    if (!open) return
    setWork(structuredClone(doc))
    setSel(doc.activeEnvironment ?? doc.environments[0]?.id ?? null)
    setError(null)
    setShown({})
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [open])

  const env = work.environments.find((e) => e.id === sel)
  const patchEnv = (p: Partial<HttpEnvironment>): void =>
    setWork((w) => ({ ...w, environments: w.environments.map((e) => (e.id === sel ? { ...e, ...p } : e)) }))
  const patchVar = (i: number, p: Partial<EnvVar>): void => {
    if (!env) return
    patchEnv({ variables: env.variables.map((v, j) => (j === i ? { ...v, ...p } : v)) })
  }

  const addEnv = (): void => {
    const id = newId()
    const name = t('httpinspect.env.defaultName', { n: work.environments.length + 1 })
    setWork((w) => ({ ...w, environments: [...w.environments, { id, name, variables: [{ ...blankVar(), key: 'baseUrl' }] }] }))
    setSel(id)
  }

  const removeEnv = (id: string): void => {
    setWork((w) => ({
      ...w,
      environments: w.environments.filter((e) => e.id !== id),
      activeEnvironment: w.activeEnvironment === id ? undefined : w.activeEnvironment
    }))
    setSel(work.environments.find((e) => e.id !== id)?.id ?? null)
  }

  const save = async (): Promise<void> => {
    // Пустые строки переменных не сохраняем.
    const clean: CollectionsDoc = {
      ...work,
      environments: work.environments.map((e) => ({ ...e, name: e.name.trim() || '—', variables: e.variables.filter((v) => v.key.trim()) }))
    }
    const err = await saveDoc(clean)
    if (err) setError(err)
    else onClose()
  }

  return (
    <Modal
      open={open}
      onClose={onClose}
      title={t('httpinspect.env.title')}
      widthClassName="max-w-3xl"
      footer={
        <>
          <Button variant="ghost" onClick={onClose}>
            {t('httpinspect.cancel')}
          </Button>
          <Button variant="primary" onClick={() => void save()}>
            {t('httpinspect.env.save')}
          </Button>
        </>
      }
    >
      <p className="text-xs text-muted mb-3">{t('httpinspect.env.intro')}</p>
      <div className="grid grid-cols-[180px_1fr] gap-3 min-h-[260px]">
        <div className="space-y-1">
          {work.environments.map((e) => (
            <button
              key={e.id}
              onClick={() => setSel(e.id)}
              className={cn(
                'w-full text-left px-2.5 py-1.5 rounded-control text-xs truncate',
                sel === e.id ? 'bg-accent/12 text-accent' : 'text-muted hover:bg-surface-2 hover:text-fg'
              )}
            >
              {e.name}
              {work.activeEnvironment === e.id && <span className="ml-1 text-[10px] text-ok">●</span>}
            </button>
          ))}
          <button onClick={addEnv} className="w-full flex items-center gap-1.5 px-2.5 py-1.5 rounded-control text-xs text-muted hover:text-fg hover:bg-surface-2">
            <Plus size={12} /> {t('httpinspect.env.add')}
          </button>
        </div>

        {env ? (
          <div className="space-y-3 min-w-0">
            <div className="flex items-center gap-2">
              <input
                value={env.name}
                onChange={(e) => patchEnv({ name: e.target.value })}
                className="flex-1 h-8 px-2.5 rounded-control bg-surface-2 border border-border text-sm outline-none focus:border-accent"
                aria-label={t('httpinspect.env.name')}
              />
              <label className="flex items-center gap-1.5 text-xs text-muted cursor-pointer">
                <input
                  type="radio"
                  checked={work.activeEnvironment === env.id}
                  onChange={() => setWork((w) => ({ ...w, activeEnvironment: env.id }))}
                  className="accent-[rgb(var(--accent))]"
                />
                {t('httpinspect.env.active')}
              </label>
              <button onClick={() => removeEnv(env.id)} className="p-1.5 rounded text-muted hover:text-danger hover:bg-surface-2" aria-label={t('httpinspect.env.delete')} title={t('httpinspect.env.delete')}>
                <Trash2 size={14} />
              </button>
            </div>
            <div className="rounded-control border border-border overflow-hidden">
              <div className="grid grid-cols-[28px_1fr_1.4fr_64px_28px] text-[10px] uppercase tracking-wider text-muted bg-surface-2 border-b border-border">
                <span />
                <span className="px-2 py-1.5">{t('httpinspect.env.variable')}</span>
                <span className="px-2 py-1.5">{t('httpinspect.kv.value')}</span>
                <span className="px-2 py-1.5 text-center">{t('httpinspect.env.secret')}</span>
                <span />
              </div>
              {[...env.variables, null].map((v, i) => {
                const row = v ?? blankVar()
                const pending = v === null
                const set = (p: Partial<EnvVar>): void => (pending ? patchEnv({ variables: [...env.variables, { ...row, ...p }] }) : patchVar(i, p))
                return (
                  <div key={i} className={cn('grid grid-cols-[28px_1fr_1.4fr_64px_28px] items-center border-b border-border last:border-b-0', !row.enabled && 'opacity-50')}>
                    <span className="flex justify-center">
                      {!pending && <input type="checkbox" checked={row.enabled} onChange={(e) => set({ enabled: e.target.checked })} className="accent-[rgb(var(--accent))]" aria-label={t('httpinspect.kv.enabled')} />}
                    </span>
                    <input
                      value={row.key}
                      onChange={(e) => set({ key: e.target.value.replace(/\s/g, '') })}
                      placeholder={pending ? t('httpinspect.env.newVar') : ''}
                      spellCheck={false}
                      className="h-8 px-2 bg-transparent text-xs font-mono outline-none focus:bg-surface-2 border-l border-border min-w-0"
                    />
                    <span className="relative border-l border-border min-w-0">
                      <input
                        type={row.secret && !shown[i] ? 'password' : 'text'}
                        value={row.value}
                        onChange={(e) => set({ value: e.target.value })}
                        spellCheck={false}
                        autoComplete="off"
                        className="w-full h-8 px-2 pr-7 bg-transparent text-xs font-mono outline-none focus:bg-surface-2"
                      />
                      {row.secret && !pending && (
                        <button
                          onClick={() => setShown((s) => ({ ...s, [i]: !s[i] }))}
                          className="absolute right-1.5 top-1/2 -translate-y-1/2 text-muted hover:text-fg"
                          aria-label={shown[i] ? t('httpinspect.req.hide') : t('httpinspect.req.show')}
                        >
                          {shown[i] ? <EyeOff size={12} /> : <Eye size={12} />}
                        </button>
                      )}
                    </span>
                    <span className="flex justify-center border-l border-border h-8 items-center">
                      {!pending && (
                        <button
                          onClick={() => set({ secret: !row.secret })}
                          className={cn('p-1 rounded', row.secret ? 'text-accent' : 'text-muted/50 hover:text-muted')}
                          aria-pressed={row.secret}
                          title={t('httpinspect.env.secretHint')}
                        >
                          <Lock size={12} />
                        </button>
                      )}
                    </span>
                    <span className="flex justify-center">
                      {!pending && (
                        <button onClick={() => patchEnv({ variables: env.variables.filter((_, j) => j !== i) })} className="p-1 text-muted hover:text-danger" aria-label={t('httpinspect.kv.remove')}>
                          <Trash2 size={11} />
                        </button>
                      )}
                    </span>
                  </div>
                )
              })}
            </div>
            <p className="text-[11px] text-muted">{t('httpinspect.env.usage')}</p>
          </div>
        ) : (
          <div className="flex flex-col items-center justify-center text-center text-xs text-muted gap-2">
            {t('httpinspect.env.none')}
            <Button size="sm" variant="secondary" onClick={addEnv}>
              <Plus size={13} /> {t('httpinspect.env.add')}
            </Button>
          </div>
        )}
      </div>
      {error && <p className="text-xs text-danger mt-3">{error}</p>}
    </Modal>
  )
}
