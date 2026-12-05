/**
 * SshHostKeyPrompt — подтверждение ключа SSH-сервера (TOFU).
 *
 * Первое подключение: показываем отпечаток ключа, пользователь сверяет его
 * с тем, что сообщил администратор сервера, и решает, доверять ли.
 * Ключ изменился: красное предупреждение о возможной подмене сервера и оба
 * отпечатка; по умолчанию — отказ, замена ключа только явной кнопкой.
 * Закрытие окна — то же, что «Отмена».
 */
import { KeyRound, ShieldAlert } from 'lucide-react'
import { useTranslation } from 'react-i18next'
import { Modal, Button, Banner, CopyButton } from '@/components/ui'
import type { SshHostKeyEvent } from '@shared/ssh-types'

interface Props {
  request: SshHostKeyEvent
  onDecide: (trust: boolean) => void
}

function Fingerprint({ label, value, strike }: { label: string; value: string; strike?: boolean }): JSX.Element {
  return (
    <div>
      <div className="text-xs text-muted font-medium mb-1">{label}</div>
      <div className="flex items-start gap-2 rounded-control border border-border bg-surface-2 px-2.5 py-2">
        <span className={`font-mono text-xs break-all flex-1 text-fg ${strike ? 'line-through opacity-60' : ''}`}>
          {value}
        </span>
        <CopyButton value={value} />
      </div>
    </div>
  )
}

export function SshHostKeyPrompt({ request, onDecide }: Props): JSX.Element {
  const { t } = useTranslation()
  const changed = Boolean(request.previousFingerprint)

  return (
    <Modal open onClose={() => onDecide(false)} widthClassName="max-w-md">
      <div className="flex items-center gap-2 -mt-1 mb-1">
        {changed ? <ShieldAlert size={16} className="text-danger" /> : <KeyRound size={16} className="text-accent" />}
        <span className="font-semibold text-fg text-sm">
          {changed ? t('ssh.hostKeyChangedTitle') : t('ssh.hostKeyTitle')}
        </span>
      </div>
      <p className="text-xs text-muted mb-4 font-mono">
        {request.host}:{request.port} · {request.algorithm}
      </p>

      <div className="space-y-3">
        {changed ? (
          <>
            <Banner tone="danger" icon={ShieldAlert}>
              {t('ssh.hostKeyChangedWarning')}
            </Banner>
            <Fingerprint label={t('ssh.hostKeyPrevious')} value={request.previousFingerprint ?? ''} strike />
            <Fingerprint label={t('ssh.hostKeyCurrent')} value={request.fingerprint} />
          </>
        ) : (
          <>
            <p className="text-sm text-fg leading-relaxed">{t('ssh.hostKeyFirstTime')}</p>
            <Fingerprint label={t('ssh.hostKeyFingerprint')} value={request.fingerprint} />
          </>
        )}
      </div>

      <div className="flex justify-end gap-2 mt-5 -mb-1">
        {/* eslint-disable-next-line jsx-a11y/no-autofocus */}
        <Button variant={changed ? 'primary' : 'secondary'} autoFocus={changed} onClick={() => onDecide(false)}>
          {t('ssh.cancel')}
        </Button>
        <Button variant={changed ? 'danger' : 'primary'} onClick={() => onDecide(true)}>
          {changed ? t('ssh.hostKeyReplace') : t('ssh.hostKeyTrust')}
        </Button>
      </div>
    </Modal>
  )
}
