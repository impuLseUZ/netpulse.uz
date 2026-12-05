/**
 * SshHostsGrid — экран «Хосты» SSH-клиента.
 *
 *  ┌──────────────────────────────────────────────────────────┐
 *  │ 🔍 Найти хост или ssh user@hostname…       [Подключиться] │
 *  │ [+ Новый хост]                                           │
 *  │ Хосты                                                    │
 *  │ [■ GO SERVER    ] [■ BUKHARA MED  ] [■ CARMEN       ]    │
 *  │ [■ ssh, bsmi    ] [■ ssh, root    ] [■ ssh, carmen  ]    │
 *  └──────────────────────────────────────────────────────────┘
 *
 * Плитка — логотип ОС сервера (определяется после первого подключения),
 * до этого — цветная монограмма названия.
 *
 * Двойной клик (или Enter на выделенной карточке) — подключиться.
 * Строка поиска фильтрует хосты, а адрес вида user@host[:port] /
 * `ssh user@host -p 2222` подключает сразу (быстрое подключение).
 */
import { useMemo, useRef, useState, type KeyboardEvent } from 'react'
import { useTranslation } from 'react-i18next'
import { Plus, Search, Edit2, Trash2, Eye, EyeOff, Zap, AppWindow } from 'lucide-react'
import { Button } from '@/components/ui'
import { osLogo } from '@/lib/osLogos'
import type { SshProfilePublic } from '@shared/ssh-types'

export interface QuickTarget {
  username: string
  host: string
  port: number
}

/** `user@host`, `user@host:2222`, `ssh user@host -p 2222`, `ssh -p 2222 user@host`. */
export function parseQuickTarget(raw: string): QuickTarget | null {
  const m = raw
    .trim()
    .match(/^(?:ssh\s+)?(?:-p\s*(\d{1,5})\s+)?([^\s@]+)@([^\s:@]+)(?::(\d{1,5}))?(?:\s+-p\s*(\d{1,5}))?$/i)
  if (!m) return null
  const port = Number(m[1] ?? m[4] ?? m[5] ?? 22)
  if (!Number.isInteger(port) || port < 1 || port > 65535) return null
  return { username: m[2], host: m[3], port }
}

/** Цвет плитки — стабильный для названия хоста, чтобы его можно было узнать глазом. */
const TILE_COLORS = [
  'bg-orange-500',
  'bg-sky-600',
  'bg-rose-600',
  'bg-emerald-600',
  'bg-violet-600',
  'bg-amber-500',
  'bg-teal-600',
  'bg-indigo-500'
]

function tileColor(seed: string): string {
  let h = 0
  for (const ch of seed) h = (h * 31 + ch.codePointAt(0)!) >>> 0
  return TILE_COLORS[h % TILE_COLORS.length]
}

/**
 * Монограмма: первые буквы двух первых слов («GO SERVER» → GS, «kerio 1» → K1);
 * для IPv4-адреса — последний октет («192.168.1.50» → 50), он и различает хосты.
 */
function monogram(label: string): string {
  const ip = label.trim().match(/^\d{1,3}\.\d{1,3}\.\d{1,3}\.(\d{1,3})$/)
  if (ip) return ip[1]
  const words = label.trim().split(/[\s_\-.]+/).filter(Boolean)
  const letters = words.length >= 2 ? words[0][0] + words[1][0] : (words[0] ?? '?').slice(0, 2)
  return letters.toUpperCase()
}

/** Плитка хоста: логотип ОС, если известна, иначе монограмма. */
function HostTile({ profile, children }: { profile: SshProfilePublic; children?: React.ReactNode }): JSX.Element {
  const logo = osLogo(profile.osId)
  const base = 'relative w-10 h-10 shrink-0 rounded-[10px] flex items-center justify-center'
  if (!logo) {
    return (
      <div className={`${base} ${tileColor(profile.label)}`}>
        <span className="text-white text-sm font-bold tracking-wide">{monogram(profile.label)}</span>
        {children}
      </div>
    )
  }
  return (
    <div className={base} style={{ backgroundColor: logo.background }} title={logo.title}>
      {logo.path ? (
        <svg viewBox="0 0 24 24" width={22} height={22} aria-label={logo.title} role="img" fill={logo.foreground}>
          <path d={logo.path} />
        </svg>
      ) : (
        <AppWindow size={22} color={logo.foreground} aria-label={logo.title} />
      )}
      {children}
    </div>
  )
}

interface Props {
  profiles: SshProfilePublic[]
  /** Профили с подключённой сейчас сессией. */
  connectedIds: Set<string>
  onConnect: (profile: SshProfilePublic) => void
  onQuickConnect: (target: QuickTarget) => void
  onNew: () => void
  onEdit: (profile: SshProfilePublic) => void
  onDelete: (profile: SshProfilePublic) => void
}

