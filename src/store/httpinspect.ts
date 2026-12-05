/**
 * Состояние HTTP-инспектора. Живёт в zustand, а не в странице: запрос и ответ
 * не теряются при переходе в другой раздел, а запрос в полёте продолжается.
 *
 * История (последние 50 запросов) хранится в localStorage уже без секретов —
 * см. `redactForHistory`: токены, пароли, cookies и Authorization не пишутся.
 */
import { create } from 'zustand'
import type { HttpResponseResult } from '@shared/httpinspect-types'
import { buildQuery, emptyDraft, redactForHistory, type RequestDraft } from '@/components/http/model'

export interface HistoryEntry {
  id: string
  ts: number
  draft: RequestDraft
  status?: number
  elapsedMs?: number
  error?: string
}

const HISTORY_KEY = 'netpulse.http.history'
const HISTORY_LIMIT = 50

function loadHistory(): HistoryEntry[] {
  try {
    const raw = localStorage.getItem(HISTORY_KEY)
    const list = raw ? (JSON.parse(raw) as HistoryEntry[]) : []
    return Array.isArray(list) ? list.filter((e) => e && e.draft && typeof e.draft.url === 'string').slice(0, HISTORY_LIMIT) : []
  } catch {
    return []
  }
}

function saveHistory(list: HistoryEntry[]): void {
  try {
    localStorage.setItem(HISTORY_KEY, JSON.stringify(list))
  } catch {
    /* хранилище недоступно — история просто не переживёт перезапуск */
  }
}

interface HttpInspectState {
  draft: RequestDraft
  response: HttpResponseResult | null
  error: string | null
  loading: boolean
  requestId: string | null
  history: HistoryEntry[]
  setDraft: (patch: Partial<RequestDraft> | ((d: RequestDraft) => RequestDraft)) => void
  replaceDraft: (d: RequestDraft) => void
  send: () => Promise<void>
  cancel: () => void
  removeHistory: (id: string) => void
  clearHistory: () => void
}

let seq = 0

export const useHttpInspectStore = create<HttpInspectState>((set, get) => ({
  draft: emptyDraft(),
  response: null,
  error: null,
  loading: false,
  requestId: null,
  history: loadHistory(),

  setDraft: (patch) =>
    set((s) => ({ draft: typeof patch === 'function' ? patch(s.draft) : { ...s.draft, ...patch } })),

  replaceDraft: (d) => set({ draft: d }),

  send: async () => {
    const { draft, loading } = get()
    if (loading || !draft.url.trim()) return
    const requestId = `req-${Date.now().toString(36)}-${(seq++).toString(36)}`
    // Предыдущий ответ остаётся на экране, пока идёт новый запрос.
    set({ loading: true, error: null, requestId })
    const res = await window.netpulse.httpinspect.send(buildQuery(draft, requestId))
    // Ответ на уже отменённый/заменённый запрос не показываем.
    if (get().requestId !== requestId) return
    const entry: HistoryEntry = {
      id: requestId,
      ts: Date.now(),
      draft: redactForHistory(draft),
      ...(res.ok ? { status: res.data.status, elapsedMs: res.data.elapsedMs } : { error: res.error.message })
    }
    const cancelled = !res.ok && res.error.code === 'E_CANCELLED'
    set((s) => {
      // Повтор того же метода и адреса поднимает запрос наверх, а не плодит дубли.
      const rest = s.history.filter((e) => !(e.draft.method === draft.method && e.draft.url === draft.url))
      const history = cancelled ? s.history : [entry, ...rest].slice(0, HISTORY_LIMIT)
      if (!cancelled) saveHistory(history)
      if (res.ok) return { loading: false, requestId: null, history, response: res.data, error: null }
      // Ошибка — старый ответ убираем, чтобы его не приняли за ответ на этот запрос.
      if (!cancelled) return { loading: false, requestId: null, history, response: null, error: res.error.message }
      return { loading: false, requestId: null }
    })
  },

  cancel: () => {
    const id = get().requestId
    if (!id) return
    void window.netpulse.httpinspect.cancel(id)
    set({ loading: false, requestId: null })
  },

  removeHistory: (id) =>
    set((s) => {
      const history = s.history.filter((e) => e.id !== id)
      saveHistory(history)
      return { history }
    }),

  clearHistory: () => {
    saveHistory([])
    set({ history: [] })
  }
}))
