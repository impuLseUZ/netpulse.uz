/**
 * IP-локация: состояние баз, результаты поиска и RDAP-ответы. В zustand —
 * чтобы результаты и идущая загрузка базы переживали переход в другой раздел.
 */
import { create } from 'zustand'
import type {
  DownloadProgress,
  GeoDataset,
  IpLocationStatus,
  LookupItem,
  RdapInfo
} from '@shared/iplocation-types'

type RdapEntry = { loading: boolean; data?: RdapInfo; error?: string }

interface IpLocationStore {
  status: IpLocationStatus | null
  progress: DownloadProgress | null
  downloadError: string | null
  input: string
  items: LookupItem[]
  /** Выбранный адрес — ключ `${индекс}:${ip}`. */
  selected: string | null
  loading: boolean
  error: string | null
  rdap: Record<string, RdapEntry>
  refreshStatus: () => Promise<void>
  download: (d: GeoDataset[]) => Promise<void>
  cancelDownload: () => void
  remove: (d: GeoDataset) => Promise<void>
  setInput: (v: string) => void
  lookup: (raw?: string) => Promise<void>
  select: (key: string) => void
  loadRdap: (ip: string) => Promise<void>
}

/** Разделители между адресами в поле ввода: пробелы, запятые, точки с запятой, переводы строк. */
export const splitTargets = (raw: string): string[] =>
  raw
    .split(/[\s,;]+/)
    .map((s) => s.trim())
    .filter(Boolean)

let unsubscribe: (() => void) | null = null

export const useIpLocationStore = create<IpLocationStore>((set, get) => ({
  status: null,
  progress: null,
  downloadError: null,
  input: '',
  items: [],
  selected: null,
  loading: false,
  error: null,
  rdap: {},

  refreshStatus: async () => {
    const res = await window.netpulse.iplocation.status()
    if (res.ok) set({ status: res.data })
  },

  download: async (datasets) => {
    if (!unsubscribe) unsubscribe = window.netpulse.iplocation.onProgress((p) => set({ progress: p }))
    set({ downloadError: null })
    for (const d of datasets) {
      set({ progress: { dataset: d, received: 0 } })
      await get().refreshStatus()
      const res = await window.netpulse.iplocation.download(d)
      if (!res.ok) {
        set({ progress: null, downloadError: res.error.code === 'E_CANCELLED' ? null : res.error.message })
        await get().refreshStatus()
        return
      }
    }
    set({ progress: null })
    await get().refreshStatus()
    // Уже найденные адреса — перепроверить с новыми данными.
    if (get().items.length) await get().lookup()
  },

  cancelDownload: () => {
    void window.netpulse.iplocation.cancelDownload()
  },

  remove: async (d) => {
    const res = await window.netpulse.iplocation.delete(d)
    if (!res.ok) set({ downloadError: res.error.message })
    await get().refreshStatus()
  },

  setInput: (v) => set({ input: v }),

  lookup: async (raw) => {
    const text = raw ?? get().input
    const targets = splitTargets(text)
    if (!targets.length || get().loading) return
    if (raw !== undefined) set({ input: raw })
    set({ loading: true, error: null })
    // Для одного запроса PTR полезен; для длинного списка — заметно замедляет.
    const res = await window.netpulse.iplocation.lookup({ targets, ptr: targets.length <= 16 })
    if (!res.ok) {
      set({ loading: false, error: res.error.message })
      return
    }
    const first = res.data.findIndex((it) => it.ips.length)
    set({
      loading: false,
      items: res.data,
      selected: first >= 0 ? `${first}:${res.data[first].ips[0].ip}` : null
    })
  },

  select: (key) => set({ selected: key }),

  loadRdap: async (ip) => {
    if (get().rdap[ip]?.loading || get().rdap[ip]?.data) return
    set((s) => ({ rdap: { ...s.rdap, [ip]: { loading: true } } }))
    const res = await window.netpulse.iplocation.rdap(ip)
    set((s) => ({
      rdap: { ...s.rdap, [ip]: res.ok ? { loading: false, data: res.data } : { loading: false, error: res.error.message } }
    }))
  }
}))