export function SshHostsGrid({ profiles, connectedIds, onConnect, onQuickConnect, onNew, onEdit, onDelete }: Props): JSX.Element {
  const { t } = useTranslation()
  const [query, setQuery] = useState('')
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [revealed, setRevealed] = useState<Set<string>>(new Set())
  const searchRef = useRef<HTMLInputElement>(null)

  const quick = parseQuickTarget(query)
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase().replace(/^ssh\s+/, '')
    if (!q || quick) return profiles
    return profiles.filter((p) =>
      [p.label, p.host, p.username, `${p.username}@${p.host}`].some((v) => v.toLowerCase().includes(q))
    )
  }, [profiles, query, quick])

  const submitSearch = (): void => {
    if (quick) {
      onQuickConnect(quick)
      setQuery('')
    } else if (filtered.length === 1) {
      onConnect(filtered[0])
    }
  }

  const toggleReveal = (id: string): void =>
    setRevealed((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })

  const onCardKey = (e: KeyboardEvent<HTMLDivElement>, p: SshProfilePublic): void => {
    if (e.key === 'Enter') onConnect(p)
    if (e.key === 'Delete') onDelete(p)
  }

  return (
    <div className="h-full overflow-y-auto bg-bg">
      <div className="px-6 pt-5 pb-8 max-w-[1400px]">
        {/* Поиск / быстрое подключение */}
        <div className="flex items-center gap-2 rounded-card border border-border bg-surface px-3 h-11 focus-within:border-accent/60 focus-within:shadow-focus-ring transition-shadow">
          <Search size={16} className="text-muted shrink-0" />
          <input
            ref={searchRef}
            value={query}
            onChange={(e) => setQuery(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') submitSearch()
              if (e.key === 'Escape') setQuery('')
            }}
            placeholder={t('ssh.searchPlaceholder')}
            spellCheck={false}
            className="flex-1 min-w-0 bg-transparent outline-none text-sm text-fg placeholder:text-muted"
          />
          <Button size="sm" variant={quick ? 'primary' : 'secondary'} disabled={!quick} onClick={submitSearch}>
            <Zap size={13} />
            {t('ssh.connect')}
          </Button>
        </div>
        {quick && (
          <p className="text-xs text-muted mt-2 font-mono">
            {t('ssh.quickConnectHint', { target: `${quick.username}@${quick.host}:${quick.port}` })}
          </p>
        )}

        {/* Действия */}
        <div className="flex items-center gap-2 mt-4">
          <Button variant="secondary" onClick={onNew}>
            <Plus size={15} />
            {t('ssh.newHost')}
          </Button>
        </div>

        <h2 className="text-sm font-semibold text-fg mt-6 mb-3">{t('ssh.hosts')}</h2>

        {profiles.length === 0 ? (
          <div className="rounded-card border border-dashed border-border px-6 py-10 text-center">
            <p className="text-sm text-fg font-medium">{t('ssh.noHosts')}</p>
            <p className="text-xs text-muted mt-1.5 max-w-sm mx-auto leading-relaxed">{t('ssh.noHostsHint')}</p>
            <Button variant="primary" className="mt-4" onClick={onNew}>
              <Plus size={15} />
              {t('ssh.newHost')}
            </Button>
          </div>
        ) : filtered.length === 0 ? (
          <p className="text-sm text-muted py-6">{t('ssh.noMatches', { query: query.trim() })}</p>
        ) : (
          <>
            <div className="grid gap-3 grid-cols-[repeat(auto-fill,minmax(250px,1fr))]">
              {filtered.map((p) => {
                const connected = connectedIds.has(p.id)
                const selected = selectedId === p.id
                const isRevealed = revealed.has(p.id)
                return (
                  <div
                    key={p.id}
                    role="button"
                    tabIndex={0}
                    aria-label={p.label}
                    onClick={() => setSelectedId(p.id)}
                    onDoubleClick={() => onConnect(p)}
                    onKeyDown={(e) => onCardKey(e, p)}
                    className={[
                      'group relative flex items-center gap-3 h-[60px] pl-3 pr-2 rounded-card cursor-pointer select-none',
                      'border transition-colors outline-none focus-visible:shadow-focus-ring',
                      selected ? 'bg-surface-2 border-accent/50' : 'bg-surface border-border hover:bg-surface-2'
                    ].join(' ')}
                  >
                    <HostTile profile={p}>
                      {connected && (
                        <span className="absolute -right-0.5 -bottom-0.5 w-3 h-3 rounded-full bg-ok ring-2 ring-surface" />
                      )}
                    </HostTile>

                    <div className="flex-1 min-w-0">
                      <p className="text-sm font-semibold text-fg truncate">{p.label}</p>
                      <p className="text-[11px] text-muted truncate">
                        {isRevealed ? (
                          <span className="font-mono">
                            {p.username}@{p.host}:{p.port}
                          </span>
                        ) : (
                          `ssh, ${p.username}`
                        )}
                      </p>
                    </div>

                    {/* Действия — при наведении или выделении */}
                    <div
                      className={[
                        'flex items-center gap-0.5 shrink-0 transition-opacity',
                        selected ? 'opacity-100' : 'opacity-0 group-hover:opacity-100 group-focus-visible:opacity-100'
                      ].join(' ')}
                    >
                      {[
                        {
                          icon: isRevealed ? EyeOff : Eye,
                          title: isRevealed ? t('ssh.hideDetails') : t('ssh.showDetails'),
                          run: () => toggleReveal(p.id),
                          danger: false
                        },
                        { icon: Edit2, title: t('ssh.editProfile'), run: () => onEdit(p), danger: false },
                        { icon: Trash2, title: t('ssh.deleteProfile'), run: () => onDelete(p), danger: true }
                      ].map(({ icon: Icon, title, run, danger }) => (
                        <button
                          key={title}
                          type="button"
                          title={title}
                          aria-label={title}
                          onClick={(e) => {
                            e.stopPropagation()
                            run()
                          }}
                          onDoubleClick={(e) => e.stopPropagation()}
                          className={`p-1.5 rounded-control text-muted transition-colors ${danger ? 'hover:text-danger' : 'hover:text-fg'} hover:bg-surface-3`}
                        >
                          <Icon size={13} />
                        </button>
                      ))}
                    </div>
                  </div>
                )
              })}
            </div>
            <p className="text-[11px] text-muted/70 mt-4">{t('ssh.doubleClickHint')}</p>
          </>
        )}
      </div>
    </div>
  )
}
