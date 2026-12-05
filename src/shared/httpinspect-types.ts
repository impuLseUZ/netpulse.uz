/**
 * Типы для HTTP-инспектора (мини-Postman + анализ security-заголовков).
 */
export type HttpMethod = 'GET' | 'POST' | 'PUT' | 'PATCH' | 'DELETE' | 'HEAD' | 'OPTIONS'

export interface HttpHeader {
  key: string
  value: string
}

export interface HttpRequestQuery {
  url: string
  method: HttpMethod
  headers: HttpHeader[]
  body?: string
  timeoutMs?: number
  followRedirects: boolean
  /** Идентификатор для отмены (`httpinspect.cancel`). */
  requestId?: string
  /** Не проверять TLS-сертификат (самоподписанные внутренние сервисы). */
  insecure?: boolean
}

export interface RedirectHop {
  url: string
  status: number
  location: string
  /** Длительность шага до получения заголовков, мс. */
  timeMs: number
}

export interface SecurityHeaderCheck {
  name: string
  present: boolean
  value?: string
  recommendation: string
}

export interface HttpResponseResult {
  status: number
  statusText: string
  ok: boolean
  headers: HttpHeader[]
  body: string
  bodyTruncated: boolean
  sizeBytes: number
  elapsedMs: number
  finalUrl: string
  redirectChain: RedirectHop[]
  securityHeaders: SecurityHeaderCheck[]
  /** Заполнено, если тело похоже на JSON и успешно распарсилось (для pretty-print). */
  isJson: boolean
  /** "HTTP/1.1", "HTTP/2"… */
  httpVersion: string
  /** IP:порт сервера, ответившего последним. */
  remoteAddr?: string
  /** От начала запроса до заголовков финального ответа (с редиректами), мс. */
  ttfbMs: number
}
