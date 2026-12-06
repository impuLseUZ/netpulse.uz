/** Карточка адреса: страна и город, сеть, провайдер, координаты и владелец (RDAP). */
import type { ReactNode } from 'react'
import { useTranslation } from 'react-i18next'
import { Building2, ExternalLink, Globe2, Info, Loader2, MapPin } from 'lucide-react'
import type { IpInfo } from '@shared/iplocation-types'
import { Badge, Button, CopyButton } from '@/components/ui'
import { cn } from '@/lib/cn'
import { useIpLocationStore } from '@/store/iplocation'
import { countryName, Flag, formatCoord, placeLine } from './geo'

function Row({ label, value, copy, mono = true }: { label: string; value?: ReactNode; copy?: string; mono?: boolean }): JSX.Element | null {
  if (value === undefined || value === null || value === '') return null
  return (
    <div className="group grid grid-cols-[112px_1fr_auto] items-start gap-2 py-1.5 border-b border-border/60 last:border-b-0">
      <span className="text-[11px] text-muted pt-px">{label}</span>
      <span className={cn('text-xs text-fg break-words min-w-0', mono && 'font-mono')}>{value}</span>
      {copy ? <CopyButton value={copy} size={11} className="w-5 h-5 opacity-0 group-hover:opacity-100" /> : <span />}
    </div>
  )
}

const formatDate = (iso: string | undefined, lang: string): string | undefined => {
  if (!iso) return undefined
  const d = new Date(iso)
  return Number.isNaN(d.getTime()) ? iso : d.toLocaleDateString(lang, { year: 'numeric', month: 'long', day: 'numeric' })
}

