/**
 * Состояние одной панели файлового менеджера: путь и история, список, выделение
 * (Ctrl — добавить, Shift — диапазон), курсор для клавиатуры, фильтр, сортировка,
 * режим правки (переименование в строке / новая папка).
 */
import { useCallback, useMemo, useRef, useState } from 'react'

export type PanelSide = 'local' | 'remote'

export interface PanelEntry {
  name: string
  path: string
  isDirectory: boolean
  size: number
  modifiedAt: number
  permissions?: string
  kind?: string
}

export interface ListResult {
  path: string
  entries: PanelEntry[]
}

export type SortField = 'name' | 'size' | 'date'
export type Editing = { kind: 'rename'; path: string } | { kind: 'mkdir' } | null

/** `~` — домашняя папка; остальное — путь. Ошибка листинга — исключение с текстом. */
export type Lister = (path: string, showHidden: boolean) => Promise<ListResult>

export function useFilePanel(lister: Lister) {
  const listerRef = useRef(lister)
  listerRef.current = lister

  const [path, setPath] = useState<string | null>(null)
  const [entries, setEntries] = useState<PanelEntry[]>([])
  const [loading, setLoading] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [history, setHistory] = useState<{ list: string[]; idx: number }>({ list: [], idx: -1 })
  const [selection, setSelection] = useState<Set<string>>(new Set())
  const [anchor, setAnchor] = useState<string | null>(null)
  const [cursor, setCursor] = useState<string | null>(null)
  const [filter, setFilter] = useState('')
  const [showHidden, setShowHiddenState] = useState(false)
  const [sort, setSort] = useState<{ field: SortField; dir: 1 | -1 }>({ field: 'name', dir: 1 })
  const [editing, setEditing] = useState<Editing>(null)
  const showHiddenRef = useRef(showHidden)
  const pathRef = useRef<string | null>(null)

  const load = useCallback(async (target: string, mode: 'push' | 'none' | 'refresh') => {
    setLoading(true)
    setError(null)
    try {
      const res = await listerRef.current(target, showHiddenRef.current)
      const changedDir = res.path !== pathRef.current
      pathRef.current = res.path
      setPath(res.path)
      setEntries(res.entries)
      setEditing(null)
      if (mode === 'refresh' && !changedDir) {
        // Обновление на месте: сохраняем выделение того, что ещё существует.
        const still = new Set(res.entries.map((e) => e.path))
        setSelection((sel) => new Set([...sel].filter((p) => still.has(p))))
      } else {
        setSelection(new Set())
        setCursor(null)
        setAnchor(null)
        setFilter('')
      }
      if (mode === 'push') {
        setHistory((h) => {
          if (h.list[h.idx] === res.path) return h
          const list = [...h.list.slice(0, h.idx + 1), res.path]
          return { list, idx: list.length - 1 }
        })
      }
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
    } finally {
      setLoading(false)
    }
  }, [])

  const open = useCallback((target: string) => void load(target, 'push'), [load])
  const refresh = useCallback(() => {
    if (pathRef.current) void load(pathRef.current, 'refresh')
  }, [load])

  const historyRef = useRef(history)
  historyRef.current = history
  const goHistory = useCallback(
    (delta: 1 | -1) => {
      const h = historyRef.current
      const idx = h.idx + delta
      if (idx < 0 || idx >= h.list.length) return
      setHistory({ ...h, idx })
      void load(h.list[idx], 'none')
    },
    [load]
  )

  const setShowHidden = useCallback(
    (v: boolean) => {
      showHiddenRef.current = v
      setShowHiddenState(v)
      if (pathRef.current) void load(pathRef.current, 'refresh')
    },
    [load]
  )

  /** Видимые записи: скрытые (точка в начале) — по флагу, фильтр, сортировка; папки сверху. */
  const visible = useMemo(() => {
    const q = filter.trim().toLowerCase()
    const list = entries.filter(
      (e) => (showHidden || !e.name.startsWith('.')) && (!q || e.name.toLowerCase().includes(q))
    )
    return list.sort((a, b) => {
      if (a.isDirectory !== b.isDirectory) return a.isDirectory ? -1 : 1
      let cmp = 0
      if (sort.field === 'size') cmp = a.size - b.size
      else if (sort.field === 'date') cmp = a.modifiedAt - b.modifiedAt
      if (cmp === 0) cmp = a.name.localeCompare(b.name, undefined, { sensitivity: 'base', numeric: true })
      return cmp * sort.dir
    })
  }, [entries, filter, showHidden, sort])

  const toggleSort = useCallback(
    (field: SortField) => setSort((s) => (s.field === field ? { field, dir: s.dir === 1 ? -1 : 1 } : { field, dir: 1 })),
    []
  )

  /** Клик по строке: обычный — одна запись, Ctrl/⌘ — добавить/убрать, Shift — диапазон. */
  const clickEntry = useCallback(
    (p: string, mods: { ctrl: boolean; shift: boolean }) => {
      setCursor(p)
      if (mods.shift && anchor) {
        const paths = visible.map((e) => e.path)
        const [a, b] = [paths.indexOf(anchor), paths.indexOf(p)].sort((x, y) => x - y)
        if (a >= 0 && b >= 0) {
          setSelection(new Set(paths.slice(a, b + 1)))
          return
        }
      }
      if (mods.ctrl) {
        setSelection((sel) => {
          const next = new Set(sel)
          if (next.has(p)) next.delete(p)
          else next.add(p)
          return next
        })
      } else {
        setSelection(new Set([p]))
      }
      setAnchor(p)
    },
    [anchor, visible]
  )

  /** Клавиши ↑/↓ (Shift — расширить выделение). */
  const moveCursor = useCallback(
    (delta: 1 | -1, extend: boolean) => {
      if (visible.length === 0) return
      const paths = visible.map((e) => e.path)
      const cur = cursor ? paths.indexOf(cursor) : -1
      const next = paths[Math.min(paths.length - 1, Math.max(0, cur + delta))] ?? paths[0]
      setCursor(next)
      if (extend && anchor) {
        const [a, b] = [paths.indexOf(anchor), paths.indexOf(next)].sort((x, y) => x - y)
        setSelection(new Set(paths.slice(a, b + 1)))
      } else {
        setSelection(new Set([next]))
        setAnchor(next)
      }
    },
    [visible, cursor, anchor]
  )

  const selectAll = useCallback(() => setSelection(new Set(visible.map((e) => e.path))), [visible])
  const clearSelection = useCallback(() => setSelection(new Set()), [])

  /** Выделенные записи (в порядке показа); если ничего не выделено — запись под курсором. */
  const selected = useMemo(() => visible.filter((e) => selection.has(e.path)), [visible, selection])

  return {
    path,
    entries,
    visible,
    loading,
    error,
    setError,
    canBack: history.idx > 0,
    canForward: history.idx < history.list.length - 1,
    open,
    refresh,
    back: () => goHistory(-1),
    forward: () => goHistory(1),
    selection,
    selected,
    cursor,
    clickEntry,
    moveCursor,
    selectAll,
    clearSelection,
    setSelection,
    filter,
    setFilter,
    showHidden,
    setShowHidden,
    sort,
    toggleSort,
    editing,
    setEditing
  }
}

export type FilePanelState = ReturnType<typeof useFilePanel>
