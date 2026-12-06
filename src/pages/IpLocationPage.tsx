/**
 * IP-локация. Ввод: IP, домен, URL или сразу список (через пробел, запятую,
 * перевод строки). Геоданные — из офлайн-баз DB-IP, которые пользователь
 * скачивает сам; владелец сети — RDAP по кнопке.
 *
 *  ┌──────────────────────────────────────────┬──────────────────┐
 *  │ карта мира (все найденные точки)          │ карточка адреса  │
 *  │ таблица адресов (если их несколько)       │ + RDAP           │
 *  └──────────────────────────────────────────┴──────────────────┘
 */
import { lazy, Suspense, useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Database, Loader2, LocateFixed, MapPin, Search } from 'lucide-react'
import type { GeoDataset } from '@shared/iplocation-types'
import { Button, Modal, Pill, PillGroup } from '@/components/ui'
import { cn } from '@/lib/cn'
import { splitTargets, useIpLocationStore } from '@/store/iplocation'
import { countryName, Flag, placeLine } from '@/components/iplocation/geo'
import { DatabaseRows, DOWNLOAD_SIZE, formatMB, isOutdated } from '@/components/iplocation/DatabasePanel'
import { IpDetails } from '@/components/iplocation/IpDetails'
import { ExportButtons } from '@/components/ExportButtons'
import type { MapPoint } from '@/components/iplocation/WorldMap'

const WorldMap = lazy(() => import('@/components/iplocation/WorldMap'))

