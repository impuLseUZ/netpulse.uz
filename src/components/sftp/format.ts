import type { TFunction } from 'i18next'

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB']

export function formatSize(bytes: number): string {
  if (!bytes) return '0 B'
  const i = Math.min(UNITS.length - 1, Math.floor(Math.log(bytes) / Math.log(1024)))
  return (bytes / 1024 ** i).toFixed(i === 0 ? 0 : 1) + ' ' + UNITS[i]
}

export function formatSpeed(bps: number, t: TFunction): string {
  return bps > 0 ? t('sftp.perSecond', { size: formatSize(bps) }) : '—'
}

export function formatEta(sec: number, t: TFunction): string {
  if (sec < 0 || !Number.isFinite(sec)) return ''
  if (sec < 60) return t('sftp.etaSec', { s: Math.max(1, Math.round(sec)) })
  const m = Math.floor(sec / 60)
  if (m < 60) return t('sftp.etaMin', { m, s: Math.round(sec % 60) })
  return t('sftp.etaHour', { h: Math.floor(m / 60), m: m % 60 })
}

export function formatDate(ms: number): string {
  if (!ms) return '—'
  return new Date(ms).toLocaleString(undefined, {
    day: '2-digit',
    month: '2-digit',
    year: 'numeric',
    hour: '2-digit',
    minute: '2-digit'
  })
}
