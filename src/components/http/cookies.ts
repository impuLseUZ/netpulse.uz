/** Разбор заголовков Set-Cookie ответа (только для показа — ничего не сохраняется). */
import type { HttpHeader } from '@shared/httpinspect-types'

export interface ParsedCookie {
  name: string
  value: string
  domain?: string
  path?: string
  expires?: string
  maxAge?: string
  secure: boolean
  httpOnly: boolean
  sameSite?: string
}

export function parseSetCookie(raw: string): ParsedCookie {
  const [pair, ...attrs] = raw.split(';')
  const eq = pair.indexOf('=')
  const c: ParsedCookie = {
    name: (eq < 0 ? pair : pair.slice(0, eq)).trim(),
    value: eq < 0 ? '' : pair.slice(eq + 1).trim(),
    secure: false,
    httpOnly: false
  }
  for (const a of attrs) {
    const i = a.indexOf('=')
    const k = (i < 0 ? a : a.slice(0, i)).trim().toLowerCase()
    const v = i < 0 ? '' : a.slice(i + 1).trim()
    if (k === 'domain') c.domain = v
    else if (k === 'path') c.path = v
    else if (k === 'expires') c.expires = v
    else if (k === 'max-age') c.maxAge = v
    else if (k === 'secure') c.secure = true
    else if (k === 'httponly') c.httpOnly = true
    else if (k === 'samesite') c.sameSite = v
  }
  return c
}

export const responseCookies = (headers: HttpHeader[]): ParsedCookie[] =>
  headers.filter((h) => h.key.toLowerCase() === 'set-cookie').map((h) => parseSetCookie(h.value))
