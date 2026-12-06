/**
 * Инструменты разработчика: JWT, Base64, URL, хеши. Всё считается локально —
 * токены и данные никуда не отправляются.
 */
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { ArrowDownUp, CircleAlert, CircleCheck, FileUp, Wrench } from 'lucide-react'
import { CopyButton, Pill, PillGroup } from '@/components/ui'
import { cn } from '@/lib/cn'
import { BodyViewer } from '@/components/http/BodyViewer'
import {
  base64ToBytes,
  bytesToBase64,
  bytesToText,
  decodeJwt,
  digest,
  HASH_ALGS,
  toHex,
  utf8,
  verifyJwt,
  type HashAlg,
  type VerifyResult
} from '@/components/devtools/codec'

type Tool = 'jwt' | 'base64' | 'url' | 'hash'

const area =
  'w-full px-3 py-2.5 rounded-control bg-surface-2 border border-border text-xs font-mono text-fg leading-relaxed outline-none ' +
  'focus:border-accent focus:shadow-focus-ring resize-y placeholder:text-muted/70'

function Panel({ title, actions, children }: { title: string; actions?: ReactNode; children: ReactNode }): JSX.Element {
  return (
    <div className="rounded-card border border-border bg-surface">
      <div className="flex items-center gap-2 px-3 py-2 border-b border-border">
        <span className="text-[11px] font-medium uppercase tracking-wider text-muted">{title}</span>
        <div className="ml-auto flex items-center gap-1">{actions}</div>
      </div>
      <div className="p-3">{children}</div>
    </div>
  )
}

const pretty = (v: unknown): string => JSON.stringify(v, null, 2)

// ── JWT ─────────────────────────────────────────────────────────────────────

const TIME_CLAIMS = ['exp', 'iat', 'nbf', 'auth_time']

function JwtTool(): JSX.Element {
  const { t, i18n } = useTranslation()
  const [token, setToken] = useState('')
  const [key, setKey] = useState('')
  const [verify, setVerify] = useState<VerifyResult | 'error' | null>(null)
  const decoded = useMemo(() => {
    if (!token.trim()) return null
    try {
      return decodeJwt(token)
    } catch {
      return 'error' as const
    }
  }, [token])

  useEffect(() => {
    setVerify(null)
    if (!decoded || decoded === 'error' || !key.trim()) return
    let alive = true
    verifyJwt(decoded, key.trim())
      .then((r) => alive && setVerify(r))
      .catch(() => alive && setVerify('error'))
    return () => {
      alive = false
    }
  }, [decoded, key])

  const now = Date.now() / 1000
  const ok = decoded && decoded !== 'error' ? decoded : null
  const exp = typeof ok?.payload.exp === 'number' ? ok.payload.exp : undefined
  const nbf = typeof ok?.payload.nbf === 'number' ? ok.payload.nbf : undefined
  const alg = String(ok?.header.alg ?? '')
  const keyHint = alg.startsWith('HS') ? t('devtools.jwt.secret') : t('devtools.jwt.publicKey')

  return (
    <div className="grid gap-4 lg:grid-cols-2 items-start">
      <div className="space-y-4">
        <Panel title={t('devtools.jwt.token')} actions={token && <CopyButton value={token} />}>
          <textarea value={token} onChange={(e) => setToken(e.target.value)} rows={8} spellCheck={false} placeholder="eyJhbGciOi…" className={cn(area, 'break-all')} />
          {decoded === 'error' && <p className="text-[11px] text-danger mt-2">{t('devtools.jwt.invalid')}</p>}
        </Panel>
        {ok && (
          <Panel title={t('devtools.jwt.verifyTitle')}>
            <p className="text-[11px] text-muted mb-2">{t('devtools.jwt.verifyHint', { alg: alg || '—' })}</p>
            <textarea
              value={key}
              onChange={(e) => setKey(e.target.value)}
              rows={alg.startsWith('HS') ? 2 : 5}
              spellCheck={false}
              placeholder={alg.startsWith('HS') ? 'secret' : '-----BEGIN PUBLIC KEY-----'}
              className={area}
              aria-label={keyHint}
            />
            {verify && (
              <p
                className={cn(
                  'text-xs mt-2 flex items-center gap-1.5',
                  verify === 'valid' ? 'text-ok' : verify === 'invalid' || verify === 'error' ? 'text-danger' : 'text-muted'
                )}
              >
                {verify === 'valid' ? <CircleCheck size={13} /> : <CircleAlert size={13} />}
                {t(`devtools.jwt.verify.${verify}`)}
              </p>
            )}
          </Panel>
        )}
      </div>
      {ok && (
        <div className="space-y-4">
          <div className="flex items-center gap-2 flex-wrap text-xs">
            {exp !== undefined && (
              <span className={cn('px-2 py-1 rounded-control font-medium', exp < now ? 'bg-danger/12 text-danger' : 'bg-ok/12 text-ok')}>
                {exp < now ? t('devtools.jwt.expired') : t('devtools.jwt.valid')}
              </span>
            )}
            {nbf !== undefined && nbf > now && <span className="px-2 py-1 rounded-control bg-warn/12 text-warn font-medium">{t('devtools.jwt.notYet')}</span>}
            <span className="text-muted">alg: <span className="font-mono text-fg">{alg || '—'}</span></span>
            {ok.header.alg === 'none' && <span className="text-danger">{t('devtools.jwt.algNone')}</span>}
          </div>
          <Panel title="Header" actions={<CopyButton value={pretty(ok.header)} />}>
            <BodyViewer text={pretty(ok.header)} json wrap matches={[]} current={0} />
          </Panel>
          <Panel title="Payload" actions={<CopyButton value={pretty(ok.payload)} />}>
            <BodyViewer text={pretty(ok.payload)} json wrap matches={[]} current={0} />
            {TIME_CLAIMS.some((c) => typeof ok.payload[c] === 'number') && (
              <div className="mt-2 pt-2 border-t border-border space-y-0.5">
                {TIME_CLAIMS.filter((c) => typeof ok.payload[c] === 'number').map((c) => (
                  <div key={c} className="text-[11px] flex gap-2">
                    <span className="font-mono text-muted w-16">{c}</span>
                    <span>{new Date((ok.payload[c] as number) * 1000).toLocaleString(i18n.language)}</span>
                  </div>
                ))}
              </div>
            )}
          </Panel>
        </div>
      )}
    </div>
  )
}

