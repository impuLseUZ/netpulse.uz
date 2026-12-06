/** Пара кнопок «CSV / JSON» для экспорта результатов раздела. */
import { useTranslation } from 'react-i18next'
import { Download, FileJson } from 'lucide-react'
import { Button } from '@/components/ui'
import { download, toCsv, ts } from '@/lib/export'

type Cell = string | number | boolean | undefined | null

export function ExportButtons({
  name,
  header,
  rows,
  json
}: {
  /** Основа имени файла: `netpulse-<name>-<время>.csv`. */
  name: string
  header: string[]
  rows: () => Cell[][]
  json: () => unknown
}): JSX.Element {
  const { t } = useTranslation()
  const base = `netpulse-${name}-${ts()}`
  return (
    <span className="inline-flex items-center gap-1">
      <Button size="sm" variant="ghost" title={t('common.exportCsv')} onClick={() => void download(`${base}.csv`, toCsv(header, rows()), 'text/csv')}>
        <Download size={13} /> CSV
      </Button>
      <Button size="sm" variant="ghost" title={t('common.exportJson')} onClick={() => void download(`${base}.json`, JSON.stringify(json(), null, 2), 'application/json')}>
        <FileJson size={13} /> JSON
      </Button>
    </span>
  )
}
