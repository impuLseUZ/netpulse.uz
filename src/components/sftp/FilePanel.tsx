/**
 * Панель файлового менеджера (локальная или серверная).
 *
 *  ┌ [иконка] Заголовок            [фильтр] [+папка] [⟳] [👁] ┐
 *  │ [←][→][↑][⌂]  /home/deploy/app  (клик — ввести путь)      │
 *  │ Имя                       Размер   Изменён        Права    │
 *  │ строки (Ctrl/Shift — выделение, двойной клик — открыть/   │
 *  │         передать, ПКМ — меню, F2/Del/F5/F7/Backspace)      │
 *  └ 12 элементов · выбрано 3 (4,2 МБ)    [Загрузить на сервер →] ┘
 */
import { useEffect, useMemo, useRef, useState, type ReactNode, type KeyboardEvent, type PointerEvent } from 'react'
import type { TFunction } from 'i18next'
import {
  ChevronLeft,
  ChevronRight,
  ArrowUp,
  Home,
  FolderPlus,
  RefreshCw,
  Eye,
  EyeOff,
  Search,
  X,
  Loader,
  AlertCircle,
  Folder,
  HardDrive,
  File,
  FileArchive,
  FileImage,
  FileVideo,
  FileAudio,
  FileCode,
  FileText,
  FileSpreadsheet,
  type LucideIcon
} from 'lucide-react'
import { Button } from '@/components/ui'
import { formatDate, formatSize } from './format'
import { crumbs } from './paths'
import type { FilePanelState, PanelEntry, PanelSide, SortField } from './useFilePanel'

const EXT_ICONS: [string[], LucideIcon, string][] = [
  [['zip', 'gz', 'tgz', 'tar', '7z', 'rar', 'bz2', 'xz'], FileArchive, 'text-amber-500'],
  [['jpg', 'jpeg', 'png', 'gif', 'svg', 'webp', 'ico', 'bmp'], FileImage, 'text-fuchsia-400'],
  [['mp4', 'mkv', 'avi', 'mov', 'webm'], FileVideo, 'text-violet-400'],
  [['mp3', 'wav', 'flac', 'ogg'], FileAudio, 'text-pink-400'],
  [['js', 'ts', 'tsx', 'jsx', 'py', 'go', 'rs', 'sh', 'php', 'java', 'c', 'cpp', 'rb', 'json', 'yml', 'yaml', 'toml', 'xml', 'html', 'css', 'sql'], FileCode, 'text-ok'],
  [['csv', 'xls', 'xlsx', 'ods'], FileSpreadsheet, 'text-emerald-400'],
  [['txt', 'md', 'log', 'conf', 'cfg', 'ini', 'env', 'pdf', 'doc', 'docx'], FileText, 'text-sky-400']
]

function EntryIcon({ entry }: { entry: PanelEntry }): JSX.Element {
  if (entry.kind === 'drive') return <HardDrive size={15} className="text-accent shrink-0" />
  if (entry.isDirectory) return <Folder size={15} className="text-accent shrink-0 fill-accent/15" />
  const ext = entry.name.includes('.') ? entry.name.split('.').pop()!.toLowerCase() : ''
  const hit = EXT_ICONS.find(([exts]) => exts.includes(ext))
  const Icon = hit?.[1] ?? File
  return <Icon size={15} className={`${hit?.[2] ?? 'text-muted/70'} shrink-0`} />
}

function InlineName({ initial, placeholder, onCommit, onCancel }: {
  initial: string
  placeholder: string
  onCommit: (v: string) => void
  onCancel: () => void
}): JSX.Element {
  const ref = useRef<HTMLInputElement>(null)
  const [val, setVal] = useState(initial)
  useEffect(() => {
    const el = ref.current
    if (!el) return
    el.focus()
    // Имя без расширения выделено — как в проводнике.
    const dot = initial.lastIndexOf('.')
    el.setSelectionRange(0, dot > 0 ? dot : initial.length)
  }, [initial])
  return (
    <input
      ref={ref}
      value={val}
      placeholder={placeholder}
      spellCheck={false}
      onChange={(e) => setVal(e.target.value)}
      onClick={(e) => e.stopPropagation()}
      onDoubleClick={(e) => e.stopPropagation()}
      onPointerDown={(e) => e.stopPropagation()}
      onKeyDown={(e) => {
        e.stopPropagation()
        if (e.key === 'Enter' && val.trim() && !/[\\/]/.test(val)) onCommit(val.trim())
        if (e.key === 'Escape') onCancel()
      }}
      onBlur={onCancel}
      className="flex-1 min-w-0 bg-bg border border-accent rounded-[6px] px-1.5 py-0.5 text-[12.5px] text-fg outline-none shadow-focus-ring"
    />
  )
}

