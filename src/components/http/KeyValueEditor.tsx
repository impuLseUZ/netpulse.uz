/**
 * Таблица «ключ — значение» с галочкой включения. Последняя строка — пустая
 * заготовка: начали печатать в ней — она становится настоящей строкой, а ниже
 * появляется новая заготовка (как в привычных API-клиентах). Ключ заготовки
 * заранее выдан (`pendingId`), поэтому поле не теряет фокус при превращении.
 */
import { useId, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { X } from 'lucide-react'
import { cn } from '@/lib/cn'
import { newId, type KV } from './model'

const cell =
  'w-full h-8 px-2.5 bg-transparent text-xs font-mono text-fg placeholder:text-muted/70 outline-none ' +
  'focus:bg-surface-2 transition-colors'

export function KeyValueEditor({
  rows,
  onChange,
  keyPlaceholder,
  valuePlaceholder,
  keySuggestions,
  valueSuggestions
}: {
  rows: KV[]
  onChange: (rows: KV[]) => void
  keyPlaceholder: string
  valuePlaceholder: string
  keySuggestions?: string[]
  /** Подсказки значений по имени ключа (в нижнем регистре). */
  valueSuggestions?: Record<string, string[]>
}): JSX.Element {
  const { t } = useTranslation()
  const listId = useId()
  const [pendingId, setPendingId] = useState(newId)

  const patch = (id: string, p: Partial<KV>): void => {
    if (id === pendingId) {
      onChange([...rows, { id, key: '', value: '', enabled: true, ...p }])
      setPendingId(newId())
      return
    }
    onChange(rows.map((r) => (r.id === id ? { ...r, ...p } : r)))
  }

  const all: (KV & { pending?: boolean })[] = [...rows, { id: pendingId, key: '', value: '', enabled: true, pending: true }]

  return (
    <div className="rounded-control border border-border overflow-hidden">
      {keySuggestions && (
        <datalist id={`${listId}-k`}>
          {keySuggestions.map((s) => (
            <option key={s} value={s} />
          ))}
        </datalist>
      )}
      {all.map((r) => {
        const values = valueSuggestions?.[r.key.trim().toLowerCase()]
        return (
          <div
            key={r.id}
            className={cn('group flex items-center border-b border-border last:border-b-0', !r.enabled && 'opacity-50')}
          >
            <div className="w-8 shrink-0 flex justify-center">
              {!r.pending && (
                <input
                  type="checkbox"
                  checked={r.enabled}
                  onChange={(e) => patch(r.id, { enabled: e.target.checked })}
                  aria-label={t('httpinspect.kv.enabled')}
                  className="accent-[rgb(var(--accent))] cursor-pointer"
                />
              )}
            </div>
            <input
              value={r.key}
              onChange={(e) => patch(r.id, { key: e.target.value })}
              placeholder={keyPlaceholder}
              list={keySuggestions ? `${listId}-k` : undefined}
              spellCheck={false}
              className={cn(cell, 'flex-1 min-w-0 border-l border-border')}
            />
            {values && (
              <datalist id={`${listId}-${r.id}`}>
                {values.map((s) => (
                  <option key={s} value={s} />
                ))}
              </datalist>
            )}
            <input
              value={r.value}
              onChange={(e) => patch(r.id, { value: e.target.value })}
              placeholder={valuePlaceholder}
              list={values ? `${listId}-${r.id}` : undefined}
              spellCheck={false}
              className={cn(cell, 'flex-[2] min-w-0 border-l border-border')}
            />
            <div className="w-8 shrink-0 flex justify-center">
              {!r.pending && (
                <button
                  onClick={() => onChange(rows.filter((x) => x.id !== r.id))}
                  aria-label={t('httpinspect.kv.remove')}
                  title={t('httpinspect.kv.remove')}
                  className="p-1 rounded text-muted opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:text-danger transition-opacity"
                >
                  <X size={13} />
                </button>
              )}
            </div>
          </div>
        )
      })}
    </div>
  )
}
