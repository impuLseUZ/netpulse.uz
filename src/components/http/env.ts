/**
 * Переменные окружения `{{name}}` в запросе: поиск и подстановка.
 * Подставляются в адрес, заголовки, тело, поля формы и авторизацию — перед отправкой.
 * В историю попадает черновик с `{{…}}`, а не подставленные значения.
 */
import type { HttpEnvironment } from '@shared/httpcol-types'
import type { KV, RequestDraft } from './model'

const VAR = /\{\{\s*([\w.-]+)\s*\}\}/g

export function envValues(env: HttpEnvironment | undefined): Record<string, string> {
  const out: Record<string, string> = {}
  for (const v of env?.variables ?? []) if (v.enabled && v.key.trim()) out[v.key.trim()] = v.value
  return out
}

const texts = (d: RequestDraft): string[] => {
  const kv = (rows: KV[]): string[] => rows.filter((r) => r.enabled).flatMap((r) => [r.key, r.value])
  return [d.url, ...kv(d.headers), d.bodyText, ...kv(d.form), d.auth.token, d.auth.username, d.auth.password]
}

/** Имена переменных, использованных в запросе (по порядку появления, без повторов). */
export function usedVars(d: RequestDraft): string[] {
  const seen = new Set<string>()
  for (const t of texts(d)) for (const m of t.matchAll(VAR)) seen.add(m[1])
  return [...seen]
}

const sub = (s: string, vars: Record<string, string>): string =>
  s.replace(VAR, (whole, name: string) => (name in vars ? vars[name] : whole))

export function applyEnv(d: RequestDraft, vars: Record<string, string>): RequestDraft {
  const kv = (rows: KV[]): KV[] => rows.map((r) => ({ ...r, key: sub(r.key, vars), value: sub(r.value, vars) }))
  return {
    ...d,
    url: sub(d.url, vars),
    headers: kv(d.headers),
    bodyText: sub(d.bodyText, vars),
    form: kv(d.form),
    auth: { ...d.auth, token: sub(d.auth.token, vars), username: sub(d.auth.username, vars), password: sub(d.auth.password, vars) }
  }
}
