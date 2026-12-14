/**
 * SshPage — SSH-клиент + SFTP файловый менеджер (Модуль 8).
 *
 * Макет:
 *  ┌──────────────────────────────────────────────────────────┐
 *  │ [▦ Хосты] [Tab1 ×] [Tab2 ×]  …  вкладки сессий           │
 *  ├──────────────────────────────────────────────────────────┤
 *  │ «Хосты»: поиск / быстрое подключение + сетка карточек     │
 *  │ (двойной клик — подключиться), либо активная сессия:      │
 *  │ [Terminal] [Files] + xterm.js / SftpBrowser на всю ширину │
 *  └──────────────────────────────────────────────────────────┘
 * Сессии остаются смонтированными при переходе на «Хосты», а сама страница — при
 * переходе в другие разделы (App держит её скрытой, `visible=false`). SFTP и туннели
 * монтируются при первом открытии и дальше только скрываются: открытые папки и
 * очередь передач не теряются при переключении «Терминал ↔ Файлы».
 */
import { useEffect, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Terminal, Wifi, WifiOff, Loader, X, ServerCrash, FolderOpen, LayoutGrid, Cable } from 'lucide-react'
import { useSshStore } from '@/store/ssh'
import { SshTerminal } from '@/components/SshTerminal'
import { SftpBrowser } from '@/components/SftpBrowser'
import { TunnelsPanel } from '@/components/ssh/TunnelsPanel'
import { SshProfileForm } from '@/components/SshProfileForm'
import { SshPasswordPrompt, type PasswordConnectResult } from '@/components/SshPasswordPrompt'
import { SshHostKeyPrompt } from '@/components/SshHostKeyPrompt'
import { SshHostsGrid, type QuickTarget } from '@/components/SshHostsGrid'
import type { SshHostKeyEvent } from '@shared/ssh-types'
import { Button, Pill } from '@/components/ui'
import type { SshProfile, SshProfilePublic, SshSessionStatus } from '@shared/ssh-types'

type SessionView = 'terminal' | 'sftp' | 'tunnels'

// ── Иконка статуса ──────────────────────────────────────────────────────────

function StatusIcon({ status }: { status: SshSessionStatus }): JSX.Element {
  if (status === 'connecting') return <Loader size={11} className="text-warn animate-spin" />
  if (status === 'connected')  return <Wifi size={11} className="text-ok" />
  if (status === 'error')      return <ServerCrash size={11} className="text-danger" />
  return <WifiOff size={11} className="text-muted" />
}

// ── Основная страница ────────────────────────────────────────────────────────

