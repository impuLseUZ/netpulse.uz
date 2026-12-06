/** Помощники отображения IP-локации: названия на языке интерфейса и флаги. */
import { useEffect, useState } from 'react'
import type { GeoInfo, LocalName } from '@shared/iplocation-types'
import { cn } from '@/lib/cn'

/** Название страны на языке интерфейса — из ICU (понимает и узбекский), иначе из базы. */
export function countryName(geo: GeoInfo | undefined, lang: string): string | undefined {
  if (!geo) return undefined
  if (geo.countryCode) {
    try {
      const n = new Intl.DisplayNames([lang, 'en'], { type: 'region' }).of(geo.countryCode)
      if (n && n !== geo.countryCode) return n
    } catch {
      /* ICU без нужной локали — берём из базы */
    }
  }
  return pickName(geo.country, lang)
}

/** Город/регион: в базе DB-IP Lite обычно только английское название. */
export function pickName(n: LocalName | undefined, lang: string): string | undefined {
  if (!n) return undefined
  return (lang.startsWith('ru') ? n.ru ?? n.en : n.en ?? n.ru) || undefined
}

export function placeLine(geo: GeoInfo | undefined, lang: string): string | undefined {
  if (!geo) return undefined
  const city = pickName(geo.city, lang)
  const region = pickName(geo.region, lang)
  const parts = [city, region && region !== city ? region : undefined].filter(Boolean)
  return parts.length ? parts.join(', ') : undefined
}

// Флаги — SVG из country-flag-icons (MIT), отдельным чанком при первом показе.
type FlagModule = Record<string, string>
let flagsPromise: Promise<FlagModule> | null = null
let flagsCache: FlagModule | null = null
const loadFlags = (): Promise<FlagModule> =>
  (flagsPromise ??= import('country-flag-icons/string/3x2').then((m) => {
    flagsCache = m as unknown as FlagModule
    return flagsCache
  }))

export function Flag({ code, className }: { code?: string; className?: string }): JSX.Element {
  const [svg, setSvg] = useState<string | undefined>(() => (code ? flagsCache?.[code.toUpperCase()] : undefined))
  useEffect(() => {
    if (!code) return setSvg(undefined)
    let alive = true
    void loadFlags().then((m) => alive && setSvg(m[code.toUpperCase()]))
    return () => {
      alive = false
    }
  }, [code])
  const box = cn('inline-block shrink-0 rounded-[3px] overflow-hidden ring-1 ring-black/10 bg-surface-3 aspect-[3/2]', className)
  if (!svg) {
    return (
      <span className={cn(box, 'flex items-center justify-center text-[8px] font-mono text-muted')} aria-hidden>
        {code?.toUpperCase() ?? ''}
      </span>
    )
  }
  return (
    <img
      src={`data:image/svg+xml;charset=utf-8,${encodeURIComponent(svg)}`}
      alt={code}
      className={cn(box, 'object-cover')}
      draggable={false}
    />
  )
}

export function formatCoord(lat: number, lon: number): string {
  const ns = lat >= 0 ? 'N' : 'S'
  const ew = lon >= 0 ? 'E' : 'W'
  return `${Math.abs(lat).toFixed(4)}° ${ns}, ${Math.abs(lon).toFixed(4)}° ${ew}`
}
