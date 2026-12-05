/**
 * Импорт и экспорт cURL.
 *
 * Разбор понимает одинарные/двойные кавычки, экранирование и перенос строки
 * обратным слэшем (bash), `^` (cmd.exe) и обратной кавычкой (PowerShell), а также
 * популярные флаги: -X, -H, -d/--data*, --json, -u, -b, -A, -e, -k, -L, -I, -G,
 * -m, --url. Неизвестные флаги пропускаются.
 */
import type { HttpMethod } from '@shared/httpinspect-types'
import { emptyDraft, isJsonText, kv, METHODS, parseQuery, resolveRequest, withQuery, type RequestDraft } from './model'

export function tokenizeShell(input: string): string[] {
  // Склеиваем переносы строк: «\⏎» (bash), «^⏎» (cmd), «`⏎» (PowerShell).
  const src = input.replace(/[\\^`]\r?\n/g, ' ')
  const out: string[] = []
  let cur = ''
  let has = false
  let quote: '"' | "'" | null = null
  for (let i = 0; i < src.length; i++) {
    const c = src[i]
    if (quote === "'") {
      if (c === "'") quote = null
      else cur += c
      continue
    }
    if (quote === '"') {
      if (c === '"') quote = null
      else if (c === '\\' && i + 1 < src.length && '"\\$`'.includes(src[i + 1])) cur += src[++i]
      else cur += c
      continue
    }
    if (c === "'" || c === '"') {
      quote = c
      has = true
    } else if (c === '\\' && i + 1 < src.length) {
      cur += src[++i]
      has = true
    } else if (/\s/.test(c)) {
      if (has) out.push(cur)
      cur = ''
      has = false
    } else {
      cur += c
      has = true
    }
  }
  if (has) out.push(cur)
  return out
}

export const looksLikeCurl = (text: string): boolean => /^\s*curl(\.exe)?\s/i.test(text)

/** Команда curl → черновик запроса. Бросает ошибку, если это не curl или нет URL. */
export function parseCurl(input: string): RequestDraft {
  const args = tokenizeShell(input.trim())
  if (!args.length || !/^curl(\.exe)?$/i.test(args[0])) throw new Error('not a curl command')
  const d = emptyDraft()
  let method: string | null = null
  let url = ''
  const data: string[] = []
  let json = false
  let getMode = false

  const takeValue = (i: number, a: string, long: string): [string, number] => {
    // --flag=value, -Hvalue или следующий аргумент.
    if (a.startsWith(long + '=')) return [a.slice(long.length + 1), i]
    if (!a.startsWith('--') && a.length > 2) return [a.slice(2), i]
    return [args[i + 1] ?? '', i + 1]
  }

  for (let i = 1; i < args.length; i++) {
    const a = args[i]
    const is = (short: string | null, ...longs: string[]): string | null => {
      if (short && (a === short || (a.startsWith(short) && !a.startsWith('--') && a.length > 2))) return short
      return longs.find((l) => a === l || a.startsWith(l + '=')) ?? null
    }
    let flag: string | null
    if ((flag = is('-X', '--request'))) [method, i] = takeValue(i, a, flag)
    else if ((flag = is('-H', '--header'))) {
      let h: string
      ;[h, i] = takeValue(i, a, flag)
      const c = h.indexOf(':')
      if (c > 0) d.headers.push(kv(h.slice(0, c).trim(), h.slice(c + 1).trim()))
    } else if ((flag = is('-d', '--data', '--data-raw', '--data-binary', '--data-ascii', '--data-urlencode'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      data.push(v)
    } else if ((flag = is(null, '--json'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      data.push(v)
      json = true
    } else if ((flag = is('-u', '--user'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      const c = v.indexOf(':')
      d.auth = { mode: 'basic', token: '', username: c < 0 ? v : v.slice(0, c), password: c < 0 ? '' : v.slice(c + 1) }
    } else if ((flag = is('-A', '--user-agent'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      d.headers.push(kv('User-Agent', v))
    } else if ((flag = is('-b', '--cookie'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      d.headers.push(kv('Cookie', v))
    } else if ((flag = is('-e', '--referer'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      d.headers.push(kv('Referer', v))
    } else if ((flag = is('-m', '--max-time'))) {
      let v: string
      ;[v, i] = takeValue(i, a, flag)
      const sec = parseFloat(v)
      if (sec > 0) d.timeoutMs = Math.round(sec * 1000)
    } else if ((flag = is(null, '--url'))) [url, i] = takeValue(i, a, flag)
    else if (a === '-k' || a === '--insecure') d.insecure = true
    else if (a === '-L' || a === '--location') d.followRedirects = true
    else if (a === '-I' || a === '--head') method = 'HEAD'
    else if (a === '-G' || a === '--get') getMode = true
    else if (a.startsWith('-')) {
      // Флаги со значением, которые нам не нужны: пропускаем значение тоже.
      if (/^(-o|--output|-w|--write-out|--connect-timeout|-x|--proxy|--cacert|--cert|--key|-F|--form|--resolve)$/.test(a)) i++
    } else if (!url) url = a
  }

  if (!url) throw new Error('no URL in curl command')
  if (getMode && data.length) {
    url = withQuery(url, [...parseQuery(url), ...parseQuery('?' + data.join('&'))])
    data.length = 0
  }
  const upper = (method ?? (data.length ? 'POST' : 'GET')).toUpperCase()
  d.method = (METHODS as string[]).includes(upper) ? (upper as HttpMethod) : 'GET'
  d.url = url

  if (data.length) {
    const body = data.join('&')
    const ct = d.headers.find((h) => h.key.toLowerCase() === 'content-type')?.value.toLowerCase() ?? ''
    if (json || ct.includes('json') || (!ct && isJsonText(body))) {
      d.bodyMode = 'json'
      d.bodyText = body
      if (json && !ct) d.headers.push(kv('Content-Type', 'application/json'))
    } else if (ct.includes('x-www-form-urlencoded') || (!ct && /^[^=&\s]+=[^&]*(&[^=&\s]+=[^&]*)*$/.test(body))) {
      d.bodyMode = 'form'
      d.form = parseQuery('?' + body)
    } else {
      d.bodyMode = 'text'
      d.bodyText = body
    }
  }
  return d
}

const sq = (s: string): string => `'${s.replace(/'/g, `'\\''`)}'`

/** Черновик → команда curl (bash), с переносами строк для читаемости. */
export function toCurl(d: RequestDraft): string {
  const { headers, body } = resolveRequest(d)
  const parts = ['curl']
  if (d.method !== 'GET' || body) parts.push(`-X ${d.method}`)
  parts.push(sq(d.url.trim()))
  for (const h of headers) parts.push(`-H ${sq(`${h.key}: ${h.value}`)}`)
  if (body) parts.push(`--data-raw ${sq(body)}`)
  if (d.followRedirects) parts.push('-L')
  if (d.insecure) parts.push('-k')
  return parts.join(' \\\n  ')
}