export function IpLocationPage(): JSX.Element {
  const { t, i18n } = useTranslation()
  const lang = i18n.language
  const s = useIpLocationStore()
  const [dbOpen, setDbOpen] = useState(false)
  const [zoom, setZoom] = useState<'world' | 'region'>('region')
  const [myIpBusy, setMyIpBusy] = useState(false)

  useEffect(() => {
    void s.refreshStatus()
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [])

  const installed = (d: GeoDataset): boolean => !!s.status?.datasets.find((x) => x.id === d)?.installed
  const hasGeoDb = installed('city') || installed('country')
  const outdated = (s.status?.datasets ?? []).some((d) => d.installed && isOutdated(d))
  const mb = t('iplocation.mb')

  // Плоский список адресов (домен может дать несколько).
  const rows = useMemo(
    () =>
      s.items.flatMap((it, i) =>
        it.ips.map((ip) => ({ key: `${i}:${ip.ip}`, item: it, ip }))
      ),
    [s.items]
  )
  const failed = s.items.filter((it) => it.error)
  const selected = rows.find((r) => r.key === s.selected) ?? rows[0]
  const points: MapPoint[] = rows
    .filter((r) => r.ip.geo?.latitude !== undefined && r.ip.geo?.longitude !== undefined)
    .map((r) => ({
      key: r.key,
      lat: r.ip.geo!.latitude!,
      lon: r.ip.geo!.longitude!,
      label: `${r.ip.ip} — ${[placeLine(r.ip.geo, lang), countryName(r.ip.geo, lang)].filter(Boolean).join(', ')}`
    }))

  const myIp = async (): Promise<void> => {
    setMyIpBusy(true)
    const res = await window.netpulse.netinfo.getAddresses()
    setMyIpBusy(false)
    const ip = res.ok ? res.data.external : undefined
    if (ip) void s.lookup(ip)
    else useIpLocationStore.setState({ error: t('iplocation.myIpFailed') })
  }

  return (
    <div className="p-6 lg:p-8 mx-auto w-full max-w-6xl">
      {/* ── Заголовок ── */}
      <div className="flex items-center gap-2.5 mb-5">
        <MapPin size={18} className="text-accent" />
        <h2 className="text-lg font-semibold tracking-tight">{t('nav.iplocation')}</h2>
        <button
          onClick={() => setDbOpen(true)}
          className="ml-auto flex items-center gap-1.5 text-xs text-muted hover:text-fg px-2 py-1 rounded-control hover:bg-surface-2"
        >
          <Database size={13} />
          {t('iplocation.db.title')}
          <span className={cn('w-1.5 h-1.5 rounded-full', !hasGeoDb ? 'bg-muted' : outdated ? 'bg-warn' : 'bg-ok')} />
        </button>
      </div>

      {/* ── Поиск ── */}
      <form
        onSubmit={(e) => {
          e.preventDefault()
          void s.lookup()
        }}
        className="flex gap-2 mb-2"
      >
        <div className="relative flex-1">
          <Search size={15} className="absolute left-3 top-1/2 -translate-y-1/2 text-muted" />
          <input
            value={s.input}
            onChange={(e) => s.setInput(e.target.value)}
            onPaste={(e) => {
              // Список из буфера (по строкам) — в одну строку через пробел.
              const text = e.clipboardData.getData('text')
              if (/\r?\n/.test(text.trim())) {
                e.preventDefault()
                s.setInput(splitTargets(text).join(' '))
              }
            }}
            placeholder={t('iplocation.placeholder')}
            spellCheck={false}
            autoFocus
            className="w-full h-10 pl-9 pr-3 rounded-control bg-surface-2 border border-border text-sm font-mono text-fg placeholder:text-muted placeholder:font-sans outline-none focus:border-accent focus:shadow-focus-ring"
          />
        </div>
        <Button type="button" variant="secondary" onClick={() => void myIp()} disabled={myIpBusy || s.loading}>
          {myIpBusy ? <Loader2 size={15} className="animate-spin" /> : <LocateFixed size={15} />}
          {t('iplocation.myIp')}
        </Button>
        <Button type="submit" variant="primary" disabled={s.loading || !s.input.trim()}>
          {s.loading ? <Loader2 size={15} className="animate-spin" /> : <Search size={15} />}
          {t('iplocation.find')}
        </Button>
      </form>
      <p className="text-[11px] text-muted mb-5">{t('iplocation.inputHint')}</p>

      {/* ── Нет базы — предложение скачать ── */}
      {s.status && !hasGeoDb && (
        <div className="rounded-card border border-accent/30 bg-accent/5 p-4 mb-5 flex flex-col md:flex-row md:items-center gap-3">
          <div className="flex-1 min-w-0">
            <p className="text-sm font-medium">{t('iplocation.setup.title')}</p>
            <p className="text-xs text-muted mt-1">{t('iplocation.setup.text')}</p>
          </div>
          <div className="flex gap-2 shrink-0 flex-wrap">
            <Button
              variant="primary"
              size="sm"
              disabled={!!s.progress}
              onClick={() => {
                setDbOpen(true)
                void s.download(['city', 'asn'])
              }}
            >
              {t('iplocation.setup.full', { size: formatMB(DOWNLOAD_SIZE.city + DOWNLOAD_SIZE.asn, mb) })}
            </Button>
            <Button
              variant="secondary"
              size="sm"
              disabled={!!s.progress}
              onClick={() => {
                setDbOpen(true)
                void s.download(['country', 'asn'])
              }}
            >
              {t('iplocation.setup.light', { size: formatMB(DOWNLOAD_SIZE.country + DOWNLOAD_SIZE.asn, mb) })}
            </Button>
          </div>
        </div>
      )}

      {s.error && <p className="text-sm text-danger mb-4">{s.error}</p>}

      {rows.length > 0 && selected ? (
        <div className="grid gap-5 lg:grid-cols-[minmax(0,1fr)_360px] items-start">
          <div className="space-y-4 min-w-0">
            <div className="rounded-card border border-border bg-surface overflow-hidden">
              <div className="flex items-center gap-2 px-3 py-2 border-b border-border">
                <span className="text-xs text-muted">
                  {points.length ? t('iplocation.onMap', { count: points.length }) : t('iplocation.noCoords')}
                </span>
                <div className="ml-auto flex items-center gap-2">
                  <ExportButtons
                    name="iplocation"
                    header={['Input', 'IP', 'Scope', 'Country', 'Region', 'City', 'Latitude', 'Longitude', 'ASN', 'Provider', 'PTR']}
                    rows={() =>
                      rows.map((r) => [
                        r.item.input,
                        r.ip.ip,
                        r.ip.scope,
                        r.ip.geo?.countryCode,
                        r.ip.geo?.region?.en,
                        r.ip.geo?.city?.en,
                        r.ip.geo?.latitude,
                        r.ip.geo?.longitude,
                        r.ip.asn?.number,
                        r.ip.asn?.organization,
                        r.ip.ptr
                      ])
                    }
                    json={() => s.items}
                  />
                  <PillGroup>
                    <Pill active={zoom === 'region'} onClick={() => setZoom('region')}>
                      {t('iplocation.zoomRegion')}
                    </Pill>
                    <Pill active={zoom === 'world'} onClick={() => setZoom('world')}>
                      {t('iplocation.zoomWorld')}
                    </Pill>
                  </PillGroup>
                </div>
              </div>
              <Suspense fallback={<div className="aspect-[2/1] flex items-center justify-center"><Loader2 size={18} className="animate-spin text-muted" /></div>}>
                <WorldMap points={points} active={selected.key} zoom={zoom} onSelect={s.select} />
              </Suspense>
            </div>

            {(rows.length > 1 || failed.length > 0) && (
              <div className="rounded-card border border-border overflow-hidden">
                <table className="w-full text-xs table-fixed">
                  <thead className="text-[10px] uppercase tracking-wider text-muted bg-surface">
                    <tr className="border-b border-border">
                      <th className="text-left font-medium px-3 py-2 w-[34%]">{t('iplocation.col.ip')}</th>
                      <th className="text-left font-medium px-3 py-2">{t('iplocation.col.place')}</th>
                      <th className="text-left font-medium px-3 py-2 w-[28%]">{t('iplocation.col.provider')}</th>
                    </tr>
                  </thead>
                  <tbody>
                    {rows.map((r) => (
                      <tr
                        key={r.key}
                        onClick={() => s.select(r.key)}
                        className={cn(
                          'border-b border-border/60 last:border-b-0 cursor-pointer',
                          r.key === selected.key ? 'bg-accent/10' : 'hover:bg-surface-2'
                        )}
                      >
                        <td className="px-3 py-2 align-top">
                          <div className="font-mono text-fg truncate" title={r.ip.ip}>{r.ip.ip}</div>
                          {r.item.host && <div className="text-[10px] text-muted truncate">{r.item.host}</div>}
                        </td>
                        <td className="px-3 py-2 align-top">
                          {r.ip.geo ? (
                            <div className="flex items-center gap-2 min-w-0">
                              <Flag code={r.ip.geo.countryCode} className="w-5" />
                              <span className="truncate">
                                {countryName(r.ip.geo, lang)}
                                {placeLine(r.ip.geo, lang) && <span className="text-muted"> · {placeLine(r.ip.geo, lang)}</span>}
                              </span>
                            </div>
                          ) : (
                            <span className="text-muted">{t(`iplocation.scope.${r.ip.scope}`)}</span>
                          )}
                        </td>
                        <td className="px-3 py-2 align-top text-muted truncate">
                          {r.ip.asn ? `AS${r.ip.asn.number} ${r.ip.asn.organization ?? ''}` : '—'}
                        </td>
                      </tr>
                    ))}
                    {failed.map((it, i) => (
                      <tr key={`err-${i}`} className="border-b border-border/60 last:border-b-0">
                        <td className="px-3 py-2 font-mono text-muted">{it.input}</td>
                        <td colSpan={2} className="px-3 py-2 text-danger">{it.error}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            )}
          </div>

          <aside className="rounded-card border border-border bg-surface p-4 lg:sticky lg:top-4">
            <IpDetails info={selected.ip} host={selected.item.host} hasGeoDb={hasGeoDb} />
          </aside>
        </div>
      ) : (
        !s.loading &&
        (failed.length > 0 ? (
          <div className="space-y-1">
            {failed.map((it, i) => (
              <p key={i} className="text-sm text-danger">
                <span className="font-mono text-muted">{it.input}</span> — {it.error}
              </p>
            ))}
          </div>
        ) : (
          <div className="flex flex-col items-center text-center gap-2 py-16 text-muted">
            <MapPin size={30} strokeWidth={1.4} className="text-muted/40" />
            <p className="text-sm">{t('iplocation.emptyTitle')}</p>
            <p className="text-xs text-muted/80 max-w-md">{t('iplocation.emptyHint')}</p>
          </div>
        ))
      )}

      <p className="text-[10px] text-muted/70 mt-8">{t('iplocation.attribution')}</p>

      <Modal open={dbOpen} onClose={() => setDbOpen(false)} title={t('iplocation.db.title')} widthClassName="max-w-xl">
        <p className="text-xs text-muted mb-3">{t('iplocation.db.text')}</p>
        <DatabaseRows />
        {s.downloadError && <p className="text-xs text-danger mt-2">{s.downloadError}</p>}
        <p className="text-[10px] text-muted/80 mt-3">{t('iplocation.attribution')}</p>
      </Modal>
    </div>
  )
}
