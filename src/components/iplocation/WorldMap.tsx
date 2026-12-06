/**
 * Карта мира без сети: контуры стран Natural Earth 1:110m (world-atlas, ISC),
 * проекция Natural Earth (d3-geo). Страна под выбранной точкой подсвечивается,
 * режим «Регион» приближает её. Грузится отдельным чанком (React.lazy).
 */
import { useEffect, useMemo, useRef, useState } from 'react'
import { geoCircle, geoContains, geoGraticule10, geoNaturalEarth1, geoPath } from 'd3-geo'
import type { Feature, FeatureCollection, Geometry } from 'geojson'
import { feature } from 'topojson-client'
import type { GeometryCollection, Topology } from 'topojson-specification'
import world from 'world-atlas/countries-110m.json'
import { cn } from '@/lib/cn'

export interface MapPoint {
  key: string
  lat: number
  lon: number
  label: string
}

const topo = world as unknown as Topology<{ countries: GeometryCollection }>
const countries = (feature(topo, topo.objects.countries) as FeatureCollection<Geometry>).features
const graticule = geoGraticule10()
const SPHERE = { type: 'Sphere' } as const

export default function WorldMap({
  points,
  active,
  zoom,
  onSelect
}: {
  points: MapPoint[]
  active?: string
  zoom: 'world' | 'region'
  onSelect?: (key: string) => void
}): JSX.Element {
  const box = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(640)
  useEffect(() => {
    const el = box.current
    if (!el) return
    const ro = new ResizeObserver(([e]) => setWidth(Math.max(240, Math.round(e.contentRect.width))))
    ro.observe(el)
    return () => ro.disconnect()
  }, [])
  const height = Math.round(width * 0.5)

  const current = points.find((p) => p.key === active) ?? points[0]
  const highlighted = useMemo<Feature<Geometry> | undefined>(
    () => (current ? countries.find((c) => geoContains(c, [current.lon, current.lat])) : undefined),
    [current]
  )

  const { path, project } = useMemo(() => {
    const projection = geoNaturalEarth1()
    // В режиме «Регион» оставляем поля, чтобы были видны соседние страны.
    const pad = zoom === 'region' ? Math.round(width * 0.14) : 12
    if (zoom === 'region' && current) {
      // Страна целиком, а если точка вне контуров (острова) — круг радиусом ~6°.
      const target = highlighted ?? geoCircle().center([current.lon, current.lat]).radius(6)()
      projection.fitExtent(
        [
          [pad, pad],
          [width - pad, height - pad]
        ],
        target
      )
      // Слишком мелкая страна — не приближаем сильнее, чем до круга в 3°.
      const scaleCap = geoNaturalEarth1()
        .fitExtent(
          [
            [pad, pad],
            [width - pad, height - pad]
          ],
          geoCircle().center([current.lon, current.lat]).radius(3)()
        )
        .scale()
      if (projection.scale() > scaleCap) {
        projection.scale(scaleCap)
        const [x, y] = projection([current.lon, current.lat]) ?? [width / 2, height / 2]
        const [tx, ty] = projection.translate()
        projection.translate([tx + width / 2 - x, ty + height / 2 - y])
      }
    } else {
      projection.fitExtent(
        [
          [pad, pad],
          [width - pad, height - pad]
        ],
        SPHERE
      )
    }
    return { path: geoPath(projection), project: (lon: number, lat: number) => projection([lon, lat]) }
  }, [zoom, current, highlighted, width, height])

  return (
    <div ref={box} className="w-full">
      <svg viewBox={`0 0 ${width} ${height}`} width="100%" height={height} role="img" aria-label="map" className="block select-none">
        <defs>
          <clipPath id="np-sphere">
            <path d={path(SPHERE) ?? undefined} />
          </clipPath>
        </defs>
        <path d={path(SPHERE) ?? undefined} fill="rgb(var(--surface-2))" stroke="rgb(var(--border))" strokeWidth={1} />
        <g clipPath="url(#np-sphere)">
          <path d={path(graticule) ?? undefined} fill="none" stroke="rgb(var(--border) / 0.45)" strokeWidth={0.5} />
          {countries.map((c, i) => (
            <path
              key={String(c.id ?? i)}
              d={path(c) ?? undefined}
              fill={c === highlighted ? 'rgb(var(--accent) / 0.2)' : 'rgb(var(--border) / 0.75)'}
              stroke={c === highlighted ? 'rgb(var(--accent))' : 'rgb(var(--border-strong))'}
              strokeWidth={c === highlighted ? 1.2 : 0.6}
            />
          ))}
        </g>
        {points.map((p) => {
          const xy = project(p.lon, p.lat)
          if (!xy) return null
          const on = p.key === current?.key
          return (
            <g
              key={p.key}
              transform={`translate(${xy[0]},${xy[1]})`}
              onClick={() => onSelect?.(p.key)}
              className={cn(onSelect && 'cursor-pointer')}
            >
              <title>{p.label}</title>
              {on && <circle r={6} className="np-ripple" fill="rgb(var(--accent) / 0.45)" />}
              <circle r={on ? 5 : 3.5} fill="rgb(var(--accent))" stroke="rgb(var(--bg))" strokeWidth={1.5} />
            </g>
          )
        })}
      </svg>
    </div>
  )
}