export function IpDetails({ info, host, hasGeoDb }: { info: IpInfo; host?: string; hasGeoDb: boolean }): JSX.Element {
  const { t, i18n } = useTranslation()
  const lang = i18n.language
  const rdap = useIpLocationStore((s) => s.rdap[info.ip])
  const loadRdap = useIpLocationStore((s) => s.loadRdap)
  const geo = info.geo
  const country = countryName(geo, lang)
  const place = placeLine(geo, lang)
  const isPublic = info.scope === 'public'
  const hasCoords = geo?.latitude !== undefined && geo?.longitude !== undefined

  return (
    <div className="space-y-4">
      {/* ── Где ── */}
      <div className="flex items-start gap-3">
        {geo?.countryCode ? (
          <Flag code={geo.countryCode} className="w-12" />
        ) : (
          <span className="w-12 aspect-[3/2] rounded-[3px] bg-surface-3 flex items-center justify-center">
            <Globe2 size={16} className="text-muted" />
          </span>
        )}
        <div className="min-w-0">
          <div className="text-base font-semibold leading-tight">
            {country ?? (isPublic ? t('iplocation.unknownPlace') : t(`iplocation.scope.${info.scope}`))}
          </div>
          {place && <div className="text-xs text-muted mt-0.5">{place}</div>}
          {geo?.precision === 'country' && <div className="text-[11px] text-muted mt-0.5">{t('iplocation.countryOnly')}</div>}
        </div>
      </div>

      <div className="flex items-center gap-2 flex-wrap">
        <span className="font-mono text-sm text-fg">{info.ip}</span>
        <CopyButton value={info.ip} />
        <Badge tone={isPublic ? 'accent' : 'neutral'}>{t(`iplocation.scope.${info.scope}`)}</Badge>
        <Badge>IPv{info.version}</Badge>
      </div>

      {!isPublic && (
        <p className="text-[11px] text-muted flex items-start gap-1.5">
          <Info size={12} className="shrink-0 mt-px" /> {t(`iplocation.scopeHint.${info.scope}`, { defaultValue: t('iplocation.scopeHint.reserved') })}
        </p>
      )}
      {isPublic && !hasGeoDb && (
        <p className="text-[11px] text-warn flex items-start gap-1.5">
          <Info size={12} className="shrink-0 mt-px" /> {t('iplocation.noDbHint')}
        </p>
      )}

      <div>
        {host && <Row label={t('iplocation.f.host')} value={host} copy={host} />}
        <Row label={t('iplocation.f.ptr')} value={info.ptr} copy={info.ptr} />
        <Row
          label={t('iplocation.f.provider')}
          value={info.asn ? `AS${info.asn.number}${info.asn.organization ? ` · ${info.asn.organization}` : ''}` : undefined}
          copy={info.asn ? `AS${info.asn.number}` : undefined}
          mono={false}
        />
        <Row label={t('iplocation.f.network')} value={info.asn?.network ?? geo?.network} copy={info.asn?.network ?? geo?.network} />
        <Row
          label={t('iplocation.f.coords')}
          value={hasCoords ? formatCoord(geo!.latitude!, geo!.longitude!) : undefined}
          copy={hasCoords ? `${geo!.latitude}, ${geo!.longitude}` : undefined}
        />
        <Row label={t('iplocation.f.continent')} value={geo?.continentCode ? t(`iplocation.continent.${geo.continentCode}`, { defaultValue: geo.continentCode }) : undefined} mono={false} />
        <Row label={t('iplocation.f.eu')} value={geo?.inEu === undefined ? undefined : geo.inEu ? t('iplocation.yes') : t('iplocation.no')} mono={false} />
      </div>

      {hasCoords && (
        <Button size="sm" variant="secondary" onClick={() => void window.netpulse.iplocation.openMap(geo!.latitude!, geo!.longitude!)}>
          <MapPin size={13} /> {t('iplocation.openMap')} <ExternalLink size={11} className="opacity-60" />
        </Button>
      )}

      {/* ── Владелец сети (RDAP, онлайн по кнопке) ── */}
      {isPublic && (
        <div className="rounded-card border border-border p-3 space-y-2">
          <div className="flex items-center gap-2">
            <Building2 size={14} className="text-muted" />
            <span className="text-xs font-medium">{t('iplocation.rdap.title')}</span>
            {rdap?.data?.registry && <Badge className="ml-auto">{rdap.data.registry}</Badge>}
          </div>
          {!rdap && (
            <>
              <p className="text-[11px] text-muted">{t('iplocation.rdap.hint')}</p>
              <Button size="sm" variant="secondary" onClick={() => void loadRdap(info.ip)}>
                {t('iplocation.rdap.load')}
              </Button>
            </>
          )}
          {rdap?.loading && (
            <p className="text-[11px] text-muted flex items-center gap-1.5">
              <Loader2 size={12} className="animate-spin" /> {t('iplocation.rdap.loading')}
            </p>
          )}
          {rdap?.error && <p className="text-[11px] text-danger">{rdap.error}</p>}
          {rdap?.data && (
            <div>
              <Row label={t('iplocation.rdap.org')} value={rdap.data.organization} copy={rdap.data.organization} mono={false} />
              <Row label={t('iplocation.rdap.address')} value={rdap.data.address} mono={false} />
              <Row
                label={t('iplocation.rdap.net')}
                value={[rdap.data.name, rdap.data.handle !== rdap.data.range ? rdap.data.handle : undefined].filter(Boolean).join(' · ') || undefined}
              />
              <Row label={t('iplocation.rdap.range')} value={rdap.data.cidrs.join(', ') || rdap.data.range} copy={rdap.data.cidrs.join(', ') || rdap.data.range} />
              <Row label={t('iplocation.rdap.type')} value={rdap.data.kind} mono={false} />
              <Row label={t('iplocation.rdap.country')} value={rdap.data.country ? countryName({ countryCode: rdap.data.country, precision: 'country' }, lang) : undefined} mono={false} />
              <Row label={t('iplocation.rdap.abuse')} value={rdap.data.abuseEmail} copy={rdap.data.abuseEmail} />
              <Row label={t('iplocation.rdap.registered')} value={formatDate(rdap.data.registered, lang)} mono={false} />
              <Row label={t('iplocation.rdap.updated')} value={formatDate(rdap.data.updated, lang)} mono={false} />
              {rdap.data.remarks.length > 0 && (
                <details className="pt-2 text-[11px] text-muted">
                  <summary className="cursor-pointer hover:text-fg">{t('iplocation.rdap.remarks')}</summary>
                  <div className="mt-1 space-y-0.5 font-mono">{rdap.data.remarks.map((r, i) => <p key={i}>{r}</p>)}</div>
                </details>
              )}
            </div>
          )}
        </div>
      )}
    </div>
  )
}
