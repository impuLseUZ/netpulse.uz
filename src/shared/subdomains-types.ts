/**
 * Типы для поиска поддоменов (Certificate Transparency + DNS-перебор).
 */

/** DNS-сервер для проверки имён: системный или публичный по TCP. */
export type SubdomainResolver = 'system' | 'cloudflare' | 'google'

export interface SubdomainQuery {
  sessionId: string
  domain: string
  useCrtSh: boolean
  useBruteforce: boolean
  concurrency?: number
  timeoutMs?: number
  /** Дополнительные метки для DNS-перебора — конкретные известные поддомены. */
  extraWords?: string[]
  resolver?: SubdomainResolver
}

export type SubdomainSource = 'crtsh' | 'dns'

/**
 * active — есть A/AAAA; noAddress — DNS ответил, что адресов нет (имя есть только
 * в старых сертификатах); unchecked — DNS так и не ответил.
 */
export type SubdomainStatus = 'active' | 'noAddress' | 'unchecked'

export interface SubdomainHost {
  sessionId: string
  subdomain: string
  ips: string[]
  source: SubdomainSource
  status: SubdomainStatus
}

export interface SubdomainProgress {
  sessionId: string
  /** retry — повторная проверка имён, на которые DNS не ответил. */
  phase: 'crtsh' | 'dns' | 'retry' | 'done'
  scanned: number
  total: number
  found: number
  done: boolean
  /** Заполнено, если источник (например crt.sh) не ответил — не значит «0 поддоменов». */
  error?: string
  /** Номер раунда повторной проверки (1..) для phase = retry. */
  round?: number
  /** Итог: сколько имён словаря так и не удалось проверить. */
  unchecked?: number
  /** Адреса wildcard-записи `*.domain`, если она есть. */
  wildcardIps?: string[]
  /** Сколько имён словаря скрыто как совпадения с wildcard. */
  wildcardHidden?: number
  /** Итог: домен, который реально искали (после разбора ввода вроде https://x.com/). */
  target?: string
}
