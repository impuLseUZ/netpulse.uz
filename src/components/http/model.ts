/**
 * Модель запроса HTTP-инспектора: черновик (то, что редактирует пользователь) →
 * `HttpRequestQuery` для бэкенда. Параметры URL синхронизируются с адресной
 * строкой в обе стороны; Content-Type и Authorization подставляются сами, если
 * пользователь не задал их явно в заголовках.
 */
import type { HttpHeader, HttpMethod, HttpRequestQuery } from '@shared/httpinspect-types'

export const METHODS: HttpMethod[] = ['GET', 'POST', 'PUT', 'PATCH', 'DELETE', 'HEAD', 'OPTIONS']

export interface KV {
  id: string
  key: string
  value: string
  enabled: boolean
}

export type BodyMode = 'none' | 'json' | 'form' | 'text'
export type AuthMode = 'none' | 'bearer' | 'basic'

export interface RequestDraft {
  method: HttpMethod
  url: string
  headers: KV[]
  bodyMode: BodyMode
  bodyText: string
  form: KV[]
  auth: { mode: AuthMode; token: string; username: string; password: string }
  timeoutMs: number
  followRedirects: boolean
  insecure: boolean
}

let seq = 0
export const newId = (): string => `kv${Date.now().toString(36)}${(seq++).toString(36)}`
export const kv = (key = '', value = '', enabled = true): KV => ({ id: newId(), key, value, enabled })

export function emptyDraft(): RequestDraft {
  return {
    method: 'GET',
    url: '',
    headers: [],
    bodyMode: 'none',
    bodyText: '',
    form: [],
    auth: { mode: 'none', token: '', username: '', password: '' },
    timeoutMs: 15000,
    followRedirects: true,
    insecure: false
  }
}

/** Цвет метода — как привыкли по API-клиентам: GET зелёный, DELETE красный… */
export const METHOD_COLOR: Record<HttpMethod, string> = {
  GET: 'text-emerald-500',
  POST: 'text-amber-500',
  PUT: 'text-sky-500',
  PATCH: 'text-violet-500',
  DELETE: 'text-rose-500',
  HEAD: 'text-muted',
  OPTIONS: 'text-muted'
}

const safeDecode = (s: string): string => {
  try {
    return decodeURIComponent(s.replace(/\+/g, ' '))
  } catch {
    return s
  }
}

/** Query-параметры из адресной строки (без полноценного парсинга URL: адрес может быть неполным). */
export function parseQuery(url: string): KV[] {
  const q = url.split('#')[0].split('?').slice(1).join('?')
  if (!q) return []
  return q
    .split('&')
    .filter(Boolean)
    .map((pair) => {
      const i = pair.indexOf('=')
      return kv(safeDecode(i < 0 ? pair : pair.slice(0, i)), i < 0 ? '' : safeDecode(pair.slice(i + 1)))
    })
}

/** Подставить параметры обратно в адресную строку, сохранив путь и #фрагмент. */
export function withQuery(url: string, params: KV[]): string {
  const [beforeHash, ...hash] = url.split('#')
  const base = beforeHash.split('?')[0]
  const query = params
    .filter((p) => p.key.trim())
    .map((p) => encodeURIComponent(p.key) + (p.value !== '' ? '=' + encodeURIComponent(p.value) : ''))
    .join('&')
  return base + (query ? '?' + query : '') + (hash.length ? '#' + hash.join('#') : '')
}

const hasHeader = (headers: HttpHeader[], name: string): boolean =>
  headers.some((h) => h.key.trim().toLowerCase() === name.toLowerCase())

export function encodeForm(form: KV[]): string {
  return form
    .filter((f) => f.enabled && f.key.trim())
    .map((f) => encodeURIComponent(f.key) + '=' + encodeURIComponent(f.value))
    .join('&')
}

const base64 = (s: string): string => btoa(String.fromCharCode(...new TextEncoder().encode(s)))

/** Итоговые заголовки и тело — то, что реально уйдёт на сервер. */
export function resolveRequest(d: RequestDraft): { headers: HttpHeader[]; body?: string } {
  const headers: HttpHeader[] = d.headers.filter((h) => h.enabled && h.key.trim()).map((h) => ({ key: h.key.trim(), value: h.value }))
  if (d.auth.mode === 'bearer' && d.auth.token && !hasHeader(headers, 'authorization')) {
    headers.push({ key: 'Authorization', value: `Bearer ${d.auth.token}` })
  }
  if (d.auth.mode === 'basic' && (d.auth.username || d.auth.password) && !hasHeader(headers, 'authorization')) {
    headers.push({ key: 'Authorization', value: `Basic ${base64(`${d.auth.username}:${d.auth.password}`)}` })
  }
  const bodyAllowed = d.method !== 'GET' && d.method !== 'HEAD'
  if (!bodyAllowed || d.bodyMode === 'none') return { headers }
  const contentType = { json: 'application/json', form: 'application/x-www-form-urlencoded', text: 'text/plain; charset=utf-8' }[d.bodyMode]
  if (!hasHeader(headers, 'content-type')) headers.push({ key: 'Content-Type', value: contentType })
  return { headers, body: d.bodyMode === 'form' ? encodeForm(d.form) : d.bodyText }
}

export function buildQuery(d: RequestDraft, requestId: string): HttpRequestQuery {
  const { headers, body } = resolveRequest(d)
  return {
    url: d.url.trim(),
    method: d.method,
    headers,
    body,
    timeoutMs: d.timeoutMs,
    followRedirects: d.followRedirects,
    insecure: d.insecure,
    requestId
  }
}

/** Заголовки, значения которых не сохраняются в истории. */
const SECRET_HEADER = /^(authorization|proxy-authorization|cookie|x-api-key|api-key|x-auth-token)$|token|secret|passw|session/i

/** Копия черновика для истории: без токенов, паролей и cookies. */
export function redactForHistory(d: RequestDraft): RequestDraft {
  return {
    ...d,
    headers: d.headers.map((h) => (SECRET_HEADER.test(h.key) ? { ...h, value: '' } : h)),
    auth: { mode: d.auth.mode, token: '', username: d.auth.username, password: '' }
  }
}

export function isJsonText(text: string): boolean {
  const t = text.trim()
  if (!t || !/^[[{"\d-]|^(true|false|null)$/.test(t)) return false
  try {
    JSON.parse(t)
    return true
  } catch {
    return false
  }
}
