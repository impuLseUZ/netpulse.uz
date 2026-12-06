/** Управление офлайн-базами DB-IP: скачать, обновить, удалить; прогресс загрузки. */
import { useTranslation } from 'react-i18next'
import { Download, Loader2, RefreshCw, Trash2, X } from 'lucide-react'
import type { DatasetStatus, GeoDataset } from '@shared/iplocation-types'
import { Button, ProgressBar } from '@/components/ui'
import { useIpLocationStore } from '@/store/iplocation'

/** Примерный размер загрузки (архив), байт — для подсказки до скачивания. */
export const DOWNLOAD_SIZE: Record<GeoDataset, number> = {
  country: 4_200_000,
  city: 59_500_000,
  asn: 5_300_000
}

export function formatMB(bytes: number, unit: string): string {
  return `${(bytes / 1_000_000).toFixed(bytes < 10_000_000 ? 1 : 0)} ${unit}`
}

/** Выпуск DB-IP старше текущего месяца — есть смысл обновить. */
export function isOutdated(d: DatasetStatus): boolean {
  if (!d.buildEpoch) return false
  const built = new Date(d.buildEpoch * 1000)
  const now = new Date()
  return built.getUTCFullYear() * 12 + built.getUTCMonth() < now.getUTCFullYear() * 12 + now.getUTCMonth()
}

export function DatabaseRows(): JSX.Element {
  const { t, i18n } = useTranslation()
  const { status, progress, download, cancelDownload, remove } = useIpLocationStore()
  const busy = !!progress || !!status?.downloading
  const mb = t('iplocation.mb')
  const month = (epoch: number): string =>
    new Date(epoch * 1000).toLocaleDateString(i18n.language, { month: 'long', year: 'numeric' })

  return (
    <div className="divide-y divide-border rounded-card border border-border">
      {(status?.datasets ?? []).map((d) => {
        const active = progress?.dataset === d.id
        const pct = active && progress?.total ? Math.min(100, (progress.received / progress.total) * 100) : 0
        return (
          <div key={d.id} className="p-3 space-y-2">
            <div className="flex items-start gap-3">
              <div className="min-w-0 flex-1">
                <div className="text-sm font-medium flex items-center gap-2">
                  {t(`iplocation.db.${d.id}`)}
                  {d.installed && !active && (
                    <span className="text-[10px] px-1.5 py-0.5 rounded bg-ok/12 text-ok font-medium">{t('iplocation.db.installed')}</span>
                  )}
                  {d.installed && isOutdated(d) && !active && (
                    <span className="text-[10px] px-1.5 py-0.5 rounded bg-warn/12 text-warn font-medium">{t('iplocation.db.outdated')}</span>
                  )}
                </div>
                <p className="text-[11px] text-muted mt-0.5">{t(`iplocation.db.${d.id}Hint`)}</p>
                <p className="text-[11px] text-muted mt-0.5 tabular-nums">
                  {d.installed && d.buildEpoch
                    ? t('iplocation.db.release', { month: month(d.buildEpoch), size: formatMB(d.sizeBytes, mb) })
                    : t('iplocation.db.downloadSize', { size: formatMB(DOWNLOAD_SIZE[d.id], mb) })}
                </p>
              </div>
              <div className="flex items-center gap-1 shrink-0">
                {active ? (
                  <Button size="sm" variant="ghost" onClick={cancelDownload}>
                    <X size={13} /> {t('iplocation.db.cancel')}
                  </Button>
                ) : d.installed ? (
                  <>
                    <Button size="sm" variant="ghost" disabled={busy} onClick={() => void download([d.id])} title={t('iplocation.db.update')}>
                      <RefreshCw size={13} /> {t('iplocation.db.update')}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => void remove(d.id)}
                      aria-label={t('iplocation.db.delete')}
                      title={t('iplocation.db.delete')}
                      className="hover:text-danger"
                    >
                      <Trash2 size={13} />
                    </Button>
                  </>
                ) : (
                  <Button size="sm" variant="secondary" disabled={busy} onClick={() => void download([d.id])}>
                    <Download size={13} /> {t('iplocation.db.download')}
                  </Button>
                )}
              </div>
            </div>
            {active && (
              <div className="space-y-1">
                <ProgressBar fraction={pct / 100} />
                <div className="flex items-center gap-1.5 text-[11px] text-muted tabular-nums">
                  <Loader2 size={11} className="animate-spin" />
                  {formatMB(progress?.received ?? 0, mb)}
                  {progress?.total ? ` / ${formatMB(progress.total, mb)}` : ''}
                </div>
              </div>
            )}
          </div>
        )
      })}
    </div>
  )
}
