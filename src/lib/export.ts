/**
 * Экспорт результатов в CSV/JSON.
 * В приложении — системный диалог «Сохранить как» (бэкенд `app_save_file`, CSV с BOM
 * для Excel); без моста (превью в браузере) — обычная загрузка через blob-ссылку.
 */
import type { ScanHost } from '@shared/scanner-types'

export async function download(filename: string, content: string, mime = 'text/plain'): Promise<void> {
  const api = window.netpulse?.app
  if (api?.saveFile) {
    const res = await api.saveFile(filename, content)
    if (!res.ok) window.alert(res.error.message)
    return
  }
  const blob = new Blob([content], { type: mime })
  const url = URL.createObjectURL(blob)
  const a = document.createElement('a')
  a.href = url
  a.download = filename
  a.click()
  URL.revokeObjectURL(url)
}

type Cell = string | number | boolean | undefined | null

/** CSV: экранирование кавычек, запятых и переводов строк. */
export function toCsv(header: string[], rows: Cell[][]): string {
  const esc = (v: Cell): string => {
    const s = v === undefined || v === null ? '' : String(v)
    return /[",\r\n]/.test(s) ? `"${s.replace(/"/g, '""')}"` : s
  }
  return [header.map(esc).join(','), ...rows.map((r) => r.map(esc).join(','))].join('\n')
}

/** Безопасный кусок имени файла из пользовательского ввода (хост, домен). */
export const fileSafe = (s: string): string => s.trim().replace(/[^\w.-]+/g, '_').slice(0, 60) || 'result'

export function ts(): string {
  return new Date().toISOString().slice(0, 19).replace(/[:T]/g, '-')
}

export function exportJson(hosts: ScanHost[]): void {
  void download(`netpulse-scan-${ts()}.json`, JSON.stringify(hosts, null, 2), 'application/json')
}

export function exportCsv(hosts: ScanHost[]): void {
  const rows = hosts.map((h) => [h.ip, h.alive ? 'online' : 'offline', h.hostname, h.mac, h.vendor, h.timeMs])
  void download(`netpulse-scan-${ts()}.csv`, toCsv(['IP', 'Status', 'Hostname', 'MAC', 'Vendor', 'Time(ms)'], rows), 'text/csv')
}
