/**
 * Состояние HTTP-инспектора. Живёт в zustand, а не в странице: запрос и ответ
 * не теряются при переходе в другой раздел, а запрос в полёте продолжается.
 *
 * История (последние 50 запросов) хранится в localStorage уже без секретов —
 * см. `redactForHistory`: токены, пароли, cookies и Authorization не пишутся.
 */
import { create } from 'zustand'
import type { HttpResponseResult } from '@shared/httpinspect-types'
import type { CollectionsDoc, HttpEnvironment } from '@shared/httpcol-types'
import { buildQuery, emptyDraft, newId, redactForHistory, type RequestDraft } from '@/components/http/model'
import { applyEnv, envValues, usedVars } from '@/components/http/env'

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
  // ── Коллекции и окружения ──
  doc: CollectionsDoc
  docLoaded: boolean
  /** Открытый сохранённый запрос (для «Сохранить»). */
  current: { collectionId: string; requestId: string } | null
  loadDoc: () => Promise<void>
  saveDoc: (doc: CollectionsDoc) => Promise<string | null>
  openSaved: (collectionId: string, requestId: string) => void
  /** Обновить открытый сохранённый запрос либо сохранить как новый. */
  saveRequest: (target?: { collectionId: string; name: string }) => Promise<string | null>
  setActiveEnv: (id: string | undefined) => Promise<void>
}

export const activeEnv = (doc: CollectionsDoc): HttpEnvironment | undefined =>
  doc.environments.find((e) => e.id === doc.activeEnvironment)

/** Переменные запроса, которых нет в активном окружении. */
export function missingVars(draft: RequestDraft, doc: CollectionsDoc): string[] {
  const vars = envValues(activeEnv(doc))
  return usedVars(draft).filter((v) => !(v in vars))
}

let seq = 0

export const useHttpInspectStore = create<HttpInspectState>((set, get) => ({
  draft: emptyDraft(),
  response: null,
  error: null,
  loading: false,
  requestId: null,
  history: loadHistory(),

  doc: { collections: [], environments: [] },
  docLoaded: false,
  current: null,

  setDraft: (patch) =>
    set((s) => ({ draft: typeof patch === 'function' ? patch(s.draft) : { ...s.draft, ...patch } })),

  replaceDraft: (d) => set({ draft: d, current: null }),

  send: async () => {
    const { draft, loading } = get()
    if (loading || !draft.url.trim()) return
    const missing = missingVars(draft, get().doc)
    if (missing.length) {
      set({ error: `Не заданы переменные окружения: ${missing.map((m) => `{{${m}}}`).join(', ')}` })
      return
    }
    const resolved = applyEnv(draft, envValues(activeEnv(get().doc)))
    const requestId = `req-${Date.now().toString(36)}-${(seq++).toString(36)}`
    // Предыдущий ответ остаётся на экране, пока идёт новый запрос.
    set({ loading: true, error: null, requestId })
    const res = await window.netpulse.httpinspect.send(buildQuery(resolved, requestId))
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
  },

  loadDoc: async () => {
    const res = await window.netpulse.httpinspect.loadCollections()
    if (res.ok) set({ doc: res.data, docLoaded: true })
  },

  saveDoc: async (doc) => {
    const res = await window.netpulse.httpinspect.saveCollections(doc)
    if (!res.ok) return res.error.message
    // Открытый запрос удалили — отвязываемся от него.
    const cur = get().current
    const still = cur && doc.collections.some((c) => c.id === cur.collectionId && c.requests.some((r) => r.id === cur.requestId))
    set({ doc: res.data, current: still ? cur : null })
    return null
  },

  openSaved: (collectionId, requestId) => {
    const r = get().doc.collections.find((c) => c.id === collectionId)?.requests.find((x) => x.id === requestId)
    if (!r) return
    set({ draft: { ...emptyDraft(), ...structuredClone(r.draft) }, current: { collectionId, requestId }, error: null })
  },

  saveRequest: async (target) => {
    const { doc, draft, current } = get()
    const copy = structuredClone(draft)
    let next: CollectionsDoc
    let cur = current
    if (!target && current) {
      next = {
        ...doc,
        collections: doc.collections.map((c) =>
          c.id !== current.collectionId ? c : { ...c, requests: c.requests.map((r) => (r.id === current.requestId ? { ...r, draft: copy } : r)) }
        )
      }
    } else if (target) {
      const id = newId()
      next = {
        ...doc,
        collections: doc.collections.map((c) =>
          c.id !== target.collectionId ? c : { ...c, requests: [...c.requests, { id, name: target.name.trim(), draft: copy }] }
        )
      }
      cur = { collectionId: target.collectionId, requestId: id }
    } else return 'no target'
    const err = await get().saveDoc(next)
    if (!err) set({ current: cur })
    return err
  },

  setActiveEnv: async (id) => {
    await get().saveDoc({ ...get().doc, activeEnvironment: id })
  }
}))
