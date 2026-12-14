/**
 * SftpBrowser — двухпанельный файловый менеджер поверх SSH-сессии (Модуль 8.2).
 *
 * Слева — этот компьютер, справа — сервер. Передача:
 *  - перетаскивание между панелями (своё, на событиях мыши: HTML5 drag&drop
 *    в WebView2 под Tauri на Windows не работает) и из проводника ОС
 *    (событие Tauri onDragDropEvent — с настоящими путями файлов);
 *  - двойной клик / Enter по файлу, кнопка в строке состояния, контекстное меню;
 *  - папки целиком (рекурсивно), очередь по 3 файла одновременно.
 */
import { useCallback, useEffect, useMemo, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { useTranslation } from 'react-i18next'
import {
  AlertCircle,
  Loader,
  Monitor,
  Server,
  Upload,
  Download,
  FolderOpen,
  Pencil,
  Copy,
  FolderPlus,
  RefreshCw,
  Eye,
  Trash2,
  Files
} from 'lucide-react'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { Button, Modal } from '@/components/ui'
import { osLogo } from '@/lib/osLogos'
import type { SftpProgressEvent } from '@shared/ssh-types'
import { FilePanel } from './sftp/FilePanel'
import { TransferDock, type TransferItem } from './sftp/TransferDock'
import { ContextMenu, type MenuEntry } from './sftp/ContextMenu'
import { useFilePanel, type ListResult, type PanelEntry, type PanelSide } from './sftp/useFilePanel'
import { joinLocal, joinRemote, parentLocal, parentRemote, baseName } from './sftp/paths'

interface Props {
  sessionId: string
  serverLabel: string
  active: boolean
  /** ОС сервера — для иконки в шапке правой панели. */
  osId?: string
}

const CONCURRENCY = 3
const IS_WINDOWS = typeof navigator !== 'undefined' && /windows/i.test(navigator.userAgent)

function ensureOk<T>(res: { ok: true; data: T } | { ok: false; error: { message: string } }): T {
  if (!res.ok) throw new Error(res.error.message)
  return res.data
}

export function SftpBrowser({ sessionId, serverLabel, active, osId }: Props): JSX.Element {
  const { t } = useTranslation()
  const rootRef = useRef<HTMLDivElement>(null)
  const [sftpStatus, setSftpStatus] = useState<'idle' | 'opening' | 'ready' | 'error'>('idle')
  const [sftpError, setSftpError] = useState<string | null>(null)

  // ── Листинги ─────────────────────────────────────────────────────────────
  const localLister = useCallback(async (path: string, showHidden: boolean): Promise<ListResult> => {
    const data = ensureOk(
      await window.netpulse.sftp.localList({ localPath: path === '~' ? '' : path, showHidden, getHome: path === '~' })
    )
    if (data.drives) {
      return {
        path: '/',
        entries: data.drives.map((d) => ({ name: d, path: d, isDirectory: true, size: 0, modifiedAt: 0, kind: 'drive' }))
      }
    }
    return { path: data.path, entries: data.entries }
  }, [])

  const remoteLister = useCallback(
    async (path: string): Promise<ListResult> => {
      let target = path
      if (target === '~') {
        const home = await window.netpulse.sftp.realpath(sessionId, '.')
        target = home.ok ? home.data : '/'
      }
      const data = ensureOk(await window.netpulse.sftp.list({ sessionId, remotePath: target }))
      return {
        path: data.path,
        entries: data.entries.map((e) => ({
          name: e.name,
          path: e.path,
          isDirectory: e.isDirectory,
          size: e.size,
          modifiedAt: e.modifiedAt,
          permissions: e.permissions
        }))
      }
    },
    [sessionId]
  )

  const local = useFilePanel(localLister)
  const remote = useFilePanel(remoteLister)
  const panelOf = (side: PanelSide): typeof local => (side === 'local' ? local : remote)

  // ── SFTP-канал и прогресс ────────────────────────────────────────────────
  const [transfers, setTransfers] = useState<Map<string, TransferItem>>(new Map())

  useEffect(() => {
    if (!active || sftpStatus !== 'idle') return
    setSftpStatus('opening')
    void window.netpulse.sftp.open(sessionId).then((res) => {
      if (res.ok) setSftpStatus('ready')
      else {
        setSftpStatus('error')
        setSftpError(res.error.message)
      }
    })
  }, [active, sftpStatus, sessionId])

  useEffect(
    () =>
      window.netpulse.sftp.onProgress((ev: SftpProgressEvent) => {
        if (ev.sessionId !== sessionId) return
        setTransfers((prev) => {
          const next = new Map(prev)
          next.set(ev.transferId, { ...ev, startedAt: prev.get(ev.transferId)?.startedAt ?? Date.now() })
          return next
        })
      }),
    [sessionId]
  )

  const localOpen = local.open
  const remoteOpen = remote.open
  useEffect(() => {
    localOpen('~')
  }, [localOpen])
  useEffect(() => {
    if (sftpStatus === 'ready') remoteOpen('~')
  }, [sftpStatus, remoteOpen])

  // Браузер остаётся смонтированным, пока открыт терминал или другой раздел. При
  // возврате остаёмся в тех же папках, но перечитываем их: файлы могли измениться
  // из терминала. Первое открытие сюда не попадает — там загружается `~` (эффект выше).
  const localRefresh = local.refresh
  const remoteRefresh = remote.refresh
  const wasActive = useRef(active)
  useEffect(() => {
    const returned = active && !wasActive.current
    wasActive.current = active
    if (!returned || sftpStatus !== 'ready') return
    localRefresh()
    remoteRefresh()
  }, [active, sftpStatus, localRefresh, remoteRefresh])

  // ── Очередь передач ──────────────────────────────────────────────────────
  const queueRef = useRef<{ tasks: (() => Promise<void>)[]; running: number; touched: Set<PanelSide>; gen: number }>({
    tasks: [],
    running: 0,
    touched: new Set(),
    gen: 0
  })
  const [queued, setQueued] = useState(0)
  const refreshRef = useRef({ local: local.refresh, remote: remote.refresh })
  refreshRef.current = { local: local.refresh, remote: remote.refresh }

  const pump = useCallback(() => {
    const q = queueRef.current
    while (q.running < CONCURRENCY && q.tasks.length > 0) {
      const task = q.tasks.shift()!
      q.running++
      void task()
        .catch(() => undefined) // ошибка уже показана в доке событием «error»
        .finally(() => {
          q.running--
          setQueued(q.tasks.length)
          if (q.running === 0 && q.tasks.length === 0) {
            q.touched.forEach((s) => refreshRef.current[s]())
            q.touched.clear()
          }
          pump()
        })
    }
    setQueued(q.tasks.length)
  }, [])

  const enqueue = useCallback(
    (target: PanelSide, task: () => Promise<void>) => {
      queueRef.current.touched.add(target)
      queueRef.current.tasks.push(task)
      pump()
    },
    [pump]
  )

  /** Локальное → сервер; папки обходятся рекурсивно. */
  const upload = useCallback(
    async (entries: PanelEntry[], remoteDir: string, gen: number): Promise<void> => {
      for (const e of entries) {
        if (queueRef.current.gen !== gen) return
        if (e.isDirectory) {
          const target = joinRemote(remoteDir, e.name)
          await window.netpulse.sftp.mkdir({ sessionId, remotePath: target }) // уже есть — не страшно
          queueRef.current.touched.add('remote')
          const children = ensureOk(await window.netpulse.sftp.localList({ localPath: e.path, showHidden: true }))
          await upload(children.entries, target, gen)
        } else {
          enqueue('remote', async () => {
            ensureOk(await window.netpulse.sftp.transferToRemote({ sessionId, localPath: e.path, remotePath: remoteDir, direction: 'upload' }))
          })
        }
      }
    },
    [sessionId, enqueue]
  )

  /** Сервер → локальное; папки обходятся рекурсивно. */
  const download = useCallback(
    async (entries: PanelEntry[], localDir: string, gen: number): Promise<void> => {
      for (const e of entries) {
        if (queueRef.current.gen !== gen) return
        if (e.isDirectory) {
          const target = joinLocal(localDir, e.name)
          ensureOk(await window.netpulse.sftp.localMkdir(target))
          queueRef.current.touched.add('local')
          const children = ensureOk(await window.netpulse.sftp.list({ sessionId, remotePath: e.path }))
          await download(children.entries, target, gen)
        } else {
          enqueue('local', async () => {
            ensureOk(await window.netpulse.sftp.transferToLocal({ sessionId, localPath: localDir, remotePath: e.path, direction: 'download' }))
          })
        }
      }
    },
    [sessionId, enqueue]
  )

  const transferFrom = useCallback(
    (side: PanelSide, entries: PanelEntry[]) => {
      const items = entries.filter((e) => e.kind !== 'drive')
      if (items.length === 0) return
      const gen = queueRef.current.gen
      if (side === 'local') {
        if (!remote.path) return
        void upload(items, remote.path, gen).catch((err: Error) => remote.setError(err.message))
      } else {
        if (!local.path || (IS_WINDOWS && local.path === '/')) {
          local.setError(t('sftp.pickLocalFolder'))
          return
        }
        void download(items, local.path, gen).catch((err: Error) => local.setError(err.message))
      }
    },
    [local, remote, upload, download, t]
  )

  const cancelAll = useCallback(() => {
    const q = queueRef.current
    q.gen++
    q.tasks = []
    setQueued(0)
    transfers.forEach((tr) => {
      if (tr.status === 'active') void window.netpulse.sftp.cancelTransfer({ sessionId, transferId: tr.transferId })
    })
  }, [transfers, sessionId])

  // ── Операции с файлами ───────────────────────────────────────────────────
  const activate = (side: PanelSide, entry: PanelEntry): void => {
    if (entry.isDirectory) panelOf(side).open(entry.path)
    else transferFrom(side, [entry])
  }

  const goUp = (side: PanelSide): void => {
    const p = panelOf(side)
    if (!p.path || p.path === '/') return
    p.open(side === 'local' ? parentLocal(p.path) : parentRemote(p.path))
  }

  const rename = async (side: PanelSide, entry: PanelEntry, name: string): Promise<void> => {
    const p = panelOf(side)
    p.setEditing(null)
    if (name === entry.name) return
    const res =
      side === 'local'
        ? await window.netpulse.sftp.localRename(entry.path, joinLocal(parentLocal(entry.path), name))
        : await window.netpulse.sftp.rename({ sessionId, oldPath: entry.path, newPath: joinRemote(parentRemote(entry.path), name) })
    if (!res.ok) p.setError(res.error.message)
    p.refresh()
  }

  const mkdir = async (side: PanelSide, name: string): Promise<void> => {
    const p = panelOf(side)
    p.setEditing(null)
    if (!p.path) return
    const res =
      side === 'local'
        ? await window.netpulse.sftp.localMkdir(joinLocal(p.path, name))
        : await window.netpulse.sftp.mkdir({ sessionId, remotePath: joinRemote(p.path, name) })
    if (!res.ok) p.setError(res.error.message)
    p.refresh()
  }

  const deleteRemoteTree = useCallback(
    async (entry: PanelEntry): Promise<void> => {
      if (entry.isDirectory) {
        const children = ensureOk(await window.netpulse.sftp.list({ sessionId, remotePath: entry.path }))
        for (const c of children.entries) await deleteRemoteTree(c)
      }
      ensureOk(await window.netpulse.sftp.delete({ sessionId, remotePath: entry.path, isDirectory: entry.isDirectory }))
    },
    [sessionId]
  )

  const [confirmDelete, setConfirmDelete] = useState<{ side: PanelSide; entries: PanelEntry[] } | null>(null)
  const [deleting, setDeleting] = useState(false)

  const runDelete = async (): Promise<void> => {
    if (!confirmDelete) return
    const { side, entries } = confirmDelete
    const p = panelOf(side)
    setDeleting(true)
    try {
      for (const e of entries) {
        if (side === 'local') ensureOk(await window.netpulse.sftp.localDelete(e.path))
        else await deleteRemoteTree(e)
      }
    } catch (err) {
      p.setError((err as Error).message)
    } finally {
      setDeleting(false)
      setConfirmDelete(null)
      p.refresh()
    }
  }

  // ── Перетаскивание между панелями ────────────────────────────────────────
  const dragRef = useRef<{ side: PanelSide; entries: PanelEntry[]; x: number; y: number; started: boolean } | null>(null)
  const justDragged = useRef(false)
  const [drag, setDrag] = useState<{ side: PanelSide; count: number; x: number; y: number; over: PanelSide | null } | null>(null)
  const [osOver, setOsOver] = useState<PanelSide | null>(null)

  const panelAt = useCallback((x: number, y: number): PanelSide | null => {
    const el = document.elementFromPoint(x, y)
    if (!el || !rootRef.current?.contains(el)) return null
    return (el.closest('[data-sftp-panel]')?.getAttribute('data-sftp-panel') as PanelSide | null) ?? null
  }, [])

  const transferRef = useRef(transferFrom)
  transferRef.current = transferFrom

  useEffect(() => {
    const move = (e: PointerEvent): void => {
      const d = dragRef.current
      if (!d) return
      if (!d.started && Math.hypot(e.clientX - d.x, e.clientY - d.y) < 6) return
      d.started = true
      setDrag({ side: d.side, count: d.entries.length, x: e.clientX, y: e.clientY, over: panelAt(e.clientX, e.clientY) })
    }
    const up = (e: PointerEvent): void => {
      const d = dragRef.current
      dragRef.current = null
      if (!d?.started) return
      // Клик после отпускания (если браузер его пришлёт) не должен менять выделение.
      // Если отпустили над другим элементом, клика не будет — флаг гаснет сам,
      // иначе он «съел» бы следующий настоящий клик.
      justDragged.current = true
      setTimeout(() => {
        justDragged.current = false
      }, 0)
      setDrag(null)
      const over = panelAt(e.clientX, e.clientY)
      if (over && over !== d.side) transferRef.current(d.side, d.entries)
    }
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    return () => {
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
    }
  }, [panelAt])

  const startRowDrag = (side: PanelSide) => (entry: PanelEntry, e: ReactPointerEvent): void => {
    const p = panelOf(side)
    const entries = p.selection.has(entry.path) ? p.selected : [entry]
    dragRef.current = { side, entries, x: e.clientX, y: e.clientY, started: false }
  }
  const consumeDrag = (): boolean => {
    if (!justDragged.current) return false
    justDragged.current = false
    return true
  }

  // ── Файлы из проводника ОС → сервер ──────────────────────────────────────
  const osDropRef = useRef({ remotePath: remote.path, upload, setError: remote.setError })
  osDropRef.current = { remotePath: remote.path, upload, setError: remote.setError }

  useEffect(() => {
    if (!active || sftpStatus !== 'ready') return
    let unlisten: (() => void) | undefined
    let disposed = false
    const toCss = (pos: { x: number; y: number }): [number, number] => [pos.x / window.devicePixelRatio, pos.y / window.devicePixelRatio]
    try {
      void getCurrentWebview()
        .onDragDropEvent((ev) => {
          const payload = ev.payload
          if (payload.type === 'leave') {
            setOsOver(null)
            return
          }
          const side = panelAt(...toCss(payload.position))
          if (payload.type !== 'drop') {
            setOsOver(side === 'remote' ? 'remote' : null)
            return
          }
          setOsOver(null)
          const { remotePath, upload: up, setError } = osDropRef.current
          if (side !== 'remote' || !remotePath) return
          void Promise.all(payload.paths.map(async (p) => ensureOk(await window.netpulse.sftp.localStat(p))))
            .then((entries) => up(entries, remotePath, queueRef.current.gen))
            .catch((err: Error) => setError(err.message))
        })
        .then((fn) => {
          if (disposed) fn()
          else unlisten = fn
        })
        .catch(() => undefined)
    } catch {
      // Вне Tauri (превью в браузере) — без перетаскивания из ОС.
    }
    return () => {
      disposed = true
      unlisten?.()
    }
  }, [active, sftpStatus, panelAt])

  // ── Контекстное меню ─────────────────────────────────────────────────────
  const [menu, setMenu] = useState<{ x: number; y: number; side: PanelSide; entry: PanelEntry | null } | null>(null)

  const menuItems = useMemo((): MenuEntry[] => {
    if (!menu) return []
    const p = panelOf(menu.side)
    const sel = menu.entry ? (p.selection.has(menu.entry.path) ? p.selected : [menu.entry]) : []
    const real = sel.filter((e) => e.kind !== 'drive')
    const isLocal = menu.side === 'local'
    const items: MenuEntry[] = []
    if (menu.entry?.isDirectory && sel.length === 1) items.push({ label: t('sftp.open'), icon: FolderOpen, hint: 'Enter', run: () => p.open(menu.entry!.path) })
    if (real.length) {
      items.push({
        label: isLocal ? t('sftp.uploadToServer') : t('sftp.downloadHere'),
        icon: isLocal ? Upload : Download,
        run: () => transferFrom(menu.side, real)
      })
      if (real.length === 1) items.push({ label: t('sftp.rename'), icon: Pencil, hint: 'F2', run: () => p.setEditing({ kind: 'rename', path: real[0].path }) })
      items.push({ label: t('sftp.copyPath'), icon: Copy, run: () => void navigator.clipboard?.writeText(real.map((e) => e.path).join('\n')) })
      items.push('separator')
    }
    const canMkdir = !(isLocal && IS_WINDOWS && p.path === '/')
    items.push({ label: t('sftp.mkdir'), icon: FolderPlus, hint: 'F7', disabled: !canMkdir, run: () => p.setEditing({ kind: 'mkdir' }) })
    items.push({ label: t('sftp.refresh'), icon: RefreshCw, hint: 'F5', run: p.refresh })
    items.push({ label: p.showHidden ? t('sftp.hideHidden') : t('sftp.showHidden'), icon: Eye, run: () => p.setShowHidden(!p.showHidden) })
    if (real.length) {
      items.push('separator')
      items.push({
        label: isLocal ? t('sftp.moveToTrash') : t('sftp.delete'),
        icon: Trash2,
        hint: 'Del',
        danger: true,
        run: () => setConfirmDelete({ side: menu.side, entries: real })
      })
    }
    return items
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [menu, local, remote, transferFrom, t])

  // ── Отрисовка ────────────────────────────────────────────────────────────
  if (sftpStatus === 'opening' || sftpStatus === 'idle') {
    return (
      <div className="h-full flex items-center justify-center gap-3 text-muted">
        <Loader size={20} className="animate-spin text-accent" />
        <span className="text-sm">{t('sftp.opening')}</span>
      </div>
    )
  }
  if (sftpStatus === 'error') {
    return (
      <div className="h-full flex flex-col items-center justify-center gap-3 text-center px-8">
        <AlertCircle size={28} className="text-danger" />
        <p className="text-sm font-medium text-fg">{t('sftp.errorOpen')}</p>
        <p className="text-xs text-muted max-w-md">{sftpError}</p>
        <Button variant="primary" onClick={() => { setSftpStatus('idle'); setSftpError(null) }} className="mt-2">
          {t('sftp.retry')}
        </Button>
      </div>
    )
  }

  const logo = osLogo(osId)
  const serverIcon = (
    <div
      className="w-8 h-8 rounded-[9px] flex items-center justify-center shrink-0 bg-accent/15"
      style={logo ? { backgroundColor: logo.background } : undefined}
      title={logo?.title}
    >
      {logo?.path ? (
        <svg viewBox="0 0 24 24" width={17} height={17} fill={logo.foreground} aria-hidden>
          <path d={logo.path} />
        </svg>
      ) : (
        <Server size={16} className="text-accent" style={logo ? { color: logo.foreground } : undefined} />
      )}
    </div>
  )
  const localIcon = (
    <div className="w-8 h-8 rounded-[9px] flex items-center justify-center shrink-0 bg-surface-3">
      <Monitor size={16} className="text-fg/80" />
    </div>
  )
  const deleteNames = confirmDelete?.entries.map((e) => e.name) ?? []
  const deleteHasDirs = confirmDelete?.entries.some((e) => e.isDirectory) ?? false

  return (
    <div ref={rootRef} className="h-full flex flex-col overflow-hidden bg-bg">
      <div className="flex-1 flex min-h-0 divide-x divide-border">
        <FilePanel
          side="local"
          panel={local}
          title={t('sftp.localTitle')}
          subtitle={local.path ?? ''}
          icon={localIcon}
          windowsDrives={IS_WINDOWS}
          transferLabel={t('sftp.uploadToServer')}
          transferIcon={Upload}
          dropActive={drag?.over === 'local' && drag.side === 'remote'}
          dropLabel={t('sftp.dropDownload')}
          t={t}
          onActivate={(e) => activate('local', e)}
          onTransfer={(entries) => transferFrom('local', entries)}
          onRename={(e, n) => void rename('local', e, n)}
          onMkdir={(n) => void mkdir('local', n)}
          onDelete={(entries) => setConfirmDelete({ side: 'local', entries })}
          onHome={() => local.open('~')}
          onUp={() => goUp('local')}
          onRowPointerDown={startRowDrag('local')}
          consumeDrag={consumeDrag}
          onContextMenu={(e, entry) => setMenu({ x: e.clientX, y: e.clientY, side: 'local', entry })}
        />
        <FilePanel
          side="remote"
          panel={remote}
          title={serverLabel}
          subtitle={remote.path ?? ''}
          icon={serverIcon}
          windowsDrives={false}
          transferLabel={t('sftp.downloadHere')}
          transferIcon={Download}
          dropActive={(drag?.over === 'remote' && drag.side === 'local') || osOver === 'remote'}
          dropLabel={t('sftp.dropUpload')}
          t={t}
          onActivate={(e) => activate('remote', e)}
          onTransfer={(entries) => transferFrom('remote', entries)}
          onRename={(e, n) => void rename('remote', e, n)}
          onMkdir={(n) => void mkdir('remote', n)}
          onDelete={(entries) => setConfirmDelete({ side: 'remote', entries })}
          onHome={() => remote.open('~')}
          onUp={() => goUp('remote')}
          onRowPointerDown={startRowDrag('remote')}
          consumeDrag={consumeDrag}
          onContextMenu={(e, entry) => setMenu({ x: e.clientX, y: e.clientY, side: 'remote', entry })}
        />
      </div>

      <TransferDock
        transfers={[...transfers.values()]}
        queued={queued}
        t={t}
        onCancel={(id) => void window.netpulse.sftp.cancelTransfer({ sessionId, transferId: id })}
        onCancelAll={cancelAll}
        onDismiss={(id) => setTransfers((m) => { const n = new Map(m); n.delete(id); return n })}
        onClearFinished={() => setTransfers((m) => new Map([...m].filter(([, v]) => v.status === 'active')))}
      />

      {/* «Призрак» перетаскивания */}
      {drag && (
        <div
          className="fixed z-50 pointer-events-none flex items-center gap-1.5 rounded-control bg-surface border border-border-strong shadow-elevate-2 px-2.5 py-1.5 text-xs text-fg"
          style={{ left: drag.x + 14, top: drag.y + 12 }}
        >
          <Files size={13} className="text-accent" />
          {t('sftp.dragCount', { count: drag.count })}
          {drag.over && drag.over !== drag.side && (
            <span className="text-accent font-medium">→ {drag.over === 'remote' ? serverLabel : t('sftp.localTitle')}</span>
          )}
        </div>
      )}

      {menu && <ContextMenu x={menu.x} y={menu.y} items={menuItems} onClose={() => setMenu(null)} />}

      {confirmDelete && (
        <Modal
          open
          onClose={() => !deleting && setConfirmDelete(null)}
          widthClassName="max-w-sm"
          title={
            confirmDelete.side === 'local'
              ? t('sftp.confirmTrashTitle', { count: deleteNames.length })
              : t('sftp.confirmDeleteTitle', { count: deleteNames.length })
          }
          footer={
            <div className="flex justify-end gap-2">
              <Button variant="secondary" disabled={deleting} onClick={() => setConfirmDelete(null)}>
                {t('ssh.cancel')}
              </Button>
              <Button variant="danger" disabled={deleting} onClick={() => void runDelete()}>
                {deleting && <Loader size={13} className="animate-spin" />}
                {confirmDelete.side === 'local' ? t('sftp.moveToTrash') : t('sftp.delete')}
              </Button>
            </div>
          }
        >
          <ul className="text-sm text-fg space-y-1 mb-3">
            {deleteNames.slice(0, 5).map((n) => (
              <li key={n} className="truncate font-mono text-xs">
                {baseName(n)}
              </li>
            ))}
            {deleteNames.length > 5 && <li className="text-xs text-muted">{t('sftp.andMore', { count: deleteNames.length - 5 })}</li>}
          </ul>
          <p className={`text-xs leading-relaxed ${confirmDelete.side === 'remote' ? 'text-danger' : 'text-muted'}`}>
            {confirmDelete.side === 'local'
              ? t('sftp.confirmTrashHint')
              : deleteHasDirs
                ? t('sftp.confirmDeleteDirsHint')
                : t('sftp.confirmDeleteHint')}
          </p>
        </Modal>
      )}
    </div>
  )
}
