/** Боковая панель истории: поиск, повтор одним кликом, удаление. */
import { useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { History, Search, Trash2, X } from 'lucide-react'
import { cn } from '@/lib/cn'
import type { HistoryEntry } from '@/store/httpinspect'
import { METHOD_COLOR } from './model'
import { statusTone } from './ResponseView'

function splitUrl(url: string): { host: string; path: string } {
  const m = /^(?:[a-z][a-z0-9+.-]*:\/\/)?([^/?#]*)(.*)$/i.exec(url.trim())
  return { host: m?.[1] ?? url, path: m?.[2] || '/' }
}

function relTime(ts: number, locale: string): string {
  const diff = (ts - Date.now()) / 1000
  const rtf = new Intl.RelativeTimeFormat(locale, { numeric: 'auto', style: 'narrow' })
  const abs = Math.abs(diff)
  if (abs < 60) return rtf.format(Math.round(diff), 'second')
  if (abs < 3600) return rtf.format(Math.round(diff / 60), 'minute')
  if (abs < 86400) return rtf.format(Math.round(diff / 3600), 'hour')
  return rtf.format(Math.round(diff / 86400), 'day')
}

const toneText = { ok: 'text-ok', warn: 'text-warn', danger: 'text-danger', accent: 'text-accent' }

export function HistoryPanel({
  entries,
  activeUrl,
  onPick,
  onRemove,
  onClear
}: {
  entries: HistoryEntry[]
  activeUrl: string
  onPick: (e: HistoryEntry) => void
  onRemove: (id: string) => void
  onClear: () => void
}): JSX.Element {
  const { t, i18n } = useTranslation()
  const [q, setQ] = useState('')
  const [confirmClear, setConfirmClear] = useState(false)
  const list = useMemo(
    () => entries.filter((e) => !q || `${e.draft.method} ${e.draft.url}`.toLowerCase().includes(q.toLowerCase())),
    [entries, q]
  )

  return (
    <aside className="w-64 shrink-0 border-r border-border bg-surface/40 flex flex-col min-h-0">
      <div className="h-11 px-3 flex items-center gap-2 border-b border-border shrink-0">
        <History size={14} className="text-muted" />
        <span className="text-xs font-medium">{t('httpinspect.history.title')}</span>
        <span className="text-[10px] text-muted tabular-nums">{entries.length || ''}</span>
        {entries.length > 0 &&
          (confirmClear ? (
            <span className="ml-auto flex items-center gap-1.5 text-[11px]">
              <button onClick={() => (onClear(), setConfirmClear(false))} className="text-danger hover:underline">
                {t('httpinspect.history.clearConfirm')}
              </button>
              <button onClick={() => setConfirmClear(false)} className="text-muted hover:text-fg" aria-label={t('httpinspect.cancel')}>
                <X size={12} />
              </button>
            </span>
          ) : (
            <button
              onClick={() => setConfirmClear(true)}
              title={t('httpinspect.history.clear')}
              aria-label={t('httpinspect.history.clear')}
              className="ml-auto p-1 rounded text-muted hover:text-danger"
            >
              <Trash2 size={13} />
            </button>
          ))}
      </div>
      {entries.length > 0 && (
        <div className="p-2 shrink-0">
          <div className="relative">
            <Search size={12} className="absolute left-2 top-1/2 -translate-y-1/2 text-muted" />
            <input
              value={q}
              onChange={(e) => setQ(e.target.value)}
              placeholder={t('httpinspect.history.search')}
              className="h-7 w-full pl-7 pr-2 rounded-control bg-surface-2 border border-border text-xs outline-none focus:border-accent"
            />
          </div>
        </div>
      )}
      <div className="flex-1 min-h-0 overflow-y-auto px-1.5 pb-2">
        {!entries.length && <p className="text-[11px] text-muted/80 px-3 py-6 text-center leading-relaxed">{t('httpinspect.history.empty')}</p>}
        {list.map((e) => {
          const { host, path } = splitUrl(e.draft.url)
          const active = e.draft.url === activeUrl
          return (
            <div
              key={e.id}
              role="button"
              tabIndex={0}
              onClick={() => onPick(e)}
              onKeyDown={(ev) => (ev.key === 'Enter' || ev.key === ' ') && (ev.preventDefault(), onPick(e))}
              title={e.draft.url}
              className={cn(
                'group relative rounded-control px-2 py-1.5 cursor-pointer outline-none focus-visible:shadow-focus-ring',
                active ? 'bg-accent/10' : 'hover:bg-surface-2'
              )}
            >
              <div className="flex items-center gap-1.5">
                <span className={cn('text-[10px] font-mono font-semibold w-11 shrink-0', METHOD_COLOR[e.draft.method])}>
                  {e.draft.method === 'OPTIONS' ? 'OPT' : e.draft.method === 'DELETE' ? 'DEL' : e.draft.method}
                </span>
                <span className="text-xs font-mono truncate text-fg">{path}</span>
              </div>
              <div className="flex items-center gap-1.5 pl-[50px] text-[10px] text-muted">
                <span className="truncate">{host}</span>
                <span className="ml-auto shrink-0 flex items-center gap-1.5 group-hover:opacity-0">
                  {e.status !== undefined ? (
                    <span className={cn('tabular-nums font-medium', toneText[statusTone(e.status)])}>{e.status}</span>
                  ) : (
                    <span className="text-danger">{t('httpinspect.history.failed')}</span>
                  )}
                  <span>{relTime(e.ts, i18n.language)}</span>
                </span>
              </div>
              <button
                onClick={(ev) => (ev.stopPropagation(), onRemove(e.id))}
                aria-label={t('httpinspect.history.remove')}
                title={t('httpinspect.history.remove')}
                className="absolute right-1.5 bottom-1 p-0.5 rounded text-muted hover:text-danger opacity-0 group-hover:opacity-100 focus-visible:opacity-100"
              >
                <X size={12} />
              </button>
            </div>
          )
        })}
        {entries.length > 0 && !list.length && <p className="text-[11px] text-muted px-3 py-4 text-center">{t('httpinspect.res.nothingFound')}</p>}
      </div>
    </aside>
  )
}
