/**
 * Ответ: строка статуса, полоса таймингов (редиректы → ожидание → загрузка)
 * и вкладки — тело, заголовки, cookies, редиректы, безопасность.
 */
import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import {
  ArrowRight,
  Check,
  ChevronDown,
  ChevronUp,
  FileQuestion,
  Save,
  Search,
  ShieldAlert,
  ShieldCheck,
  WrapText
} from 'lucide-react'
import type { HttpResponseResult } from '@shared/httpinspect-types'
import { Badge, CopyButton, Pill, PillGroup } from '@/components/ui'
import { cn } from '@/lib/cn'
import { BodyViewer, findMatches } from './BodyViewer'
import { responseCookies } from './cookies'
import { download, ts } from '@/lib/export'

type Tab = 'body' | 'headers' | 'cookies' | 'redirects' | 'security'
type BodyView = 'pretty' | 'raw' | 'preview'

export function statusTone(status: number): 'ok' | 'warn' | 'danger' | 'accent' {
  if (status < 200) return 'accent'
  if (status < 300) return 'ok'
  if (status < 400) return 'warn'
  return 'danger'
}

export function formatBytes(n: number): string {
  if (n < 1024) return `${n} B`
  if (n < 1024 * 1024) return `${(n / 1024).toFixed(1)} KB`
  return `${(n / (1024 * 1024)).toFixed(2)} MB`
}

export const formatMs = (ms: number): string => (ms < 1000 ? `${ms} ms` : `${(ms / 1000).toFixed(2)} s`)

const BINARY_TYPE = /^(image|audio|video|font)\/|octet-stream|application\/(pdf|zip|gzip|x-tar|x-7z|wasm|vnd\.)/i

function looksBinary(body: string, contentType: string): boolean {
  if (BINARY_TYPE.test(contentType)) return true
  const sample = body.slice(0, 4000)
  if (sample.includes('\u0000')) return true
  const bad = (sample.match(/�/g) ?? []).length
  return sample.length > 0 && bad / sample.length > 0.02
}

/** Полоса таймингов: каждый редирект, ожидание финального ответа, загрузка тела. */
function TimingBar({ r }: { r: HttpResponseResult }): JSX.Element {
  const { t } = useTranslation()
  const hopsMs = r.redirectChain.reduce((s, h) => s + h.timeMs, 0)
  const wait = Math.max(0, r.ttfbMs - hopsMs)
  const download = Math.max(0, r.elapsedMs - r.ttfbMs)
  const total = Math.max(1, hopsMs + wait + download)
  const parts = [
    ...r.redirectChain.map((h, i) => ({
      key: `h${i}`,
      ms: h.timeMs,
      cls: 'bg-warn/70',
      title: `${t('httpinspect.res.redirectHop', { n: i + 1 })} · ${h.status} · ${formatMs(h.timeMs)}`
    })),
    { key: 'wait', ms: wait, cls: 'bg-accent', title: `${t('httpinspect.res.wait')} · ${formatMs(wait)}` },
    { key: 'dl', ms: download, cls: 'bg-ok', title: `${t('httpinspect.res.download')} · ${formatMs(download)}` }
  ]
  return (
    <div className="space-y-1">
      <div className="flex h-1.5 rounded-full overflow-hidden bg-surface-3 gap-px">
        {parts.map((p) => (
          <div
            key={p.key}
            title={p.title}
            className={cn(p.cls, 'h-full transition-[width] duration-300')}
            style={{ width: `${(p.ms / total) * 100}%`, minWidth: p.ms > 0 ? 3 : 0 }}
          />
        ))}
      </div>
      <div className="flex items-center gap-3 text-[10px] text-muted">
        {r.redirectChain.length > 0 && (
          <span className="flex items-center gap-1">
            <i className="w-2 h-2 rounded-sm bg-warn/70" /> {t('httpinspect.res.redirectsLegend')} {formatMs(hopsMs)}
          </span>
        )}
        <span className="flex items-center gap-1">
          <i className="w-2 h-2 rounded-sm bg-accent" /> {t('httpinspect.res.wait')} {formatMs(wait)}
        </span>
        <span className="flex items-center gap-1">
          <i className="w-2 h-2 rounded-sm bg-ok" /> {t('httpinspect.res.download')} {formatMs(download)}
        </span>
      </div>
    </div>
  )
}

