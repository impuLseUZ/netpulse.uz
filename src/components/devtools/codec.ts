/** Кодирование и JWT — всё локально, без сети. */

export const utf8 = new TextEncoder()
const utf8d = new TextDecoder('utf-8', { fatal: true })

export function bytesToBase64(bytes: Uint8Array, urlSafe = false): string {
  let bin = ''
  for (let i = 0; i < bytes.length; i += 0x8000) bin += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  const b64 = btoa(bin)
  return urlSafe ? b64.replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '') : b64
}

/** Принимает обычный и URL-safe Base64, с паддингом и без, с пробелами и переносами. */
export function base64ToBytes(input: string): Uint8Array {
  const clean = input.replace(/\s+/g, '').replace(/-/g, '+').replace(/_/g, '/')
  if (!/^[A-Za-z0-9+/]*={0,2}$/.test(clean)) throw new Error('invalid base64')
  const padded = clean + '='.repeat((4 - (clean.length % 4)) % 4)
  const bin = atob(padded)
  return Uint8Array.from(bin, (c) => c.charCodeAt(0))
}

/** Байты → текст UTF-8; `null`, если это не текст (двоичные данные). */
export function bytesToText(bytes: Uint8Array): string | null {
  try {
    return utf8d.decode(bytes)
  } catch {
    return null
  }
}

export const toHex = (bytes: Uint8Array): string => [...bytes].map((b) => b.toString(16).padStart(2, '0')).join('')

// ── JWT ─────────────────────────────────────────────────────────────────────

export interface DecodedJwt {
  header: Record<string, unknown>
  payload: Record<string, unknown>
  signature: string
  signingInput: string
}

export function decodeJwt(token: string): DecodedJwt {
  const parts = token.trim().replace(/^Bearer\s+/i, '').split('.')
  if (parts.length !== 3) throw new Error('parts')
  const json = (p: string): Record<string, unknown> => {
    const text = bytesToText(base64ToBytes(p))
    if (text === null) throw new Error('utf8')
    const v = JSON.parse(text)
    if (!v || typeof v !== 'object' || Array.isArray(v)) throw new Error('object')
    return v as Record<string, unknown>
  }
  return { header: json(parts[0]), payload: json(parts[1]), signature: parts[2], signingInput: `${parts[0]}.${parts[1]}` }
}

const HASH: Record<string, string> = { '256': 'SHA-256', '384': 'SHA-384', '512': 'SHA-512' }

function pemToDer(pem: string): ArrayBuffer {
  const b64 = pem.replace(/-----(BEGIN|END)[^-]+-----/g, '').replace(/\s+/g, '')
  const bytes = base64ToBytes(b64)
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer
}

export type VerifyResult = 'valid' | 'invalid' | 'unsupported'

/**
 * Проверка подписи: HS256/384/512 — секрет; RS256/384/512 и ES256/384 — публичный
 * ключ PEM (SPKI, «BEGIN PUBLIC KEY»). Подпись ES* в JWS — r||s, это формат WebCrypto.
 */
export async function verifyJwt(jwt: DecodedJwt, key: string): Promise<VerifyResult> {
  const alg = String(jwt.header.alg ?? '')
  const m = /^(HS|RS|ES)(256|384|512)$/.exec(alg)
  if (!m) return 'unsupported'
  const hash = HASH[m[2]]
  const data = utf8.encode(jwt.signingInput)
  const sigBytes = base64ToBytes(jwt.signature)
  const sig = sigBytes.buffer.slice(sigBytes.byteOffset, sigBytes.byteOffset + sigBytes.byteLength) as ArrayBuffer
  const subtle = crypto.subtle
  if (m[1] === 'HS') {
    const k = await subtle.importKey('raw', utf8.encode(key), { name: 'HMAC', hash }, false, ['verify'])
    return (await subtle.verify('HMAC', k, sig, data)) ? 'valid' : 'invalid'
  }
  if (m[1] === 'RS') {
    const k = await subtle.importKey('spki', pemToDer(key), { name: 'RSASSA-PKCS1-v1_5', hash }, false, ['verify'])
    return (await subtle.verify('RSASSA-PKCS1-v1_5', k, sig, data)) ? 'valid' : 'invalid'
  }
  if (m[2] === '512') return 'unsupported' // ES512 = P-521, редкость
  const curve = m[2] === '256' ? 'P-256' : 'P-384'
  const k = await subtle.importKey('spki', pemToDer(key), { name: 'ECDSA', namedCurve: curve }, false, ['verify'])
  return (await subtle.verify({ name: 'ECDSA', hash }, k, sig, data)) ? 'valid' : 'invalid'
}

// ── Хеши ────────────────────────────────────────────────────────────────────

export type HashAlg = 'MD5' | 'SHA-1' | 'SHA-256' | 'SHA-384' | 'SHA-512'
export const HASH_ALGS: HashAlg[] = ['MD5', 'SHA-1', 'SHA-256', 'SHA-384', 'SHA-512']

export async function digest(alg: HashAlg, data: Uint8Array, hmacKey?: string): Promise<string> {
  const buf = data.buffer.slice(data.byteOffset, data.byteOffset + data.byteLength) as ArrayBuffer
  if (alg === 'MD5') {
    const { md5 } = await import('./md5')
    if (!hmacKey) return md5(data)
    // HMAC-MD5 вручную (RFC 2104): блок 64 байта.
    let k = utf8.encode(hmacKey)
    if (k.length > 64) k = Uint8Array.from(md5(k).match(/../g)!.map((h) => parseInt(h, 16)))
    const pad = (x: number): Uint8Array => Uint8Array.from({ length: 64 }, (_, i) => (k[i] ?? 0) ^ x)
    const inner = md5(new Uint8Array([...pad(0x36), ...data]))
    return md5(new Uint8Array([...pad(0x5c), ...inner.match(/../g)!.map((h) => parseInt(h, 16))]))
  }
  if (hmacKey !== undefined) {
    const k = await crypto.subtle.importKey('raw', utf8.encode(hmacKey), { name: 'HMAC', hash: alg }, false, ['sign'])
    return toHex(new Uint8Array(await crypto.subtle.sign('HMAC', k, buf)))
  }
  return toHex(new Uint8Array(await crypto.subtle.digest(alg, buf)))
}