// ── Base64 ──────────────────────────────────────────────────────────────────

function Base64Tool(): JSX.Element {
  const { t } = useTranslation()
  const [plain, setPlain] = useState('')
  const [encoded, setEncoded] = useState('')
  const [urlSafe, setUrlSafe] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [binary, setBinary] = useState<{ size: number; hex: string } | null>(null)

  const encode = (text: string, safe = urlSafe): void => {
    setPlain(text)
    setBinary(null)
    setError(null)
    setEncoded(bytesToBase64(utf8.encode(text), safe))
  }
  const decode = (text: string): void => {
    setEncoded(text)
    setError(null)
    setBinary(null)
    if (!text.trim()) return setPlain('')
    try {
      const bytes = base64ToBytes(text)
      const s = bytesToText(bytes)
      if (s === null) {
        setPlain('')
        setBinary({ size: bytes.length, hex: toHex(bytes.subarray(0, 64)) })
      } else setPlain(s)
    } catch {
      setError(t('devtools.b64.invalid'))
    }
  }
  const fromFile = (f: File): void => {
    void f.arrayBuffer().then((buf) => {
      const bytes = new Uint8Array(buf)
      setPlain('')
      setBinary({ size: bytes.length, hex: toHex(bytes.subarray(0, 64)) })
      setEncoded(bytesToBase64(bytes, urlSafe))
      setError(null)
    })
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center gap-3 flex-wrap">
        <label className="flex items-center gap-2 text-xs cursor-pointer">
          <input
            type="checkbox"
            checked={urlSafe}
            onChange={(e) => {
              setUrlSafe(e.target.checked)
              if (plain) encode(plain, e.target.checked)
            }}
            className="accent-[rgb(var(--accent))]"
          />
          {t('devtools.b64.urlSafe')}
        </label>
        <label className="ml-auto flex items-center gap-1.5 text-xs text-muted hover:text-fg cursor-pointer">
          <FileUp size={13} /> {t('devtools.b64.file')}
          <input type="file" className="hidden" onChange={(e) => e.target.files?.[0] && fromFile(e.target.files[0])} />
        </label>
      </div>
      <div className="grid gap-3 lg:grid-cols-[1fr_auto_1fr] items-start">
        <Panel title={t('devtools.b64.text')} actions={plain && <CopyButton value={plain} />}>
          {binary ? (
            <div className="text-xs text-muted space-y-1">
              <p>{t('devtools.b64.binary', { size: binary.size })}</p>
              <p className="font-mono break-all text-[11px]">{binary.hex}…</p>
            </div>
          ) : (
            <textarea value={plain} onChange={(e) => encode(e.target.value)} rows={12} spellCheck={false} className={area} placeholder={t('devtools.b64.textPh')} />
          )}
        </Panel>
        <ArrowDownUp size={16} className="text-muted self-center rotate-90 hidden lg:block" />
        <Panel title="Base64" actions={encoded && <CopyButton value={encoded} />}>
          <textarea value={encoded} onChange={(e) => decode(e.target.value)} rows={12} spellCheck={false} className={cn(area, 'break-all')} placeholder="SGVsbG8…" />
          {error && <p className="text-[11px] text-danger mt-2">{error}</p>}
        </Panel>
      </div>
    </div>
  )
}

