/**
 * HTTP-инспектор — небольшой API-клиент.
 *
 *  ┌──────────┬──────────────────────────────────────────────┐
 *  │ История  │ [GET ▾] [ адрес или curl …        ] [Send]   │
 *  │ (50 шт., │ Параметры · Заголовки · Тело · Авториз. · ⚙  │
 *  │  поиск)  ├─────────────── перетаскиваемый разделитель ──┤
 *  │          │ 200 OK · время · TTFB · размер · протокол    │
 *  │          │ Тело · Заголовки · Cookies · Редиректы · Без.│
 *  └──────────┴──────────────────────────────────────────────┘
 *
 * Ctrl+Enter — отправить, Esc — отменить запрос в полёте. Вставка команды
 * `curl …` в адресную строку разбирает её в запрос.
 */
import { useCallback, useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { AlertCircle, FilePlus2, Import, Loader2, Send, Square, Terminal, Webhook, X } from 'lucide-react'
import type { HttpMethod } from '@shared/httpinspect-types'
import { Button, Modal } from '@/components/ui'
import { cn } from '@/lib/cn'
import { useHttpInspectStore } from '@/store/httpinspect'
import { emptyDraft, METHOD_COLOR, METHODS } from '@/components/http/model'
import { looksLikeCurl, parseCurl, toCurl } from '@/components/http/curl'
import { RequestEditor, type RequestTab } from '@/components/http/RequestEditor'
import { ResponseView } from '@/components/http/ResponseView'
import { HistoryPanel } from '@/components/http/HistoryPanel'

const SPLIT_KEY = 'netpulse.http.split'

function readSplit(): number {
  try {
    const v = Number(localStorage.getItem(SPLIT_KEY))
    return v >= 120 && v <= 900 ? v : 250
  } catch {
    return 250
  }
}

function Kbd({ children }: { children: string }): JSX.Element {
  return (
    <kbd className="px-1.5 py-0.5 rounded border border-border bg-surface-2 text-[10px] font-mono text-fg/80">{children}</kbd>
  )
}

export function HttpInspectorPage(): JSX.Element {
  const { t } = useTranslation()
  const { draft, response, error, loading, history, setDraft, replaceDraft, send, cancel, removeHistory, clearHistory } =
    useHttpInspectStore()
  const [tab, setTab] = useState<RequestTab>('params')
  const [notice, setNotice] = useState<{ text: string; tone: 'ok' | 'danger' } | null>(null)
  const [curlOpen, setCurlOpen] = useState(false)
  const [curlText, setCurlText] = useState('')
  const [curlError, setCurlError] = useState<string | null>(null)
  const [split, setSplit] = useState(readSplit)
  const [elapsed, setElapsed] = useState(0)
  const urlRef = useRef<HTMLInputElement>(null)
  const bodyRef = useRef<HTMLDivElement>(null)
  const curlRef = useRef<HTMLTextAreaElement>(null)

  // Modal фокусирует первую кнопку — переводим фокус в поле, чтобы сразу вставить команду.
  useEffect(() => {
    if (!curlOpen) return
    const id = window.setTimeout(() => curlRef.current?.focus(), 0)
    return () => window.clearTimeout(id)
  }, [curlOpen])

  const flash = useCallback((text: string, tone: 'ok' | 'danger' = 'ok') => {
    setNotice({ text, tone })
    window.setTimeout(() => setNotice((n) => (n?.text === text ? null : n)), 2500)
  }, [])

  // Ctrl+Enter — отправить откуда угодно на странице; Esc — отменить.
  useEffect(() => {
    const onKey = (e: KeyboardEvent): void => {
      if ((e.ctrlKey || e.metaKey) && e.key === 'Enter') {
        e.preventDefault()
        void send()
      } else if (e.key === 'Escape' && useHttpInspectStore.getState().loading) cancel()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [send, cancel])

  // Секундомер, пока запрос в полёте.
  useEffect(() => {
    if (!loading) return
    const start = Date.now()
    setElapsed(0)
    const id = window.setInterval(() => setElapsed(Date.now() - start), 100)
    return () => window.clearInterval(id)
  }, [loading])

  useEffect(() => {
    if (!draft.url) urlRef.current?.focus()
    // только при открытии раздела
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const importCurl = (text: string): boolean => {
    try {
      replaceDraft(parseCurl(text))
      setTab('params')
      flash(t('httpinspect.curl.imported'))
      return true
    } catch {
      return false
    }
  }

  const copyCurl = (): void => {
    if (!draft.url.trim()) return
    void navigator.clipboard.writeText(toCurl(draft)).then(() => flash(t('httpinspect.curl.copied')))
  }

  const startDrag = (e: ReactPointerEvent<HTMLDivElement>): void => {
    const box = bodyRef.current?.getBoundingClientRect()
    if (!box) return
    e.currentTarget.setPointerCapture(e.pointerId)
    const move = (ev: PointerEvent): void => {
      const h = Math.min(box.height - 160, Math.max(120, ev.clientY - box.top))
      setSplit(h)
    }
    const up = (): void => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      setSplit((h) => {
        try {
          localStorage.setItem(SPLIT_KEY, String(Math.round(h)))
        } catch {
          /* не критично */
        }
        return h
      })
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
  }

  return (
    <div className="h-full flex min-h-0">
      <HistoryPanel
        entries={history}
        activeUrl={draft.url}
        onPick={(e) => replaceDraft({ ...emptyDraft(), ...e.draft })}
        onRemove={removeHistory}
        onClear={clearHistory}
      />

      <div className="flex-1 min-w-0 flex flex-col">
        {/* ── Заголовок раздела ── */}
        <div className="h-11 px-4 flex items-center gap-2 border-b border-border shrink-0">
          <Webhook size={16} className="text-accent" />
          <h2 className="text-sm font-semibold tracking-tight whitespace-nowrap">{t('nav.httpinspect')}</h2>
          {notice && (
            <span className={cn('ml-3 text-[11px] truncate min-w-0', notice.tone === 'ok' ? 'text-ok' : 'text-danger')}>{notice.text}</span>
          )}
          <div className="ml-auto flex items-center gap-1 shrink-0">
            <Button variant="ghost" size="sm" title={t('httpinspect.curl.import')} onClick={() => (setCurlText(''), setCurlError(null), setCurlOpen(true))}>
              <Import size={13} /> <span className="hidden lg:inline">{t('httpinspect.curl.import')}</span>
            </Button>
            <Button variant="ghost" size="sm" title={t('httpinspect.curl.copy')} onClick={copyCurl} disabled={!draft.url.trim()}>
              <Terminal size={13} /> <span className="hidden lg:inline">{t('httpinspect.curl.copy')}</span>
            </Button>
            <Button
              variant="ghost"
              size="sm"
              title={t('httpinspect.newRequest')}
              onClick={() => {
                replaceDraft(emptyDraft())
                useHttpInspectStore.setState({ response: null, error: null })
                setTab('params')
                urlRef.current?.focus()
              }}
            >
              <FilePlus2 size={13} /> <span className="hidden lg:inline">{t('httpinspect.newRequest')}</span>
            </Button>
          </div>
        </div>

        {/* ── Адресная строка ── */}
        <div className="px-4 pt-3 pb-2 shrink-0">
          <div className="flex items-stretch h-10 rounded-control border border-border bg-surface-2 focus-within:border-accent focus-within:shadow-focus-ring transition-colors">
            <select
              value={draft.method}
              onChange={(e) => setDraft({ method: e.target.value as HttpMethod })}
              aria-label={t('httpinspect.method')}
              className={cn(
                'pl-3 pr-1 bg-transparent text-xs font-mono font-semibold outline-none cursor-pointer border-r border-border rounded-l-control',
                METHOD_COLOR[draft.method]
              )}
            >
              {METHODS.map((m) => (
                <option key={m} value={m} className="text-fg bg-surface">
                  {m}
                </option>
              ))}
            </select>
            <input
              ref={urlRef}
              value={draft.url}
              onChange={(e) => setDraft({ url: e.target.value })}
              onKeyDown={(e) => e.key === 'Enter' && !e.ctrlKey && !e.metaKey && void send()}
              onPaste={(e) => {
                const text = e.clipboardData.getData('text')
                if (looksLikeCurl(text)) {
                  e.preventDefault()
                  if (!importCurl(text)) flash(t('httpinspect.curl.parseError'), 'danger')
                }
              }}
              placeholder={t('httpinspect.urlPlaceholder')}
              spellCheck={false}
              className="flex-1 min-w-0 px-3 bg-transparent text-sm font-mono text-fg placeholder:text-muted outline-none"
            />
            {loading ? (
              <button
                onClick={cancel}
                className="m-1 px-3 rounded-[6px] bg-surface-3 text-fg text-xs font-medium flex items-center gap-1.5 hover:bg-danger hover:text-white transition-colors"
              >
                <Square size={11} className="fill-current" /> {t('httpinspect.cancel')}
              </button>
            ) : (
              <button
                onClick={() => void send()}
                disabled={!draft.url.trim()}
                title="Ctrl+Enter"
                className="m-1 px-4 rounded-[6px] bg-accent text-accent-fg text-xs font-medium flex items-center gap-1.5 hover:brightness-110 disabled:opacity-50 transition"
              >
                <Send size={13} /> {t('httpinspect.send')}
              </button>
            )}
          </div>
        </div>

        {/* ── Запрос / ответ ── */}
        <div ref={bodyRef} className="flex-1 min-h-0 flex flex-col">
          <div style={{ height: split }} className="shrink-0 min-h-0">
            <RequestEditor draft={draft} setDraft={setDraft} tab={tab} setTab={setTab} />
          </div>

          <div
            role="separator"
            aria-orientation="horizontal"
            onPointerDown={startDrag}
            className="h-2 shrink-0 cursor-row-resize group flex items-center"
          >
            <div className="w-full h-px bg-border group-hover:bg-accent/60 transition-colors" />
          </div>

          <div className="relative flex-1 min-h-0 flex flex-col">
            {loading && (
              <div className="absolute inset-x-0 top-0 h-0.5 overflow-hidden z-20">
                <div className="h-full w-1/3 bg-accent animate-[httpbar_1.1s_ease-in-out_infinite]" />
              </div>
            )}
            {error && (
              <div className="mx-4 mt-2 mb-1 px-3 py-2 rounded-control border border-danger/40 bg-danger/10 text-xs text-danger flex items-start gap-2 shrink-0">
                <AlertCircle size={14} className="shrink-0 mt-px" />
                <span className="break-words min-w-0">{error}</span>
                <button
                  onClick={() => useHttpInspectStore.setState({ error: null })}
                  aria-label={t('httpinspect.dismiss')}
                  className="ml-auto shrink-0 opacity-70 hover:opacity-100"
                >
                  <X size={13} />
                </button>
              </div>
            )}

            {response ? (
              <div className={cn('flex-1 min-h-0 transition-opacity', loading && 'opacity-50 pointer-events-none')}>
                <ResponseView r={response} requestUrl={draft.url} />
              </div>
            ) : loading ? (
              <div className="flex-1 flex flex-col items-center justify-center gap-3 text-muted">
                <Loader2 size={22} className="animate-spin text-accent" />
                <span className="text-xs tabular-nums">
                  {t('httpinspect.sending')} {(elapsed / 1000).toFixed(1)} s
                </span>
              </div>
            ) : (
              !error && (
                <div className="flex-1 flex flex-col items-center justify-center gap-4 text-center px-6">
                  <Webhook size={30} strokeWidth={1.4} className="text-muted/40" />
                  <p className="text-sm text-muted max-w-sm">{t('httpinspect.emptyTitle')}</p>
                  <ul className="text-[11px] text-muted/90 space-y-1.5">
                    <li>
                      <Kbd>Ctrl</Kbd> + <Kbd>Enter</Kbd> — {t('httpinspect.tips.send')}
                    </li>
                    <li>
                      <Kbd>Esc</Kbd> — {t('httpinspect.tips.cancel')}
                    </li>
                    <li>{t('httpinspect.tips.curl')}</li>
                  </ul>
                </div>
              )
            )}
            {loading && response && (
              <div className="absolute top-2 right-4 z-20 text-[11px] tabular-nums text-muted bg-bg/90 px-2 py-0.5 rounded">
                {(elapsed / 1000).toFixed(1)} s
              </div>
            )}
          </div>
        </div>
      </div>

      <Modal
        open={curlOpen}
        onClose={() => setCurlOpen(false)}
        title={t('httpinspect.curl.importTitle')}
        widthClassName="max-w-2xl"
        footer={
          <>
            <Button variant="ghost" onClick={() => setCurlOpen(false)}>
              {t('httpinspect.cancel')}
            </Button>
            <Button
              variant="primary"
              disabled={!curlText.trim()}
              onClick={() => {
                if (importCurl(curlText)) setCurlOpen(false)
                else setCurlError(t('httpinspect.curl.parseError'))
              }}
            >
              <Import size={14} /> {t('httpinspect.curl.import')}
            </Button>
          </>
        }
      >
        <p className="text-xs text-muted mb-2">{t('httpinspect.curl.importHint')}</p>
        <textarea
          ref={curlRef}
          value={curlText}
          onChange={(e) => (setCurlText(e.target.value), setCurlError(null))}
          rows={9}
          spellCheck={false}
          placeholder={"curl 'https://api.example.com/items' \\\n  -H 'Accept: application/json'"}
          className="w-full px-3 py-2 rounded-control bg-surface-2 border border-border text-xs font-mono outline-none focus:border-accent focus:shadow-focus-ring resize-none"
        />
        {curlError && <p className="text-xs text-danger mt-1.5">{curlError}</p>}
      </Modal>
    </div>
  )
}