export interface FilePanelProps {
  side: PanelSide
  panel: FilePanelState
  title: string
  subtitle?: string
  icon: ReactNode
  /** Локальная панель на Windows: `/` — список дисков. */
  windowsDrives: boolean
  transferLabel: string
  transferIcon: LucideIcon
  /** Сюда сейчас перетаскивают файлы (из соседней панели или из проводника). */
  dropActive: boolean
  dropLabel: string
  t: TFunction
  onActivate: (entry: PanelEntry) => void
  onTransfer: (entries: PanelEntry[]) => void
  onRename: (entry: PanelEntry, name: string) => void
  onMkdir: (name: string) => void
  onDelete: (entries: PanelEntry[]) => void
  onHome: () => void
  onUp: () => void
  onRowPointerDown: (entry: PanelEntry, e: PointerEvent) => void
  /** true, если только что закончилось перетаскивание — клик не считается. */
  consumeDrag: () => boolean
  onContextMenu: (e: React.MouseEvent, entry: PanelEntry | null) => void
}

const COLS = 'grid grid-cols-[minmax(0,1fr)_84px_132px_96px] items-center'

export function FilePanel(props: FilePanelProps): JSX.Element {
  const { side, panel: p, title, subtitle, icon, t, windowsDrives } = props
  const listRef = useRef<HTMLDivElement>(null)
  const filterRef = useRef<HTMLInputElement>(null)
  const [editingPath, setEditingPath] = useState(false)
  const [pathDraft, setPathDraft] = useState('')

  // Курсор клавиатуры всегда в поле зрения.
  useEffect(() => {
    if (!p.cursor || !listRef.current) return
    const row = listRef.current.querySelector<HTMLElement>(`[data-path="${CSS.escape(p.cursor)}"]`)
    row?.scrollIntoView({ block: 'nearest' })
  }, [p.cursor])

  const selectedSize = useMemo(
    () => p.selected.filter((e) => !e.isDirectory).reduce((s, e) => s + e.size, 0),
    [p.selected]
  )
  const cursorEntry = p.visible.find((e) => e.path === p.cursor) ?? null
  const actionable = p.selected.length > 0 ? p.selected : cursorEntry ? [cursorEntry] : []
  const realEntries = actionable.filter((e) => e.kind !== 'drive')

  const onKeyDown = (e: KeyboardEvent<HTMLDivElement>): void => {
    if (p.editing) return
    const ctrl = e.ctrlKey || e.metaKey
    const handled = (() => {
      switch (e.key) {
        case 'ArrowDown':
          p.moveCursor(1, e.shiftKey)
          return true
        case 'ArrowUp':
          p.moveCursor(-1, e.shiftKey)
          return true
        case 'Enter':
          if (cursorEntry) props.onActivate(cursorEntry)
          return true
        case 'Backspace':
          props.onUp()
          return true
        case 'Delete':
          if (realEntries.length) props.onDelete(realEntries)
          return true
        case 'F2':
          if (realEntries.length === 1) p.setEditing({ kind: 'rename', path: realEntries[0].path })
          return true
        case 'F5':
          p.refresh()
          return true
        case 'F7':
          p.setEditing({ kind: 'mkdir' })
          return true
        case 'Escape':
          p.clearSelection()
          return true
      }
      if (ctrl && e.key.toLowerCase() === 'a') {
        p.selectAll()
        return true
      }
      if (ctrl && e.key.toLowerCase() === 'f') {
        filterRef.current?.focus()
        return true
      }
      if (e.altKey && e.key === 'ArrowLeft') {
        p.back()
        return true
      }
      if (e.altKey && e.key === 'ArrowRight') {
        p.forward()
        return true
      }
      return false
    })()
    if (handled) e.preventDefault()
  }

  const iconBtn = 'p-1.5 rounded-control text-muted hover:text-fg hover:bg-surface-2 disabled:opacity-30 disabled:pointer-events-none transition-colors'
  const pathCrumbs = p.path ? crumbs(p.path, windowsDrives) : []
  const atRoot = p.path === '/'
  const sortHeader = (field: SortField, label: string, align: 'left' | 'right'): JSX.Element => (
    <button
      type="button"
      onClick={() => p.toggleSort(field)}
      className={`flex items-center gap-1 px-2 py-1.5 text-[11px] font-semibold uppercase tracking-wider transition-colors ${
        p.sort.field === field ? 'text-fg' : 'text-muted hover:text-fg'
      } ${align === 'right' ? 'justify-end' : ''}`}
    >
      {label}
      {p.sort.field === field ? <span className="text-[10px]">{p.sort.dir === 1 ? '↑' : '↓'}</span> : null}
    </button>
  )

  return (
    <section
      data-sftp-panel={side}
      className="relative flex-1 min-w-0 flex flex-col overflow-hidden bg-bg"
      onContextMenu={(e) => {
        e.preventDefault()
        props.onContextMenu(e, null)
      }}
    >
      {/* Шапка */}
      <header className="flex items-center gap-2.5 px-3 h-12 border-b border-border bg-surface shrink-0">
        {icon}
        <div className="min-w-0 flex-1">
          <p className="text-sm font-semibold text-fg truncate leading-tight">{title}</p>
          {subtitle && <p className="text-[11px] text-muted truncate leading-tight font-mono">{subtitle}</p>}
        </div>
        <div className="relative">
          <Search size={12} className="absolute left-2 top-1/2 -translate-y-1/2 text-muted pointer-events-none" />
          <input
            ref={filterRef}
            value={p.filter}
            onChange={(e) => p.setFilter(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Escape') {
                p.setFilter('')
                listRef.current?.focus()
              }
              if (e.key === 'ArrowDown') listRef.current?.focus()
            }}
            placeholder={t('sftp.filter')}
            spellCheck={false}
            className="w-36 h-7 pl-6 pr-6 text-xs bg-bg border border-border rounded-control text-fg placeholder:text-muted outline-none focus:border-accent/60 focus:shadow-focus-ring"
          />
          {p.filter && (
            <button type="button" onClick={() => p.setFilter('')} className="absolute right-1.5 top-1/2 -translate-y-1/2 text-muted hover:text-fg" aria-label={t('sftp.clearFilter')}>
              <X size={12} />
            </button>
          )}
        </div>
        <button type="button" className={iconBtn} title={`${t('sftp.mkdir')} (F7)`} aria-label={t('sftp.mkdir')} disabled={atRoot && windowsDrives} onClick={() => p.setEditing({ kind: 'mkdir' })}>
          <FolderPlus size={15} />
        </button>
        <button type="button" className={iconBtn} title={`${t('sftp.refresh')} (F5)`} aria-label={t('sftp.refresh')} onClick={p.refresh}>
          <RefreshCw size={14} className={p.loading ? 'animate-spin' : ''} />
        </button>
        <button
          type="button"
          className={`${iconBtn} ${p.showHidden ? '!text-accent' : ''}`}
          title={p.showHidden ? t('sftp.hideHidden') : t('sftp.showHidden')}
          aria-label={p.showHidden ? t('sftp.hideHidden') : t('sftp.showHidden')}
          aria-pressed={p.showHidden}
          onClick={() => p.setShowHidden(!p.showHidden)}
        >
          {p.showHidden ? <Eye size={15} /> : <EyeOff size={15} />}
        </button>
      </header>

      {/* Навигация и путь */}
      <div className="flex items-center gap-0.5 px-2 h-9 border-b border-border bg-surface/60 shrink-0">
        <button type="button" className={iconBtn} disabled={!p.canBack} onClick={p.back} title={t('sftp.back')} aria-label={t('sftp.back')}>
          <ChevronLeft size={15} />
        </button>
        <button type="button" className={iconBtn} disabled={!p.canForward} onClick={p.forward} title={t('sftp.forward')} aria-label={t('sftp.forward')}>
          <ChevronRight size={15} />
        </button>
        <button type="button" className={iconBtn} disabled={atRoot} onClick={props.onUp} title={`${t('sftp.up')} (Backspace)`} aria-label={t('sftp.up')}>
          <ArrowUp size={15} />
        </button>
        <button type="button" className={iconBtn} onClick={props.onHome} title={t('sftp.home')} aria-label={t('sftp.home')}>
          <Home size={14} />
        </button>
        {editingPath ? (
          <input
            autoFocus
            value={pathDraft}
            spellCheck={false}
            onChange={(e) => setPathDraft(e.target.value)}
            onBlur={() => setEditingPath(false)}
            onKeyDown={(e) => {
              if (e.key === 'Enter' && pathDraft.trim()) {
                p.open(pathDraft.trim())
                setEditingPath(false)
              }
              if (e.key === 'Escape') setEditingPath(false)
            }}
            className="flex-1 min-w-0 ml-1 h-7 px-2 font-mono text-xs bg-bg border border-accent/60 rounded-control text-fg outline-none shadow-focus-ring"
          />
        ) : (
          <div
            className="flex-1 min-w-0 ml-1 h-7 flex items-center overflow-x-auto rounded-control hover:bg-surface-2/60 cursor-text"
            title={t('sftp.editPath')}
            onClick={(e) => {
              if (e.target === e.currentTarget) {
                setPathDraft(p.path ?? '')
                setEditingPath(true)
              }
            }}
          >
            {pathCrumbs.map((c, i) => (
              <span key={c.path + i} className="flex items-center shrink-0">
                {i > 0 && <ChevronRight size={11} className="text-muted/50 mx-0.5" />}
                <button
                  type="button"
                  onClick={() => i < pathCrumbs.length - 1 && p.open(c.path)}
                  className={`px-1 py-0.5 rounded text-xs whitespace-nowrap transition-colors ${
                    i === pathCrumbs.length - 1 ? 'text-fg font-medium cursor-default' : 'text-muted hover:text-fg hover:bg-surface-2'
                  }`}
                >
                  {c.label || (windowsDrives && side === 'local' ? t('sftp.thisPc') : '/')}
                </button>
              </span>
            ))}
            <span className="flex-1 self-stretch" onClick={() => { setPathDraft(p.path ?? ''); setEditingPath(true) }} />
          </div>
        )}
        {p.loading && <Loader size={13} className="text-accent animate-spin shrink-0 ml-1" />}
      </div>

      {/* Колонки */}
      <div className={`${COLS} border-b border-border bg-surface shrink-0 pr-2`}>
        <div className="pl-2">{sortHeader('name', t('sftp.colName'), 'left')}</div>
        {sortHeader('size', t('sftp.colSize'), 'right')}
        {sortHeader('date', t('sftp.colModified'), 'right')}
        <div className="px-2 text-[11px] font-semibold uppercase tracking-wider text-muted">
          {side === 'remote' ? t('sftp.colPerms') : t('sftp.colKind')}
        </div>
      </div>

      {/* Список */}
      <div
        ref={listRef}
        tabIndex={0}
        onKeyDown={onKeyDown}
        className="relative flex-1 overflow-y-auto outline-none focus-visible:shadow-[inset_0_0_0_1px_rgb(var(--accent)/0.4)]"
        onClick={(e) => {
          if (e.target === e.currentTarget) p.clearSelection()
        }}
      >
        {p.error && (
          <div className="flex items-start gap-2 px-3 py-2 text-xs text-danger bg-danger/10 border-b border-danger/20">
            <AlertCircle size={13} className="shrink-0 mt-px" />
            <span className="flex-1 break-words">{p.error}</span>
            <button type="button" className="text-danger/70 hover:text-danger" onClick={() => p.setError(null)} aria-label={t('sftp.dismiss')}>
              <X size={12} />
            </button>
          </div>
        )}

        {p.editing?.kind === 'mkdir' && (
          <div className={`${COLS} h-8 pr-2 bg-accent/10`}>
            <div className="flex items-center gap-2 pl-3 pr-2 min-w-0">
              <Folder size={15} className="text-accent shrink-0" />
              <InlineName initial="" placeholder={t('sftp.mkdirPlaceholder')} onCommit={props.onMkdir} onCancel={() => p.setEditing(null)} />
            </div>
          </div>
        )}

        {p.visible.map((entry) => {
          const isSel = p.selection.has(entry.path)
          const isCursor = p.cursor === entry.path
          const renaming = p.editing?.kind === 'rename' && p.editing.path === entry.path
          return (
            <div
              key={entry.path}
              data-path={entry.path}
              role="row"
              aria-selected={isSel}
              onPointerDown={(e) => {
                listRef.current?.focus({ preventScroll: true })
                if (e.button === 0 && entry.kind !== 'drive') props.onRowPointerDown(entry, e)
              }}
              onClick={(e) => {
                if (props.consumeDrag()) return
                p.clickEntry(entry.path, { ctrl: e.ctrlKey || e.metaKey, shift: e.shiftKey })
              }}
              onDoubleClick={() => props.onActivate(entry)}
              onContextMenu={(e) => {
                e.preventDefault()
                e.stopPropagation()
                if (!isSel) p.clickEntry(entry.path, { ctrl: false, shift: false })
                props.onContextMenu(e, entry)
              }}
              className={[
                COLS,
                'h-8 pr-2 text-[12.5px] select-none cursor-default border-b border-border/30',
                isSel ? 'bg-accent/15' : 'hover:bg-surface-2/70',
                isCursor ? 'shadow-[inset_2px_0_0_rgb(var(--accent))]' : ''
              ].join(' ')}
            >
              <div className="flex items-center gap-2 pl-3 pr-2 min-w-0">
                <EntryIcon entry={entry} />
                {renaming ? (
                  <InlineName
                    initial={entry.name}
                    placeholder={entry.name}
                    onCommit={(v) => props.onRename(entry, v)}
                    onCancel={() => p.setEditing(null)}
                  />
                ) : (
                  <span className={`truncate ${entry.isDirectory ? 'text-fg font-medium' : 'text-fg/90'} ${entry.name.startsWith('.') ? 'opacity-55' : ''}`}>
                    {entry.name}
                  </span>
                )}
              </div>
              <div className="px-2 text-right text-muted font-mono text-[11.5px] tabular-nums">
                {entry.isDirectory ? '—' : formatSize(entry.size)}
              </div>
              <div className="px-2 text-right text-muted text-[11.5px] tabular-nums whitespace-nowrap">
                {entry.kind === 'drive' ? '' : formatDate(entry.modifiedAt)}
              </div>
              <div className="px-2 text-muted text-[11.5px] font-mono truncate">
                {side === 'remote' ? entry.permissions : entry.kind === 'drive' ? t('sftp.drive') : entry.isDirectory ? t('sftp.folder') : entry.kind}
              </div>
            </div>
          )
        })}

        {!p.loading && !p.error && p.visible.length === 0 && p.editing?.kind !== 'mkdir' && (
          <div className="flex flex-col items-center justify-center gap-2 py-12 text-center pointer-events-none">
            <Folder size={28} strokeWidth={1.5} className="text-muted/40" />
            <p className="text-xs text-muted">{p.filter ? t('sftp.noMatches') : t('sftp.emptyDir')}</p>
          </div>
        )}
      </div>

      {/* Подсветка зоны сброса */}
      {props.dropActive && (
        <div className="absolute inset-0 top-12 z-10 pointer-events-none border-2 border-dashed border-accent rounded-[6px] bg-accent/[0.07] flex items-center justify-center">
          <div className="flex items-center gap-2 rounded-card bg-accent text-accent-fg px-5 py-2.5 shadow-elevate-2 text-sm font-semibold">
            <props.transferIcon size={16} />
            {props.dropLabel}
          </div>
        </div>
      )}

      {/* Статус и передача */}
      <footer className="flex items-center gap-2 h-10 px-3 border-t border-border bg-surface shrink-0 text-[11px] text-muted">
        <span className="tabular-nums whitespace-nowrap shrink-0">{t('sftp.itemsCount', { count: p.visible.length })}</span>
        {p.selected.length > 0 ? (
          <span className="flex-1 min-w-0 truncate tabular-nums whitespace-nowrap">
            · {t('sftp.selectedCount', { count: p.selected.length })}
            {selectedSize > 0 ? ` (${formatSize(selectedSize)})` : ''}
          </span>
        ) : (
          <span className="flex-1 min-w-0 truncate text-muted/70 text-right">{t('sftp.dragHint')}</span>
        )}
        <Button
          size="sm"
          variant={realEntries.length && p.selected.length ? 'primary' : 'secondary'}
          disabled={!(p.selected.length > 0 && realEntries.length > 0)}
          onClick={() => props.onTransfer(realEntries)}
          className="shrink-0"
        >
          {side === 'remote' && <props.transferIcon size={13} />}
          {props.transferLabel}
          {side === 'local' && <props.transferIcon size={13} />}
        </Button>
      </footer>

    </section>
  )
}
