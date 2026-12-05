/**
 * Вкладки запроса: параметры URL, заголовки, тело, авторизация, настройки.
 * Параметры и адресная строка синхронизированы в обе стороны.
 */
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertTriangle, Check, Eye, EyeOff, Wand2 } from 'lucide-react'
import { Input, Pill, PillGroup, Toggle } from '@/components/ui'
import { cn } from '@/lib/cn'
import { KeyValueEditor } from './KeyValueEditor'
import { parseQuery, resolveRequest, withQuery, type AuthMode, type BodyMode, type KV, type RequestDraft } from './model'

export type RequestTab = 'params' | 'headers' | 'body' | 'auth' | 'settings'

const HEADER_NAMES = [
  'Accept',
  'Accept-Encoding',
  'Accept-Language',
  'Authorization',
  'Cache-Control',
  'Content-Type',
  'Cookie',
  'If-Modified-Since',
  'If-None-Match',
  'Origin',
  'Pragma',
  'Range',
  'Referer',
  'User-Agent',
  'X-Api-Key',
  'X-Forwarded-For',
  'X-Request-Id',
  'X-Requested-With'
]

const MIME = ['application/json', 'application/x-www-form-urlencoded', 'text/plain', 'text/html', 'application/xml', '*/*']
const HEADER_VALUES: Record<string, string[]> = {
  accept: MIME,
  'content-type': MIME,
  'cache-control': ['no-cache', 'no-store', 'max-age=0'],
  'accept-encoding': ['gzip, deflate, br', 'identity'],
  'x-requested-with': ['XMLHttpRequest']
}

const textareaCls =
  'w-full min-h-[140px] h-full px-3 py-2.5 rounded-control bg-surface-2 border border-border text-xs font-mono text-fg ' +
  'leading-relaxed outline-none focus:border-accent focus:shadow-focus-ring resize-none placeholder:text-muted/70'

/** Tab в textarea вставляет два пробела вместо ухода фокуса. */
function indentOnTab(e: KeyboardEvent<HTMLTextAreaElement>, set: (v: string) => void): void {
  if (e.key !== 'Tab' || e.shiftKey || e.ctrlKey || e.metaKey) return
  e.preventDefault()
  const el = e.currentTarget
  const { selectionStart: s, selectionEnd: end, value } = el
  set(value.slice(0, s) + '  ' + value.slice(end))
  requestAnimationFrame(() => el.setSelectionRange(s + 2, s + 2))
}

function jsonError(text: string): string | null {
  if (!text.trim()) return null
  try {
    JSON.parse(text)
    return null
  } catch (e) {
    return e instanceof Error ? e.message : String(e)
  }
}