export function SshPage({ visible = true }: { visible?: boolean }): JSX.Element {
  const { t } = useTranslation()
  const {
    profiles, sessions, activeSessionId,
    loadProfiles, openSession, closeSession, setActiveSession,
  } = useSshStore()

  const [showForm, setShowForm]         = useState(false)
  const [editProfile, setEditProfile]   = useState<Partial<SshProfile> | null>(null)
  const [promptProfile, setPromptProfile] = useState<SshProfilePublic | null>(null)
  // Запросы подтверждения ключа сервера (по одному за раз, остальные ждут в очереди).
  const [hostKeyQueue, setHostKeyQueue] = useState<SshHostKeyEvent[]>([])

  useEffect(
    () =>
      window.netpulse.ssh.onHostKey((ev: SshHostKeyEvent) => {
        setHostKeyQueue((q) => [...q.filter((x) => x.sessionId !== ev.sessionId), ev])
      }),
    []
  )

  const decideHostKey = (trust: boolean): void => {
    const current = hostKeyQueue[0]
    if (!current) return
    setHostKeyQueue((q) => q.slice(1))
    void window.netpulse.ssh.hostKeyDecision({ sessionId: current.sessionId, trust })
  }
  // Вид для каждой сессии: терминал или SFTP.
  const [sessionViews, setSessionViews] = useState<Record<string, SessionView>>({})
  // Страница живёт скрытой между визитами — при каждом показе перечитываем профили.
  useEffect(() => { if (visible) void loadProfiles() }, [visible, loadProfiles])

  // Какие виды сессии уже открывались: их держим смонтированными (`sessionId:view`).
  const [visited, setVisited] = useState<Set<string>>(new Set())

  const getView = (sessionId: string): SessionView => sessionViews[sessionId] ?? 'terminal'
  const setView = (sessionId: string, view: SessionView): void => {
    setSessionViews((prev) => ({ ...prev, [sessionId]: view }))
    setVisited((prev) => (prev.has(`${sessionId}:${view}`) ? prev : new Set(prev).add(`${sessionId}:${view}`)))
  }
  const keepMounted = (sessionId: string, view: SessionView): boolean =>
    getView(sessionId) === view || visited.has(`${sessionId}:${view}`)

  // Закрытая вкладка — забываем её виды, чтобы не копились.
  useEffect(() => {
    const alive = new Set(sessions.map((s) => s.sessionId))
    setVisited((prev) => {
      const next = new Set([...prev].filter((k) => alive.has(k.slice(0, k.lastIndexOf(':')))))
      return next.size === prev.size ? prev : next
    })
  }, [sessions])

  // ── Профили ──────────────────────────────────────────────────────────────

  const handleNewProfile = (): void => { setEditProfile(null); setShowForm(true) }

  const handleEditProfile = (p: SshProfilePublic): void => { setEditProfile(p); setShowForm(true) }

  const handleSaveProfile = async (p: SshProfile): Promise<void> => {
    await window.netpulse.ssh.saveProfile(p)
    await loadProfiles()
    setShowForm(false)
    setEditProfile(null)
  }

  const handleDeleteProfile = async (id: string): Promise<void> => {
    await window.netpulse.ssh.deleteProfile(id)
    await loadProfiles()
  }

  // ── Подключение ───────────────────────────────────────────────────────────

  const handleConnect = (profile: SshProfilePublic): void => {
    if (profile.hasPassword || profile.authType === 'key') {
      void openSession(profile.id)
    } else {
      setPromptProfile(profile)
    }
  }

  const handlePasswordConnect = (result: PasswordConnectResult): void => {
    if (!promptProfile) return
    const { password, save } = result
    if (save) {
      void window.netpulse.ssh.saveProfile({ ...promptProfile, password })
        .then(() => loadProfiles())
    }
    void openSession(promptProfile.id, password)
    setPromptProfile(null)
  }

  /** Быстрое подключение из строки поиска: существующий профиль или новый. */
  const handleQuickConnect = async (target: QuickTarget): Promise<void> => {
    const existing = profiles.find(
      (p) => p.username === target.username && p.host.toLowerCase() === target.host.toLowerCase() && p.port === target.port
    )
    if (existing) {
      handleConnect(existing)
      return
    }
    const id = globalThis.crypto?.randomUUID?.() ?? `quick-${Date.now()}`
    const res = await window.netpulse.ssh.saveProfile({
      id,
      label: target.host,
      host: target.host,
      port: target.port,
      username: target.username,
      authType: 'password'
    })
    await loadProfiles()
    if (res.ok) setPromptProfile(res.data)
  }

  const connectedIds = new Set(sessions.filter((s) => s.status === 'connected').map((s) => s.profileId))

  // ── Активная сессия ───────────────────────────────────────────────────────

  const activeSess = sessions.find((s) => s.sessionId === activeSessionId)
  const activeView = activeSessionId ? getView(activeSessionId) : 'terminal'

  // ── Рендер ───────────────────────────────────────────────────────────────

  return (
    <div className="h-full flex flex-col overflow-hidden">

      {/* ── Вкладки: «Хосты» + сессии ── */}
      {sessions.length > 0 && (
        <div className="flex items-end gap-0 pl-2 pr-1 pt-1.5 bg-surface border-b border-border shrink-0 overflow-x-auto">
          <div
            onClick={() => setActiveSession(null)}
            className={[
              'flex items-center gap-1.5 px-3 py-1.5 text-xs cursor-pointer select-none',
              'whitespace-nowrap border border-b-0 rounded-t-md transition-all',
              activeSessionId === null
                ? 'bg-bg text-fg border-border -mb-px z-10'
                : 'bg-surface-2 text-muted border-transparent hover:text-fg hover:bg-surface',
            ].join(' ')}
          >
            <LayoutGrid size={11} />
            <span>{t('ssh.hosts')}</span>
          </div>
          {sessions.map((sess) => {
            const isActive = sess.sessionId === activeSessionId
            return (
              <div
                key={sess.sessionId}
                onClick={() => setActiveSession(sess.sessionId)}
                className={[
                  'flex items-center gap-1.5 px-3 py-1.5 text-xs cursor-pointer select-none',
                  'whitespace-nowrap border border-b-0 rounded-t-md transition-all',
                  isActive
                    ? 'bg-bg text-fg border-border -mb-px z-10'
                    : 'bg-surface-2 text-muted border-transparent hover:text-fg hover:bg-surface',
                ].join(' ')}
              >
                <StatusIcon status={sess.status} />
                <span className="max-w-[120px] truncate">{sess.label}</span>
                <button
                  onClick={(e) => { e.stopPropagation(); void closeSession(sess.sessionId) }}
                  className="ml-0.5 text-muted hover:text-danger transition-colors"
                  title={t('ssh.closeTab')}
                >
                  <X size={11} />
                </button>
              </div>
            )
          })}
        </div>
      )}

      {/* ── Основной контент ── */}
      <div className="flex-1 flex flex-col overflow-hidden">

        {/* Переключатель Terminal / Files — только когда есть активная подключённая сессия */}
        {activeSess && activeSess.status === 'connected' && (
          <div className="flex items-center gap-1.5 px-3 py-1.5 bg-surface border-b border-border shrink-0">
            <Pill active={activeView === 'terminal'} onClick={() => setView(activeSess.sessionId, 'terminal')}>
              <span className="inline-flex items-center gap-1.5">
                <Terminal size={13} />
                {t('ssh.viewTerminal')}
              </span>
            </Pill>
            <Pill active={activeView === 'sftp'} onClick={() => setView(activeSess.sessionId, 'sftp')}>
              <span className="inline-flex items-center gap-1.5">
                <FolderOpen size={13} />
                {t('ssh.viewFiles')}
              </span>
            </Pill>
            <Pill active={activeView === 'tunnels'} onClick={() => setView(activeSess.sessionId, 'tunnels')}>
              <span className="inline-flex items-center gap-1.5">
                <Cable size={13} />
                {t('ssh.viewTunnels')}
              </span>
            </Pill>
          </div>
        )}

        <div className="flex-1 relative overflow-hidden">
          {/* Экран «Хосты» */}
          {!activeSess && (
            <div className="absolute inset-0 z-10">
              <SshHostsGrid
                profiles={profiles}
                connectedIds={connectedIds}
                onConnect={handleConnect}
                onQuickConnect={(target) => void handleQuickConnect(target)}
                onNew={handleNewProfile}
                onEdit={handleEditProfile}
                onDelete={(p) => void handleDeleteProfile(p.id)}
              />
            </div>
          )}

          {/* Сессии — всегда смонтированы, видна только активная */}
          {sessions.map((sess) => {
            const isActive = sess.sessionId === activeSessionId
            const view = getView(sess.sessionId)
            return (
              <div
                key={sess.sessionId}
                className="absolute inset-0"
                style={{ display: isActive ? 'flex' : 'none', flexDirection: 'column' }}
              >
                {/* Оверлей connecting / error / disconnected */}
                {sess.status !== 'connected' && (
                  <div className="absolute inset-0 z-20 flex flex-col items-center justify-center gap-3 bg-term/95 backdrop-blur-sm">
                    {sess.status === 'connecting' && (
                      <>
                        <Loader size={28} className="text-accent animate-spin" />
                        <p className="text-sm text-muted">{t('ssh.connecting')}</p>
                        <p className="text-xs text-muted/60 font-mono">{sess.host}</p>
                      </>
                    )}
                    {sess.status === 'error' && (
                      <>
                        <div className="w-12 h-12 rounded-full bg-danger/10 flex items-center justify-center">
                          <ServerCrash size={22} className="text-danger" />
                        </div>
                        <p className="text-sm text-term-fg font-medium">{t('ssh.errorConnect')}</p>
                        <p className="text-xs text-danger/80 max-w-xs text-center leading-relaxed">
                          {sess.error}
                        </p>
                        <Button size="sm" variant="secondary" onClick={() => void closeSession(sess.sessionId)} className="mt-1">
                          {t('ssh.closeTab')}
                        </Button>
                      </>
                    )}
                    {sess.status === 'disconnected' && (
                      <>
                        <WifiOff size={24} className="text-muted" />
                        <p className="text-sm text-muted">{t('ssh.disconnected')}</p>
                        <Button size="sm" variant="secondary" onClick={() => void closeSession(sess.sessionId)} className="mt-1">
                          {t('ssh.closeTab')}
                        </Button>
                      </>
                    )}
                  </div>
                )}

                {/* Терминал — всегда монтирован, просто скрыт через CSS */}
                <div
                  className="absolute inset-0"
                  style={{ display: view === 'terminal' ? 'block' : 'none' }}
                >
                  <SshTerminal
                    sessionId={sess.sessionId}
                    host={sess.host}
                    active={visible && isActive && view === 'terminal'}
                  />
                </div>

                {/* SFTP — монтируется при первом открытии и дальше только скрывается:
                    открытые папки и очередь передач переживают переключение вида. */}
                {keepMounted(sess.sessionId, 'sftp') && sess.status === 'connected' && (
                  <div className="absolute inset-0 flex flex-col" style={{ display: view === 'sftp' ? 'flex' : 'none' }}>
                    <SftpBrowser
                      sessionId={sess.sessionId}
                      serverLabel={sess.label}
                      active={visible && isActive && view === 'sftp'}
                      osId={profiles.find((pr) => pr.id === sess.profileId)?.osId}
                    />
                  </div>
                )}

                {/* Туннели — так же; сами туннели живут в бэкенде */}
                {keepMounted(sess.sessionId, 'tunnels') && sess.status === 'connected' && (
                  <div className="absolute inset-0 flex flex-col" style={{ display: view === 'tunnels' ? 'flex' : 'none' }}>
                    <TunnelsPanel
                      sessionId={sess.sessionId}
                      profile={profiles.find((pr) => pr.id === sess.profileId)}
                      active={visible && isActive && view === 'tunnels'}
                    />
                  </div>
                )}
              </div>
            )
          })}
        </div>
      </div>

      {/* Модалка профиля */}
      {showForm && (
        <SshProfileForm
          profile={editProfile}
          onSave={(p) => void handleSaveProfile(p)}
          onCancel={() => { setShowForm(false); setEditProfile(null) }}
        />
      )}

      {/* Запрос пароля */}
      {promptProfile && (
        <SshPasswordPrompt
          profile={promptProfile}
          onConnect={handlePasswordConnect}
          onCancel={() => setPromptProfile(null)}
        />
      )}

      {/* Подтверждение ключа сервера (TOFU) */}
      {hostKeyQueue[0] && <SshHostKeyPrompt request={hostKeyQueue[0]} onDecide={decideHostKey} />}
    </div>
  )
}