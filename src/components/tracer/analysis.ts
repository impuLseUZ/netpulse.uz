/**
 * Разбор результатов трассировки так, как их читают по mtr:
 *  - потери, которые начинаются на хопе и тянутся до цели, — реальная проблема на этом участке;
 *  - потери только на промежуточном хопе (а дальше их нет) — маршрутизатор просто
 *    ограничивает ответы на ICMP, на связь это не влияет;
 *  - резкий и устойчивый рост задержки — дальний/международный канал или перегрузка;
 *  - цель не отвечает совсем — часто её брандмауэр блокирует ICMP.
 */
import type { TraceHop } from '@shared/trace-types'

export type Finding =
  | { kind: 'lossFromHop'; hop: TraceHop; finalLoss: number }
  | { kind: 'rateLimited'; hops: TraceHop[] }
  | { kind: 'latencyJump'; hop: TraceHop; deltaMs: number }
  | { kind: 'targetSilent' }
  | { kind: 'clean' }

/** Меньше проб — выводы делать рано. */
export const MIN_SAMPLES = 5
const LOSS = 2 // %, ниже — шум
const JUMP_MS = 50

export function analyzeRoute(hops: TraceHop[]): Finding[] {
  const answered = hops.filter((h) => h.ip && h.sent >= MIN_SAMPLES)
  if (!answered.length) return []
  const last = hops[hops.length - 1]
  const out: Finding[] = []

  if (!last.ip || (last.sent >= MIN_SAMPLES && last.received === 0)) {
    out.push({ kind: 'targetSilent' })
  } else if (last.sent >= MIN_SAMPLES && last.lossPercent >= LOSS) {
    // Первый хоп, начиная с которого потери не исчезают до самой цели.
    let start = answered.length - 1
    for (let i = answered.length - 1; i >= 0; i--) {
      if (answered[i].lossPercent >= Math.max(LOSS, last.lossPercent / 2)) start = i
      else break
    }
    out.push({ kind: 'lossFromHop', hop: answered[start], finalLoss: last.lossPercent })
  }

  // Промежуточные потери, после которых связь чистая.
  const finalLoss = last.ip ? last.lossPercent : 100
  if (finalLoss < LOSS) {
    const limited = answered.filter((h) => h !== last && h.lossPercent >= LOSS)
    if (limited.length) out.push({ kind: 'rateLimited', hops: limited })
  }

  // Самый большой устойчивый скачок средней задержки: дальше по маршруту не меньше.
  let best: { hop: TraceHop; delta: number } | null = null
  for (let i = 1; i < answered.length; i++) {
    const prev = answered[i - 1].avg
    const cur = answered[i].avg
    if (prev === undefined || cur === undefined) continue
    const delta = cur - prev
    const persists = answered.slice(i + 1).every((h) => h.avg === undefined || h.avg >= cur - JUMP_MS / 2)
    if (delta >= JUMP_MS && persists && (!best || delta > best.delta)) best = { hop: answered[i], delta }
  }
  if (best) out.push({ kind: 'latencyJump', hop: best.hop, deltaMs: Math.round(best.delta) })

  if (!out.length) out.push({ kind: 'clean' })
  return out
}