export function RequestEditor({
  draft,
  setDraft,
  tab,
  setTab
}: {
  draft: RequestDraft
  setDraft: (patch: Partial<RequestDraft>) => void
  tab: RequestTab
  setTab: (t: RequestTab) => void
}): JSX.Element {
  const { t } = useTranslation()

  // ── Параметры ⇄ адресная строка ───────────────────────────────────────────
  const [params, setParams] = useState<KV[]>(() => parseQuery(draft.url))
  const ownUrl = useRef(draft.url)
  useEffect(() => {
    if (draft.url === ownUrl.current) return
    ownUrl.current = draft.url
    // Адрес поменяли снаружи (ввод, cURL, история) — перечитываем, сохраняя id по позиции.
    setParams((prev) => parseQuery(draft.url).map((p, i) => ({ ...p, id: prev[i]?.id ?? p.id })))
  }, [draft.url])
  const changeParams = (rows: KV[]): void => {
    setParams(rows)
    const url = withQuery(draft.url, rows.filter((r) => r.enabled))
    ownUrl.current = url
    setDraft({ url })
  }

  const bodyAllowed = draft.method !== 'GET' && draft.method !== 'HEAD'
  const autoHeaders = resolveRequest(draft).headers.slice(draft.headers.filter((h) => h.enabled && h.key.trim()).length)
  const enabledHeaders = draft.headers.filter((h) => h.enabled && h.key.trim()).length
  const err = draft.bodyMode === 'json' ? jsonError(draft.bodyText) : null
  const [showSecret, setShowSecret] = useState(false)

  const tabs: { id: RequestTab; label: string; badge?: string | number; dot?: boolean }[] = [
    { id: 'params', label: t('httpinspect.req.params'), badge: params.filter((p) => p.enabled && p.key).length || undefined },
    { id: 'headers', label: t('httpinspect.req.headers'), badge: enabledHeaders || undefined },
    { id: 'body', label: t('httpinspect.req.body'), dot: bodyAllowed && draft.bodyMode !== 'none' },
    { id: 'auth', label: t('httpinspect.req.auth'), dot: draft.auth.mode !== 'none' },
    { id: 'settings', label: t('httpinspect.req.settings'), dot: draft.insecure || !draft.followRedirects }
  ]

  const setAuth = (p: Partial<RequestDraft['auth']>): void => setDraft({ auth: { ...draft.auth, ...p } })

  return (
    <div className="flex flex-col min-h-0 h-full">
      <div role="tablist" className="flex items-center gap-0.5 border-b border-border px-1 shrink-0">
        {tabs.map((x) => (
          <button
            key={x.id}
            role="tab"
            aria-selected={tab === x.id}
            onClick={() => setTab(x.id)}
            className={cn(
              'relative h-9 px-3 text-xs font-medium flex items-center gap-1.5 transition-colors',
              tab === x.id ? 'text-fg' : 'text-muted hover:text-fg'
            )}
          >
            {x.label}
            {x.badge !== undefined && <span className="text-[10px] tabular-nums text-accent">{x.badge}</span>}
            {x.dot && <span className="w-1.5 h-1.5 rounded-full bg-accent" />}
            {tab === x.id && <span className="absolute left-2 right-2 -bottom-px h-0.5 rounded-full bg-accent" />}
          </button>
        ))}
      </div>

      <div className="flex-1 min-h-0 overflow-y-auto p-3">
        {tab === 'params' && (
          <KeyValueEditor
            rows={params}
            onChange={changeParams}
            keyPlaceholder={t('httpinspect.kv.param')}
            valuePlaceholder={t('httpinspect.kv.value')}
          />
        )}

        {tab === 'headers' && (
          <div className="space-y-2">
            <KeyValueEditor
              rows={draft.headers}
              onChange={(headers) => setDraft({ headers })}
              keyPlaceholder={t('httpinspect.kv.header')}
              valuePlaceholder={t('httpinspect.kv.value')}
              keySuggestions={HEADER_NAMES}
              valueSuggestions={HEADER_VALUES}
            />
            {autoHeaders.length > 0 && (
              <div className="text-[11px] text-muted px-1">
                <span>{t('httpinspect.req.autoHeaders')}</span>{' '}
                {autoHeaders.map((h) => (
                  <code key={h.key} className="font-mono text-fg/80 mr-3">
                    {h.key}: {h.key === 'Authorization' ? h.value.split(' ')[0] + ' •••' : h.value}
                  </code>
                ))}
              </div>
            )}
          </div>
        )}

        {tab === 'body' && (
          <div className="flex flex-col h-full gap-2">
            <div className="flex items-center gap-2 flex-wrap">
              <PillGroup>
                {(['none', 'json', 'form', 'text'] as BodyMode[]).map((m) => (
                  <Pill key={m} active={draft.bodyMode === m} onClick={() => setDraft({ bodyMode: m })}>
                    {t(`httpinspect.bodyMode.${m}`)}
                  </Pill>
                ))}
              </PillGroup>
              {draft.bodyMode === 'json' && draft.bodyText.trim() && (
                <div className="ml-auto flex items-center gap-2">
                  {err ? (
                    <span className="text-[11px] text-danger flex items-center gap-1 max-w-[320px] truncate" title={err}>
                      <AlertTriangle size={12} className="shrink-0" /> {err}
                    </span>
                  ) : (
                    <span className="text-[11px] text-ok flex items-center gap-1">
                      <Check size={12} /> {t('httpinspect.req.jsonValid')}
                    </span>
                  )}
                  <button
                    disabled={!!err}
                    onClick={() => setDraft({ bodyText: JSON.stringify(JSON.parse(draft.bodyText), null, 2) })}
                    className="text-[11px] text-accent hover:underline disabled:opacity-40 disabled:no-underline flex items-center gap-1"
                  >
                    <Wand2 size={12} /> {t('httpinspect.req.format')}
                  </button>
                  <button
                    disabled={!!err}
                    onClick={() => setDraft({ bodyText: JSON.stringify(JSON.parse(draft.bodyText)) })}
                    className="text-[11px] text-muted hover:text-fg disabled:opacity-40"
                  >
                    {t('httpinspect.req.minify')}
                  </button>
                </div>
              )}
            </div>
            {!bodyAllowed && draft.bodyMode !== 'none' && (
              <p className="text-[11px] text-warn">{t('httpinspect.req.noBodyForMethod', { method: draft.method })}</p>
            )}
            {draft.bodyMode === 'none' && <p className="text-xs text-muted py-6 text-center">{t('httpinspect.req.noBody')}</p>}
            {(draft.bodyMode === 'json' || draft.bodyMode === 'text') && (
              <textarea
                value={draft.bodyText}
                onChange={(e) => setDraft({ bodyText: e.target.value })}
                onKeyDown={(e) => indentOnTab(e, (bodyText) => setDraft({ bodyText }))}
                placeholder={draft.bodyMode === 'json' ? '{\n  "key": "value"\n}' : t('httpinspect.req.textPlaceholder')}
                spellCheck={false}
                className={cn(textareaCls, 'flex-1', err && 'border-danger/60')}
              />
            )}
            {draft.bodyMode === 'form' && (
              <KeyValueEditor
                rows={draft.form}
                onChange={(form) => setDraft({ form })}
                keyPlaceholder={t('httpinspect.kv.field')}
                valuePlaceholder={t('httpinspect.kv.value')}
              />
            )}
          </div>
        )}

        {tab === 'auth' && (
          <div className="space-y-3 max-w-lg">
            <PillGroup>
              {(['none', 'bearer', 'basic'] as AuthMode[]).map((m) => (
                <Pill key={m} active={draft.auth.mode === m} onClick={() => setAuth({ mode: m })}>
                  {t(`httpinspect.authMode.${m}`)}
                </Pill>
              ))}
            </PillGroup>
            {draft.auth.mode === 'none' && <p className="text-xs text-muted">{t('httpinspect.req.authNone')}</p>}
            {draft.auth.mode === 'bearer' && (
              <SecretField
                label={t('httpinspect.req.token')}
                value={draft.auth.token}
                onChange={(token) => setAuth({ token })}
                show={showSecret}
                toggle={() => setShowSecret((v) => !v)}
              />
            )}
            {draft.auth.mode === 'basic' && (
              <div className="grid grid-cols-2 gap-2">
                <label className="block">
                  <span className="text-[11px] text-muted mb-1 block">{t('httpinspect.req.username')}</span>
                  <Input value={draft.auth.username} onChange={(e) => setAuth({ username: e.target.value })} className="h-8 text-xs" />
                </label>
                <SecretField
                  label={t('httpinspect.req.password')}
                  value={draft.auth.password}
                  onChange={(password) => setAuth({ password })}
                  show={showSecret}
                  toggle={() => setShowSecret((v) => !v)}
                />
              </div>
            )}
            {draft.auth.mode !== 'none' && <p className="text-[11px] text-muted">{t('httpinspect.req.authNote')}</p>}
          </div>
        )}

        {tab === 'settings' && (
          <div className="space-y-4 max-w-lg">
            <label className="flex items-center justify-between gap-4">
              <span className="text-xs">
                {t('httpinspect.req.timeout')}
                <span className="block text-[11px] text-muted">{t('httpinspect.req.timeoutHint')}</span>
              </span>
              <span className="flex items-center gap-1.5">
                <Input
                  type="number"
                  min={1}
                  max={300}
                  value={Math.round(draft.timeoutMs / 1000)}
                  onChange={(e) => setDraft({ timeoutMs: Math.min(300, Math.max(1, Number(e.target.value) || 1)) * 1000 })}
                  className="h-8 w-20 text-xs text-right"
                />
                <span className="text-xs text-muted">{t('httpinspect.req.sec')}</span>
              </span>
            </label>
            <div className="flex items-center justify-between gap-4">
              <span className="text-xs">
                {t('httpinspect.followRedirects')}
                <span className="block text-[11px] text-muted">{t('httpinspect.req.redirectsHint')}</span>
              </span>
              <Toggle checked={draft.followRedirects} onChange={(followRedirects) => setDraft({ followRedirects })} label={t('httpinspect.followRedirects')} />
            </div>
            <div className="flex items-center justify-between gap-4">
              <span className="text-xs">
                {t('httpinspect.req.insecure')}
                <span className="block text-[11px] text-muted">{t('httpinspect.req.insecureHint')}</span>
              </span>
              <Toggle checked={draft.insecure} onChange={(insecure) => setDraft({ insecure })} label={t('httpinspect.req.insecure')} />
            </div>
            {draft.insecure && (
              <p className="text-[11px] text-warn flex items-start gap-1.5">
                <AlertTriangle size={12} className="shrink-0 mt-px" /> {t('httpinspect.req.insecureWarn')}
              </p>
            )}
          </div>
        )}
      </div>
    </div>
  )
}

function SecretField({
  label,
  value,
  onChange,
  show,
  toggle
}: {
  label: string
  value: string
  onChange: (v: string) => void
  show: boolean
  toggle: () => void
}): JSX.Element {
  const { t } = useTranslation()
  return (
    <label className="block">
      <span className="text-[11px] text-muted mb-1 block">{label}</span>
      <span className="relative block">
        <Input
          type={show ? 'text' : 'password'}
          value={value}
          onChange={(e) => onChange(e.target.value)}
          autoComplete="off"
          spellCheck={false}
          className="h-8 text-xs pr-8"
        />
        <button
          type="button"
          onClick={toggle}
          aria-label={show ? t('httpinspect.req.hide') : t('httpinspect.req.show')}
          className="absolute right-1.5 top-1/2 -translate-y-1/2 p-1 text-muted hover:text-fg"
        >
          {show ? <EyeOff size={13} /> : <Eye size={13} />}
        </button>
      </span>
    </label>
  )
}