function Meta({ label, value, mono = true }: { label: string; value: string; mono?: boolean }): JSX.Element {
  return (
    <span className="flex flex-col min-w-0">
      <span className="text-[10px] uppercase tracking-wider text-muted">{label}</span>
      <span className={cn('text-xs text-fg truncate', mono && 'font-mono tabular-nums')} title={value}>
        {value}
      </span>
    </span>
  )
}

export function ResponseView({ r, requestUrl }: { r: HttpResponseResult; requestUrl: string }): JSX.Element {
  const { t } = useTranslation()
  const [tab, setTab] = useState<Tab>('body')
  const contentType = r.headers.find((h) => h.key.toLowerCase() === 'content-type')?.value ?? ''
  const isHtml = /text\/html|application\/xhtml/i.test(contentType)
  const binary = useMemo(() => looksBinary(r.body, contentType), [r.body, contentType])
  const cookies = useMemo(() => responseCookies(r.headers), [r.headers])
  const securityOk = r.securityHeaders.filter((h) => h.present).length

  const [view, setView] = useState<BodyView>(r.isJson ? 'pretty' : 'raw')
  const [showBinary, setShowBinary] = useState(false)
  const [wrap, setWrap] = useState(true)
  const [query, setQuery] = useState('')
  const [current, setCurrent] = useState(0)
  const [headerFilter, setHeaderFilter] = useState('')

  // Новый ответ — сбрасываем вид под его тип.
  useEffect(() => {
    setView(r.isJson ? 'pretty' : 'raw')
    setShowBinary(false)
    setCurrent(0)
  }, [r])

  const text = useMemo(() => {
    if (view !== 'pretty' || !r.isJson) return r.body
    try {
      return JSON.stringify(JSON.parse(r.body), null, 2)
    } catch {
      return r.body
    }
  }, [r.body, r.isJson, view])
  const matches = useMemo(() => findMatches(text, query), [text, query])
  useEffect(() => setCurrent(0), [query, text])
  const step = (d: number): void => {
    if (matches.length) setCurrent((c) => (c + d + matches.length) % matches.length)
  }

  const headers = r.headers.filter(
    (h) => !headerFilter || `${h.key}: ${h.value}`.toLowerCase().includes(headerFilter.toLowerCase())
  )

  const tabs: { id: Tab; label: string; badge?: string }[] = [
    { id: 'body', label: t('httpinspect.tabBody') },
    { id: 'headers', label: t('httpinspect.tabHeaders'), badge: String(r.headers.length) },
    { id: 'cookies', label: t('httpinspect.res.cookies'), badge: cookies.length ? String(cookies.length) : undefined },
    {
      id: 'redirects',
      label: t('httpinspect.res.redirects'),
      badge: r.redirectChain.length ? String(r.redirectChain.length) : undefined
    },
    { id: 'security', label: t('httpinspect.tabSecurity'), badge: `${securityOk}/${r.securityHeaders.length}` }
  ]

  return (
    <div className="flex flex-col h-full min-h-0">
      {/* ── Статус ── */}
      <div className="px-4 pt-3 pb-3 space-y-3 border-b border-border shrink-0">
        <div className="flex items-end gap-5 flex-wrap">
          <div className="flex items-center gap-2">
            <span
              className={cn(
                'text-2xl font-semibold tabular-nums leading-none',
                { ok: 'text-ok', warn: 'text-warn', danger: 'text-danger', accent: 'text-accent' }[statusTone(r.status)]
              )}
            >
              {r.status}
            </span>
            <span className="text-sm text-muted">{r.statusText}</span>
          </div>
          <Meta label={t('httpinspect.res.time')} value={formatMs(r.elapsedMs)} />
          <Meta label="TTFB" value={formatMs(r.ttfbMs)} />
          <Meta label={t('httpinspect.res.size')} value={formatBytes(r.sizeBytes)} />
          <Meta label={t('httpinspect.res.protocol')} value={r.httpVersion} />
          {r.remoteAddr && <Meta label={t('httpinspect.res.server')} value={r.remoteAddr} />}
        </div>
        <TimingBar r={r} />
        {r.finalUrl && r.finalUrl !== requestUrl.trim() && (
          <div className="flex items-center gap-1.5 text-[11px] text-muted min-w-0">
            <ArrowRight size={12} className="shrink-0" />
            <span className="font-mono truncate" title={r.finalUrl}>
              {r.finalUrl}
            </span>
            <CopyButton value={r.finalUrl} size={11} className="w-5 h-5" />
          </div>
        )}
      </div>

      {/* ── Вкладки ── */}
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
            {x.badge && <span className="text-[10px] tabular-nums text-muted">{x.badge}</span>}
            {tab === x.id && <span className="absolute left-2 right-2 -bottom-px h-0.5 rounded-full bg-accent" />}
          </button>
        ))}
      </div>

      <div className="flex-1 min-h-0 flex flex-col">
        {tab === 'body' && (
          <>
            <div className="flex items-center gap-2 px-3 py-2 border-b border-border shrink-0 flex-wrap">
              <PillGroup>
                {r.isJson && (
                  <Pill active={view === 'pretty'} onClick={() => setView('pretty')}>
                    {t('httpinspect.res.pretty')}
                  </Pill>
                )}
                <Pill active={view === 'raw'} onClick={() => setView('raw')}>
                  {t('httpinspect.res.raw')}
                </Pill>
                {isHtml && !binary && (
                  <Pill active={view === 'preview'} onClick={() => setView('preview')}>
                    {t('httpinspect.res.preview')}
                  </Pill>
                )}
              </PillGroup>
              {view !== 'preview' && (
                <>
                  <div className="relative ml-auto">
                    <Search size={12} className="absolute left-2 top-1/2 -translate-y-1/2 text-muted" />
                    <input
                      value={query}
                      onChange={(e) => setQuery(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === 'Enter') step(e.shiftKey ? -1 : 1)
                        if (e.key === 'Escape') setQuery('')
                      }}
                      placeholder={t('httpinspect.res.search')}
                      spellCheck={false}
                      className="h-7 w-48 pl-7 pr-14 rounded-control bg-surface-2 border border-border text-xs outline-none focus:border-accent"
                    />
                    {query && (
                      <span className="absolute right-2 top-1/2 -translate-y-1/2 text-[10px] tabular-nums text-muted">
                        {matches.length ? `${current + 1}/${matches.length}` : '0'}
                      </span>
                    )}
                  </div>
                  <button
                    onClick={() => step(-1)}
                    disabled={!matches.length}
                    aria-label={t('httpinspect.res.prevMatch')}
                    className="p-1 rounded text-muted hover:text-fg disabled:opacity-30"
                  >
                    <ChevronUp size={14} />
                  </button>
                  <button
                    onClick={() => step(1)}
                    disabled={!matches.length}
                    aria-label={t('httpinspect.res.nextMatch')}
                    className="p-1 rounded text-muted hover:text-fg disabled:opacity-30"
                  >
                    <ChevronDown size={14} />
                  </button>
                  <button
                    onClick={() => setWrap((w) => !w)}
                    aria-pressed={wrap}
                    title={t('httpinspect.res.wrap')}
                    className={cn('p-1 rounded hover:text-fg', wrap ? 'text-accent' : 'text-muted')}
                  >
                    <WrapText size={14} />
                  </button>
                </>
              )}
              {r.body && <CopyButton value={text} className={view === 'preview' ? 'ml-auto' : ''} />}
              {r.body && !binary && (
                <button
                  onClick={() => void download(`netpulse-response-${ts()}.${r.isJson ? 'json' : isHtml ? 'html' : 'txt'}`, text)}
                  title={t('httpinspect.res.saveBody')}
                  aria-label={t('httpinspect.res.saveBody')}
                  className="inline-flex items-center justify-center w-6 h-6 rounded-md text-muted hover:text-fg hover:bg-surface-2"
                >
                  <Save size={13} />
                </button>
              )}
            </div>
            {r.bodyTruncated && <p className="text-[11px] text-warn px-3 pt-2">{t('httpinspect.bodyTruncated')}</p>}
            <div className="flex-1 min-h-0 overflow-auto">
              {!r.body ? (
                <p className="text-xs text-muted text-center py-10">{t('httpinspect.emptyBody')}</p>
              ) : binary && !showBinary ? (
                <div className="flex flex-col items-center gap-2 py-10 text-center">
                  <FileQuestion size={26} strokeWidth={1.5} className="text-muted/60" />
                  <p className="text-sm text-muted">{t('httpinspect.res.binary', { type: contentType || '—', size: formatBytes(r.sizeBytes) })}</p>
                  <button onClick={() => setShowBinary(true)} className="text-xs text-accent hover:underline">
                    {t('httpinspect.res.showAsText')}
                  </button>
                </div>
              ) : view === 'preview' ? (
                // Без allow-scripts: страница показывается, но её JS не выполняется.
                <iframe title="preview" sandbox="" srcDoc={r.body} className="w-full h-full bg-white" />
              ) : (
                <BodyViewer text={text} json={view === 'pretty'} wrap={wrap} matches={matches} current={current} />
              )}
            </div>
          </>
        )}

        {tab === 'headers' && (
          <div className="flex-1 min-h-0 overflow-auto">
            <div className="flex items-center gap-2 px-3 py-2 border-b border-border sticky top-0 bg-bg z-10">
              <div className="relative flex-1 max-w-xs">
                <Search size={12} className="absolute left-2 top-1/2 -translate-y-1/2 text-muted" />
                <input
                  value={headerFilter}
                  onChange={(e) => setHeaderFilter(e.target.value)}
                  placeholder={t('httpinspect.res.filterHeaders')}
                  className="h-7 w-full pl-7 pr-2 rounded-control bg-surface-2 border border-border text-xs outline-none focus:border-accent"
                />
              </div>
              <span className="ml-auto text-[11px] text-muted">{t('httpinspect.res.copyAll')}</span>
              <CopyButton value={r.headers.map((h) => `${h.key}: ${h.value}`).join('\n')} />
            </div>
            <table className="w-full text-xs font-mono">
              <tbody>
                {headers.map((h, i) => (
                  <tr key={i} className="group border-b border-border/60 hover:bg-surface-2/60">
                    <td className="px-3 py-1.5 text-muted whitespace-nowrap align-top w-1">{h.key}</td>
                    <td className="px-3 py-1.5 break-all text-fg">{h.value}</td>
                    <td className="pr-2 w-8 align-top">
                      <CopyButton value={h.value} size={11} className="w-5 h-5 opacity-0 group-hover:opacity-100" />
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            {!headers.length && <p className="text-xs text-muted text-center py-8">{t('httpinspect.res.nothingFound')}</p>}
          </div>
        )}

        {tab === 'cookies' && (
          <div className="flex-1 min-h-0 overflow-auto">
            {!cookies.length ? (
              <p className="text-xs text-muted text-center py-10">{t('httpinspect.res.noCookies')}</p>
            ) : (
              <table className="w-full text-xs">
                <thead className="text-[10px] uppercase tracking-wider text-muted">
                  <tr className="border-b border-border">
                    <th className="text-left font-medium px-3 py-2">{t('httpinspect.res.cookieName')}</th>
                    <th className="text-left font-medium px-3 py-2">{t('httpinspect.kv.value')}</th>
                    <th className="text-left font-medium px-3 py-2">Domain / Path</th>
                    <th className="text-left font-medium px-3 py-2">{t('httpinspect.res.expires')}</th>
                    <th className="text-left font-medium px-3 py-2">{t('httpinspect.res.flags')}</th>
                  </tr>
                </thead>
                <tbody>
                  {cookies.map((c, i) => (
                    <tr key={i} className="border-b border-border/60 align-top">
                      <td className="px-3 py-2 font-mono text-fg whitespace-nowrap">{c.name}</td>
                      <td className="px-3 py-2 font-mono text-muted break-all max-w-[280px]">{c.value || '—'}</td>
                      <td className="px-3 py-2 font-mono text-muted whitespace-nowrap">
                        {c.domain ?? '—'} {c.path ?? ''}
                      </td>
                      <td className="px-3 py-2 text-muted whitespace-nowrap">
                        {c.maxAge ? `max-age=${c.maxAge}` : c.expires ?? t('httpinspect.res.session')}
                      </td>
                      <td className="px-3 py-2">
                        <div className="flex gap-1 flex-wrap">
                          <Badge tone={c.secure ? 'ok' : 'warn'}>Secure</Badge>
                          <Badge tone={c.httpOnly ? 'ok' : 'warn'}>HttpOnly</Badge>
                          <Badge tone={c.sameSite ? 'ok' : 'neutral'}>SameSite{c.sameSite ? `=${c.sameSite}` : ''}</Badge>
                        </div>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
            )}
          </div>
        )}

        {tab === 'redirects' && (
          <div className="flex-1 min-h-0 overflow-auto p-3">
            {!r.redirectChain.length ? (
              <p className="text-xs text-muted text-center py-8">{t('httpinspect.res.noRedirects')}</p>
            ) : (
              <ol className="relative space-y-2 pl-5 before:absolute before:left-[7px] before:top-2 before:bottom-2 before:w-px before:bg-border">
                {r.redirectChain.map((h, i) => (
                  <li key={i} className="relative">
                    <span className="absolute -left-5 top-1.5 w-3.5 h-3.5 rounded-full border-2 border-warn bg-bg" />
                    <div className="flex items-center gap-2 text-xs">
                      <Badge tone="warn">{h.status}</Badge>
                      <span className="font-mono truncate text-fg" title={h.url}>
                        {h.url}
                      </span>
                      <span className="ml-auto text-[11px] text-muted tabular-nums shrink-0">{formatMs(h.timeMs)}</span>
                    </div>
                    <div className="text-[11px] text-muted font-mono truncate mt-0.5" title={h.location}>
                      Location: {h.location}
                    </div>
                  </li>
                ))}
                <li className="relative">
                  <span className="absolute -left-5 top-1.5 w-3.5 h-3.5 rounded-full border-2 border-ok bg-ok/30" />
                  <div className="flex items-center gap-2 text-xs">
                    <Badge tone={statusTone(r.status) === 'accent' ? 'accent' : statusTone(r.status)}>{r.status}</Badge>
                    <span className="font-mono truncate text-fg" title={r.finalUrl}>
                      {r.finalUrl}
                    </span>
                  </div>
                </li>
              </ol>
            )}
          </div>
        )}

        {tab === 'security' && (
          <div className="flex-1 min-h-0 overflow-auto p-3 space-y-3">
            <div className="flex items-center gap-3">
              <div className="flex-1 h-1.5 rounded-full bg-surface-3 overflow-hidden">
                <div
                  className={cn('h-full rounded-full', securityOk >= 5 ? 'bg-ok' : securityOk >= 3 ? 'bg-warn' : 'bg-danger')}
                  style={{ width: `${(securityOk / Math.max(1, r.securityHeaders.length)) * 100}%` }}
                />
              </div>
              <span className="text-xs text-muted tabular-nums">
                {t('httpinspect.res.securityScore', { ok: securityOk, total: r.securityHeaders.length })}
              </span>
            </div>
            <div className="grid gap-2 md:grid-cols-2">
              {r.securityHeaders.map((h) => (
                <div key={h.name} className="rounded-card border border-border bg-surface p-3 flex items-start gap-2.5">
                  {h.present ? (
                    <ShieldCheck size={16} className="text-ok shrink-0 mt-0.5" />
                  ) : (
                    <ShieldAlert size={16} className="text-warn shrink-0 mt-0.5" />
                  )}
                  <div className="min-w-0">
                    <div className="flex items-center gap-2">
                      <span className="text-xs font-mono font-medium text-fg">{h.name}</span>
                      {h.present ? (
                        <Check size={12} className="text-ok" />
                      ) : (
                        <span className="text-[10px] text-warn uppercase tracking-wider">{t('httpinspect.missing')}</span>
                      )}
                    </div>
                    {h.value && <p className="text-[11px] text-muted font-mono break-all mt-0.5">{h.value}</p>}
                    <p className="text-[11px] text-muted mt-1">{t(`httpinspect.sec.${h.name}`, { defaultValue: h.recommendation })}</p>
                  </div>
                </div>
              ))}
            </div>
          </div>
        )}
      </div>
    </div>
  )
}
