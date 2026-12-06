/** Коллекции сохранённых запросов: открыть одним кликом, переименовать, удалить. */
import { useState } from 'react'
import { useTranslation } from 'react-i18next'
import { ChevronRight, FolderPlus, Pencil, Trash2, Check, X } from 'lucide-react'
import type { CollectionsDoc } from '@shared/httpcol-types'
import { cn } from '@/lib/cn'
import { useHttpInspectStore } from '@/store/httpinspect'
import { METHOD_COLOR, newId } from './model'

function InlineName({ value, onDone, placeholder }: { value: string; onDone: (v: string | null) => void; placeholder?: string }): JSX.Element {
  const [v, setV] = useState(value)
  return (
    <form
      onSubmit={(e) => {
        e.preventDefault()
        onDone(v.trim() || null)
      }}
      className="flex items-center gap-1 px-1"
    >
      <input
        autoFocus
        value={v}
        onChange={(e) => setV(e.target.value)}
        onKeyDown={(e) => e.key === 'Escape' && onDone(null)}
        placeholder={placeholder}
        className="flex-1 min-w-0 h-6 px-1.5 rounded bg-surface-2 border border-accent text-xs outline-none"
      />
      <button type="submit" className="p-0.5 text-ok" aria-label="OK">
        <Check size={12} />
      </button>
      <button type="button" onClick={() => onDone(null)} className="p-0.5 text-muted" aria-label="Cancel">
        <X size={12} />
      </button>
    </form>
  )
}

