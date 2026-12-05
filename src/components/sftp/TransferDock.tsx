/**
 * Док передач внизу менеджера: свёрнутая полоса с общим прогрессом, скоростью
 * и очередью; развёрнутый — список файлов. «Отменить всё» снимает очередь и
 * прерывает активные передачи; «Очистить» убирает завершённые.
 */
import { useState } from 'react'
import type { TFunction } from 'i18next'
import { Upload, Download, X, ChevronUp, ChevronDown, CheckCircle2, XCircle, Loader, Ban } from 'lucide-react'
import { ProgressBar } from '@/components/ui'
import type { SftpProgressEvent } from '@shared/ssh-types'
import { formatEta, formatSize, formatSpeed } from './format'

export interface TransferItem extends SftpProgressEvent {
  startedAt: number
}

interface Props {
  transfers: TransferItem[]
  /** Файлов ждёт в очереди (ещё не начаты). */
  queued: number
  t: TFunction
  onCancel: (transferId: string) => void
  onCancelAll: () => void
  onDismiss: (transferId: string) => void
  onClearFinished: () => void
}

export function TransferDock({ transfers, queued, t, onCancel, onCancelAll, onDismiss, onClearFinished }: Props): JSX.Element | null {
  const [expanded, setExpanded] = useState(false)
  if (transfers.length === 0 && queued === 0) return null

  const items = [...transfers].sort((a, b) => b.startedAt - a.startedAt)
  const active = items.filter((i) => i.status === 'active')
  const done = items.filter((i) => i.status === 'done').length
  const failed = items.filter((i) => i.status === 'error').length
  const finished = items.length - active.length
  const busy = active.length > 0 || queued > 0

  // Общий прогресс текущей пачки: завершённые считаются целиком.
  const total = items.reduce((s, i) => s + (i.status === 'cancelled' ? 0 : i.total), 0)
  const moved = items.reduce((s, i) => s + (i.status === 'done' ? i.total : i.status === 'active' ? i.transferred : 0), 0)
  const fraction = total > 0 ? moved / total : busy ? 0 : 1
  const speed = active.reduce((s, i) => s + i.bytesPerSecond, 0)
  const eta = speed > 0 ? (total - moved) / speed : -1

  const headline = busy
    ? t('sftp.dockActive', { active: active.length, queued })
    : failed > 0
      ? t('sftp.dockDoneWithErrors', { done, failed })
      : t('sftp.dockDone', { done })

  return (
    <div className="shrink-0 border-t border-border bg-surface">
      <div className="flex items-center gap-3 px-3 h-10">
        {busy ? (
          <Loader size={14} className="text-accent animate-spin shrink-0" />
        ) : failed > 0 ? (
          <XCircle size={14} className="text-danger shrink-0" />
        ) : (
          <CheckCircle2 size={14} className="text-ok shrink-0" />
        )}
        <span className="text-xs font-medium text-fg whitespace-nowrap">{headline}</span>
        <div className="flex-1 min-w-[80px] max-w-md">
          <ProgressBar fraction={fraction} tone={failed > 0 && !busy ? 'danger' : busy ? 'accent' : 'ok'} />
        </div>
        <span className="text-[11px] text-muted font-mono tabular-nums whitespace-nowrap">
          {Math.round(fraction * 100)}%{busy && speed > 0 ? ` · ${formatSpeed(speed, t)}` : ''}
          {busy && eta > 0 ? ` · ${formatEta(eta, t)}` : ''}
        </span>
        <span className="flex-1" />
        {busy && (
          <button type="button" onClick={onCancelAll} className="flex items-center gap-1 text-[11px] text-muted hover:text-danger transition-colors">
            <Ban size={12} />
            {t('sftp.cancelAll')}
          </button>
        )}
        {finished > 0 && (
          <button type="button" onClick={onClearFinished} className="text-[11px] text-muted hover:text-fg transition-colors">
            {t('sftp.clearFinished')}
          </button>
        )}
        <button
          type="button"
          onClick={() => setExpanded((v) => !v)}
          className="p-1 rounded-control text-muted hover:text-fg hover:bg-surface-2"
          aria-label={expanded ? t('sftp.collapse') : t('sftp.expand')}
          aria-expanded={expanded}
        >
          {expanded ? <ChevronDown size={14} /> : <ChevronUp size={14} />}
        </button>
      </div>

      {expanded && (
        <div className="max-h-48 overflow-y-auto border-t border-border/60">
          {items.map((it) => {
            const pct = it.total > 0 ? Math.min(100, Math.round((it.transferred / it.total) * 100)) : 0
            const isActive = it.status === 'active'
            return (
              <div key={it.transferId} className="grid grid-cols-[16px_minmax(0,1fr)_140px_150px_20px] items-center gap-3 px-3 h-9 border-b border-border/30 last:border-0">
                {it.direction === 'upload' ? <Upload size={13} className="text-accent" /> : <Download size={13} className="text-ok" />}
                <span className="text-xs text-fg truncate" title={it.filename}>
                  {it.filename}
                </span>
                <ProgressBar
                  fraction={it.status === 'done' ? 1 : pct / 100}
                  tone={it.status === 'done' ? 'ok' : it.status === 'active' ? 'accent' : 'danger'}
                />
                <span className={`text-[11px] font-mono tabular-nums truncate ${it.status === 'error' ? 'text-danger' : 'text-muted'}`} title={it.error}>
                  {it.status === 'done'
                    ? formatSize(it.total)
                    : it.status === 'error'
                      ? it.error ?? t('sftp.failed')
                      : it.status === 'cancelled'
                        ? t('sftp.cancelled')
                        : `${pct}% · ${formatSpeed(it.bytesPerSecond, t)}`}
                </span>
                <button
                  type="button"
                  onClick={() => (isActive ? onCancel(it.transferId) : onDismiss(it.transferId))}
                  className="text-muted hover:text-danger transition-colors"
                  title={isActive ? t('sftp.cancel') : t('sftp.dismiss')}
                  aria-label={isActive ? t('sftp.cancel') : t('sftp.dismiss')}
                >
                  <X size={13} />
                </button>
              </div>
            )
          })}
        </div>
      )}
    </div>
  )
}