// ── URL ─────────────────────────────────────────────────────────────────────

function UrlTool(): JSX.Element {
  const { t } = useTranslation()
  const [plain, setPlain] = useState('')
  const [encoded, setEncoded] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [parseInput, setParseInput] = useState('')

  const parsed = useMemo(() => {
    if (!parseInput.trim()) return null
    try {
      return new URL(parseInput.trim())
    } catch {
      return 'error' as const
    }
  }, [parseInput])

  return (
    <div className="space-y-4">
      <div className="grid gap-3 lg:grid-cols-2 items-start">
        <Panel title={t('devtools.url.decoded')} actions={plain && <CopyButton value={plain} />}>
          <textarea
            value={plain}
            onChange={(e) => {
              setPlain(e.target.value)
              setEncoded(encodeURIComponent(e.target.value))
              setError(null)
            }}
            rows={5}
            spellCheck={false}
            className={area}
            placeholder="привет мир & a=b"
          />
        </Panel>
        <Panel title={t('devtools.url.encoded')} actions={encoded && <CopyButton value={encoded} />}>
          <textarea
            value={encoded}
            onChange={(e) => {
              setEncoded(e.target.value)
              try {
                setPlain(decodeURIComponent(e.target.value.replace(/\+/g, ' ')))
                setError(null)
              } catch {
                setError(t('devtools.url.invalid'))
              }
            }}
            rows={5}
            spellCheck={false}
            className={cn(area, 'break-all')}
            placeholder="%D0%BF%D1%80%D0%B8%D0%B2%D0%B5%D1%82"
          />
          {error && <p className="text-[11px] text-danger mt-2">{error}</p>}
        </Panel>
      </div>
      <Panel title={t('devtools.url.parse')}>
        <input
          value={parseInput}
          onChange={(e) => setParseInput(e.target.value)}
          placeholder="https://user@example.com:8443/path/page?id=7&q=test#top"
          spellCheck={false}
          className="w-full h-9 px-3 rounded-control bg-surface-2 border border-border text-xs font-mono outline-none focus:border-accent"
        />
        {parsed === 'error' && <p className="text-[11px] text-danger mt-2">{t('devtools.url.parseError')}</p>}
        {parsed && parsed !== 'error' && (
          <table className="w-full text-xs mt-3">
            <tbody>
              {(
                [
                  ['protocol', parsed.protocol],
                  ['username', decodeURIComponent(parsed.username)],
                  ['host', parsed.hostname],
                  ['port', parsed.port],
                  ['path', decodeURIComponent(parsed.pathname)],
                  ['hash', decodeURIComponent(parsed.hash)]
                ] as const
              )
                .filter(([, v]) => v)
                .map(([k, v]) => (
                  <tr key={k} className="border-b border-border/60">
                    <td className="py-1.5 pr-3 text-muted w-28">{t(`devtools.url.part.${k}`)}</td>
                    <td className="py-1.5 font-mono break-all">{v}</td>
                  </tr>
                ))}
              {[...parsed.searchParams.entries()].map(([k, v], i) => (
                <tr key={`q${i}`} className="border-b border-border/60">
                  <td className="py-1.5 pr-3 text-muted w-28">{i === 0 ? t('devtools.url.part.query') : ''}</td>
                  <td className="py-1.5 font-mono break-all">
                    <span className="text-sky-500">{k}</span> = {v}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </Panel>
    </div>
  )
}

// ── Хеши ────────────────────────────────────────────────────────────────────

function HashTool(): JSX.Element {
  const { t } = useTranslation()
  const [text, setText] = useState('')
  const [file, setFile] = useState<{ name: string; bytes: Uint8Array } | null>(null)
  const [hmac, setHmac] = useState(false)
  const [key, setKey] = useState('')
  const [compare, setCompare] = useState('')
  const [out, setOut] = useState<Partial<Record<HashAlg, string>>>({})
  const [busy, setBusy] = useState(false)

  useEffect(() => {
    let alive = true
    const data = file ? file.bytes : utf8.encode(text)
    if (!file && !text) {
      setOut({})
      return
    }
    setBusy(true)
    void Promise.all(HASH_ALGS.map(async (a) => [a, await digest(a, data, hmac ? key : undefined)] as const)).then((pairs) => {
      if (!alive) return
      setOut(Object.fromEntries(pairs))
      setBusy(false)
    })
    return () => {
      alive = false
    }
  }, [text, file, hmac, key])

  const cmp = compare.trim().toLowerCase()

  return (
    <div className="grid gap-4 lg:grid-cols-2 items-start">
      <div className="space-y-3">
        <Panel
          title={file ? t('devtools.hash.file') : t('devtools.hash.text')}
          actions={
            <label className="flex items-center gap-1.5 text-[11px] text-muted hover:text-fg cursor-pointer">
              <FileUp size={12} /> {t('devtools.hash.pickFile')}
              <input
                type="file"
                className="hidden"
                onChange={(e) => {
                  const f = e.target.files?.[0]
                  if (f) void f.arrayBuffer().then((b) => setFile({ name: f.name, bytes: new Uint8Array(b) }))
                }}
              />
            </label>
          }
        >
          {file ? (
            <div className="flex items-center gap-2 text-xs">
              <span className="font-mono truncate">{file.name}</span>
              <span className="text-muted">{(file.bytes.length / 1024).toFixed(1)} KB</span>
              <button onClick={() => setFile(null)} className="ml-auto text-accent hover:underline">
                {t('devtools.hash.backToText')}
              </button>
            </div>
          ) : (
            <textarea value={text} onChange={(e) => setText(e.target.value)} rows={7} spellCheck={false} className={area} placeholder={t('devtools.hash.textPh')} />
          )}
        </Panel>
        <label className="flex items-center gap-2 text-xs cursor-pointer">
          <input type="checkbox" checked={hmac} onChange={(e) => setHmac(e.target.checked)} className="accent-[rgb(var(--accent))]" />
          HMAC
          <span className="text-muted">{t('devtools.hash.hmacHint')}</span>
        </label>
        {hmac && (
          <input
            value={key}
            onChange={(e) => setKey(e.target.value)}
            placeholder={t('devtools.hash.key')}
            spellCheck={false}
            className="w-full h-9 px-3 rounded-control bg-surface-2 border border-border text-xs font-mono outline-none focus:border-accent"
          />
        )}
        <input
          value={compare}
          onChange={(e) => setCompare(e.target.value)}
          placeholder={t('devtools.hash.compare')}
          spellCheck={false}
          className="w-full h-9 px-3 rounded-control bg-surface-2 border border-border text-xs font-mono outline-none focus:border-accent"
        />
      </div>
      <Panel title={busy ? t('devtools.hash.computing') : t('devtools.hash.result')}>
        <div className="space-y-2.5">
          {HASH_ALGS.map((a) => {
            const v = out[a]
            const match = !!cmp && v === cmp
            return (
              <div key={a} className={cn('rounded-control p-2 -m-0.5', match && 'bg-ok/10 ring-1 ring-ok/40')}>
                <div className="flex items-center gap-2">
                  <span className="text-[11px] font-medium">{hmac ? `HMAC-${a}` : a}</span>
                  {a === 'MD5' || a === 'SHA-1' ? <span className="text-[10px] text-warn">{t('devtools.hash.weak')}</span> : null}
                  {match && <span className="text-[10px] text-ok flex items-center gap-1"><CircleCheck size={11} /> {t('devtools.hash.match')}</span>}
                  {v && <CopyButton value={v} className="ml-auto" size={12} />}
                </div>
                <div className="font-mono text-[11px] text-muted break-all mt-0.5">{v ?? '—'}</div>
              </div>
            )
          })}
        </div>
      </Panel>
    </div>
  )
}

export function DevToolsPage(): JSX.Element {
  const { t } = useTranslation()
  const [tool, setTool] = useState<Tool>('jwt')
  return (
    <div className="p-6 lg:p-8 mx-auto w-full max-w-6xl">
      <div className="flex items-center gap-2.5 mb-2">
        <Wrench size={18} className="text-accent" />
        <h2 className="text-lg font-semibold tracking-tight">{t('nav.devtools')}</h2>
      </div>
      <p className="text-xs text-muted mb-4">{t('devtools.subtitle')}</p>
      <div className="mb-5">
        <PillGroup>
          {(['jwt', 'base64', 'url', 'hash'] as Tool[]).map((k) => (
            <Pill key={k} size="md" active={tool === k} onClick={() => setTool(k)}>
              {t(`devtools.tab.${k}`)}
            </Pill>
          ))}
        </PillGroup>
      </div>
      {/* Инструменты остаются смонтированными: введённое не теряется при переключении. */}
      <div hidden={tool !== 'jwt'}>
        <JwtTool />
      </div>
      <div hidden={tool !== 'base64'}>
        <Base64Tool />
      </div>
      <div hidden={tool !== 'url'}>
        <UrlTool />
      </div>
      <div hidden={tool !== 'hash'}>
        <HashTool />
      </div>
    </div>
  )
}