export function CollectionsPanel(): JSX.Element {
  const { t } = useTranslation()
  const { doc, saveDoc, openSaved, current } = useHttpInspectStore()
  const [open, setOpen] = useState<Record<string, boolean>>({})
  const [adding, setAdding] = useState(false)
  const [renaming, setRenaming] = useState<string | null>(null)
  const [confirm, setConfirm] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  const commit = async (next: CollectionsDoc): Promise<void> => {
    const err = await saveDoc(next)
    setError(err)
  }

  const addCollection = (name: string | null): void => {
    setAdding(false)
    if (!name) return
    const id = newId()
    setOpen((o) => ({ ...o, [id]: true }))
    void commit({ ...doc, collections: [...doc.collections, { id, name, requests: [] }] })
  }

  return (
    <div className="flex flex-col min-h-0 flex-1">
      <div className="px-2 py-2 shrink-0">
        {adding ? (
          <InlineName value="" placeholder={t('httpinspect.col.namePh')} onDone={addCollection} />
        ) : (
          <button
            onClick={() => setAdding(true)}
            className="w-full h-7 flex items-center justify-center gap-1.5 rounded-control border border-dashed border-border text-[11px] text-muted hover:text-fg hover:border-border-strong"
          >
            <FolderPlus size={12} /> {t('httpinspect.col.new')}
          </button>
        )}
        {error && <p className="text-[10px] text-danger mt-1">{error}</p>}
      </div>
      <div className="flex-1 min-h-0 overflow-y-auto px-1.5 pb-2">
        {!doc.collections.length && !adding && <p className="text-[11px] text-muted/80 px-3 py-6 text-center leading-relaxed">{t('httpinspect.col.empty')}</p>}
        {doc.collections.map((c) => {
          const isOpen = open[c.id] ?? true
          return (
            <div key={c.id} className="mb-1">
              {renaming === c.id ? (
                <InlineName
                  value={c.name}
                  onDone={(name) => {
                    setRenaming(null)
                    if (name) void commit({ ...doc, collections: doc.collections.map((x) => (x.id === c.id ? { ...x, name } : x)) })
                  }}
                />
              ) : (
                <div className="group flex items-center gap-1 px-1.5 py-1 rounded-control hover:bg-surface-2">
                  <button onClick={() => setOpen((o) => ({ ...o, [c.id]: !isOpen }))} className="flex items-center gap-1 flex-1 min-w-0 text-left" aria-expanded={isOpen}>
                    <ChevronRight size={12} className={cn('shrink-0 text-muted transition-transform', isOpen && 'rotate-90')} />
                    <span className="text-xs font-medium truncate">{c.name}</span>
                    <span className="text-[10px] text-muted tabular-nums">{c.requests.length || ''}</span>
                  </button>
                  {confirm === c.id ? (
                    <button
                      onClick={() => {
                        setConfirm(null)
                        void commit({ ...doc, collections: doc.collections.filter((x) => x.id !== c.id) })
                      }}
                      onBlur={() => setConfirm(null)}
                      autoFocus
                      className="text-[10px] text-danger px-1"
                    >
                      {t('httpinspect.col.confirmDelete')}
                    </button>
                  ) : (
                    <span className="flex opacity-0 group-hover:opacity-100 focus-within:opacity-100">
                      <button onClick={() => setRenaming(c.id)} className="p-0.5 text-muted hover:text-fg" aria-label={t('httpinspect.col.rename')} title={t('httpinspect.col.rename')}>
                        <Pencil size={11} />
                      </button>
                      <button onClick={() => setConfirm(c.id)} className="p-0.5 text-muted hover:text-danger" aria-label={t('httpinspect.col.delete')} title={t('httpinspect.col.delete')}>
                        <Trash2 size={11} />
                      </button>
                    </span>
                  )}
                </div>
              )}
              {isOpen && (
                <div className="ml-3 border-l border-border pl-1">
                  {!c.requests.length && <p className="text-[10px] text-muted px-2 py-1">{t('httpinspect.col.noRequests')}</p>}
                  {c.requests.map((r) => {
                    const active = current?.collectionId === c.id && current.requestId === r.id
                    return renaming === r.id ? (
                      <InlineName
                        key={r.id}
                        value={r.name}
                        onDone={(name) => {
                          setRenaming(null)
                          if (name)
                            void commit({
                              ...doc,
                              collections: doc.collections.map((x) =>
                                x.id !== c.id ? x : { ...x, requests: x.requests.map((y) => (y.id === r.id ? { ...y, name } : y)) }
                              )
                            })
                        }}
                      />
                    ) : (
                      <div
                        key={r.id}
                        role="button"
                        tabIndex={0}
                        onClick={() => openSaved(c.id, r.id)}
                        onKeyDown={(e) => (e.key === 'Enter' || e.key === ' ') && (e.preventDefault(), openSaved(c.id, r.id))}
                        title={r.draft.url}
                        className={cn(
                          'group flex items-center gap-1.5 px-2 py-1 rounded-control cursor-pointer outline-none focus-visible:shadow-focus-ring',
                          active ? 'bg-accent/10' : 'hover:bg-surface-2'
                        )}
                      >
                        <span className={cn('text-[9px] font-mono font-semibold w-8 shrink-0', METHOD_COLOR[r.draft.method])}>
                          {r.draft.method === 'DELETE' ? 'DEL' : r.draft.method === 'OPTIONS' ? 'OPT' : r.draft.method}
                        </span>
                        <span className="text-xs truncate flex-1">{r.name}</span>
                        <span className="flex opacity-0 group-hover:opacity-100">
                          <button
                            onClick={(e) => (e.stopPropagation(), setRenaming(r.id))}
                            className="p-0.5 text-muted hover:text-fg"
                            aria-label={t('httpinspect.col.rename')}
                          >
                            <Pencil size={10} />
                          </button>
                          <button
                            onClick={(e) => {
                              e.stopPropagation()
                              void commit({
                                ...doc,
                                collections: doc.collections.map((x) => (x.id !== c.id ? x : { ...x, requests: x.requests.filter((y) => y.id !== r.id) }))
                              })
                            }}
                            className="p-0.5 text-muted hover:text-danger"
                            aria-label={t('httpinspect.col.delete')}
                          >
                            <Trash2 size={10} />
                          </button>
                        </span>
                      </div>
                    )
                  })}
                </div>
              )}
            </div>
          )
        })}
      </div>
    </div>
  )
}
