/**
 * Мониторинг: список целей и их живое состояние. Подписка на `monitor:update`
 * глобальная (проверки идут в бэкенде и при закрытом разделе) — так счётчик
 * упавших в меню и данные на странице всегда актуальны.
 */
import { create } from 'zustand'
import type { MonitorTarget, MonitorView } from '@shared/monitor-types'

interface MonitorStore {
  monitors: MonitorView[]
  notify: boolean
  loaded: boolean
  error: string | null
  init: () => Promise<void>
  save: (t: MonitorTarget) => Promise<string | null>
  remove: (id: string) => Promise<void>
  setEnabled: (id: string, enabled: boolean) => Promise<void>
  checkNow: (id: string) => Promise<void>
  setNotify: (v: boolean) => Promise<void>
}

let subscribed = false

const upsert = (list: MonitorView[], v: MonitorView): MonitorView[] => {
  const i = list.findIndex((m) => m.target.id === v.target.id)
  if (i < 0) return [...list, v]
  const next = list.slice()
  next[i] = v
  return next
}

export const useMonitorStore = create<MonitorStore>((set, get) => ({
  monitors: [],
  notify: true,
  loaded: false,
  error: null,

  init: async () => {
    if (!subscribed) {
      subscribed = true
      window.netpulse.monitor.onUpdate((v) => {
        // Обновление пришло для удалённой цели (гонка с delete) — не воскрешаем.
        if (get().loaded && !get().monitors.some((m) => m.target.id === v.target.id)) return
        set((s) => ({ monitors: upsert(s.monitors, v) }))
      })
    }
    const res = await window.netpulse.monitor.list()
    if (res.ok) set({ monitors: res.data.monitors, notify: res.data.notify, loaded: true, error: null })
    else set({ error: res.error.message, loaded: true })
  },

  save: async (t) => {
    const res = await window.netpulse.monitor.save(t)
    if (!res.ok) return res.error.message
    set((s) => ({ monitors: upsert(s.monitors, res.data) }))
    return null
  },

  remove: async (id) => {
    const res = await window.netpulse.monitor.delete(id)
    if (res.ok) set((s) => ({ monitors: s.monitors.filter((m) => m.target.id !== id) }))
  },

  setEnabled: async (id, enabled) => {
    const res = await window.netpulse.monitor.setEnabled(id, enabled)
    if (res.ok) set((s) => ({ monitors: upsert(s.monitors, res.data) }))
  },

  checkNow: async (id) => {
    const res = await window.netpulse.monitor.checkNow(id)
    if (res.ok) set((s) => ({ monitors: upsert(s.monitors, res.data) }))
  },

  setNotify: async (v) => {
    const res = await window.netpulse.monitor.setNotify(v)
    if (res.ok) set({ notify: res.data })
  }
}))

/** Доля удачных проверок в истории, % (null — проверок ещё не было). */
export function uptimePercent(v: MonitorView): number | null {
  const h = v.live.history
  if (!h.length) return null
  return (h.filter((s) => s.ok).length / h.length) * 100
}

export function avgLatency(v: MonitorView): number | null {
  const ms = v.live.history.filter((s) => s.ok && s.ms !== undefined).map((s) => s.ms as number)
  return ms.length ? ms.reduce((a, b) => a + b, 0) / ms.length : null
}
