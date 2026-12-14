import { useEffect, useMemo, useState } from 'react'
import { useTranslation } from 'react-i18next'
import { Play, Square, ListTree } from 'lucide-react'
import { useSubdomainsStore } from '@/store/subdomains'
import type { SubdomainHost, SubdomainResolver } from '@shared/subdomains-types'
import {
  Button,
  Input,
  ProgressBar,
  Badge,
  Toggle,
  Banner,
  CopyButton,
  EmptyState,
  PageContainer,
  PageHeader,
  Pill,
  PillGroup,
  Select,
  TableShell,
  Table,
  THead,
  TH,
  TR,
  TD
} from '@/components/ui'
import { ExportButtons } from '@/components/ExportButtons'
import { fileSafe } from '@/lib/export'

type Filter = 'all' | 'active'

export function SubdomainsPage(): JSX.Element {
  const { t } = useTranslation()
  const {
    domain, extraWords, useCrtSh, useBruteforce, resolver, running, hosts, progress, crtShError, startError,
    setDomain, setExtraWords, setUseCrtSh, setUseBruteforce, setResolver, subscribe, start, cancel
  } = useSubdomainsStore()
  const [filter, setFilter] = useState<Filter>('all')

  useEffect(() => { subscribe() }, [subscribe])

  const all = useMemo(
    () => Object.values(hosts).sort((a, b) => a.subdomain.localeCompare(b.subdomain)),
    [hosts]
  )
  const counts = useMemo(() => {
    const c = { active: 0, noAddress: 0, unchecked: 0 }
    for (const h of all) c[h.status] += 1
    return c
  }, [all])
  const list = filter === 'active' ? all.filter((h) => h.status === 'active') : all

  const pct = progress && progress.total > 0 ? Math.round((progress.scanned / progress.total) * 100) : 0
  const canStart = domain.trim().length > 0 && (useCrtSh || useBruteforce) && !running
  const done = !running && progress?.done

  const resolverOptions: { value: SubdomainResolver; label: string }[] = [
    { value: 'cloudflare', label: t('subdomains.dnsCloudflare') },
    { value: 'google', label: t('subdomains.dnsGoogle') },
    { value: 'system', label: t('subdomains.dnsSystem') }
  ]

  const phaseLabel = (): string => {
    if (!progress) return ''
    if (progress.phase === 'crtsh') return t('subdomains.phaseCrtSh')
    if (progress.phase === 'dns') return t('subdomains.phaseDns')
    if (progress.phase === 'retry') return t('subdomains.phaseRetry', { n: progress.round ?? 1 })
    return t('subdomains.phaseDone')
  }

  const statusCell = (h: SubdomainHost): JSX.Element => {
    if (h.status === 'active') return <span className="text-muted tabular-nums">{h.ips.join(', ')}</span>
    if (h.status === 'noAddress') return <span className="text-muted/70 font-sans text-xs">{t('subdomains.statusNoAddress')}</span>
    return <span className="text-warn font-sans text-xs">{t('subdomains.statusUnchecked')}</span>
  }

  return (
    <PageContainer maxWidth="max-w-5xl">
      <PageHeader icon={ListTree} title={t('nav.subdomains')} />

      <div className="flex gap-2 mb-4">
        <Input
          value={domain}
          onChange={(e) => setDomain(e.target.value)}
          onKeyDown={(e) => e.key === 'Enter' && canStart && void start()}
          placeholder={t('subdomains.domainPlaceholder')}
          disabled={running}
          spellCheck={false}
        />
        {!running ? (
          <Button variant="primary" onClick={() => void start()} disabled={!canStart}>
            <Play size={16} />
            {t('subdomains.start')}
          </Button>
        ) : (
          <Button variant="danger" onClick={() => void cancel()}>
            <Square size={16} />
            {t('subdomains.stop')}
          </Button>
        )}
      </div>

      <div className="flex flex-wrap items-center gap-x-6 gap-y-3 mb-4">
        <label className="flex items-center gap-2 text-sm cursor-pointer">
          <Toggle checked={useCrtSh} onChange={setUseCrtSh} label={t('subdomains.sourceCrtSh')} />
          {t('subdomains.sourceCrtSh')}
        </label>
        <label className="flex items-center gap-2 text-sm cursor-pointer">
          <Toggle checked={useBruteforce} onChange={setUseBruteforce} label={t('subdomains.sourceBruteforce')} />
          {t('subdomains.sourceBruteforce')}
        </label>
        <div className="flex items-center gap-2 text-sm sm:ml-auto" title={t('subdomains.dnsHint')}>
          <span className="text-muted">{t('subdomains.dnsLabel')}</span>
          <div className="w-52">
            <Select
              size="sm"
              aria-label={t('subdomains.dnsLabel')}
              value={resolver}
              onChange={setResolver}
              options={resolverOptions}
              disabled={running}
            />
          </div>
        </div>
      </div>

      <div className="mb-5">
        <Input
          value={extraWords}
          onChange={(e) => setExtraWords(e.target.value)}
          placeholder={t('subdomains.extraWordsPlaceholder')}
          disabled={running}
          className="text-xs"
          spellCheck={false}
        />
        <p className="text-[11px] text-muted mt-1">{t('subdomains.extraWordsHint')}</p>
      </div>

      {startError && (
        <Banner tone="danger" className="mb-4">
          {startError}
        </Banner>
      )}

      {crtShError && (
        <Banner tone="warn" title={t('subdomains.crtShErrorTitle')} className="mb-4">
          {crtShError}
        </Banner>
      )}

      {done && (progress?.unchecked ?? 0) > 0 && (
        <Banner tone="warn" title={t('subdomains.uncheckedTitle', { n: progress?.unchecked })} className="mb-4">
          {resolver === 'system' ? (
            <span className="inline-flex flex-wrap items-center gap-2">
              {t('subdomains.uncheckedSystem')}
              <Button size="sm" variant="secondary" onClick={() => setResolver('cloudflare')}>
                {t('subdomains.useCloudflare')}
              </Button>
            </span>
          ) : (
            t('subdomains.uncheckedPublic')
          )}
        </Banner>
      )}

      {done && progress?.wildcardIps && (
        <Banner tone="info" title={t('subdomains.wildcardTitle')} className="mb-4">
          {t('subdomains.wildcardBody', {
            domain: progress.target ?? domain.trim(),
            ips: progress.wildcardIps.slice(0, 4).join(', ') + (progress.wildcardIps.length > 4 ? '…' : ''),
            n: progress.wildcardHidden ?? 0
          })}
        </Banner>
      )}

      {progress && (
        <div className="mb-4">
          <div className="flex items-center justify-between text-xs text-muted mb-1">
            <span>
              {phaseLabel()}
              {' · '}
              {t('subdomains.found')}: <span className="font-mono tabular-nums">{progress.found}</span>
            </span>
            {progress.total > 0 && !progress.done && <span className="font-mono tabular-nums">{pct}%</span>}
          </div>
          <ProgressBar fraction={progress.done ? 1 : progress.total > 0 ? pct / 100 : 0} />
        </div>
      )}

      {all.length > 0 && (
        <>
          <div className="flex flex-wrap items-center gap-3 mb-3">
            <PillGroup>
              <Pill active={filter === 'all'} onClick={() => setFilter('all')}>
                {t('subdomains.filterAll')} · {all.length}
              </Pill>
              <Pill active={filter === 'active'} onClick={() => setFilter('active')}>
                {t('subdomains.filterActive')} · {counts.active}
              </Pill>
            </PillGroup>
            {(counts.noAddress > 0 || counts.unchecked > 0) && (
              <span className="text-[11px] text-muted">
                {counts.noAddress > 0 && t('subdomains.countNoAddress', { n: counts.noAddress })}
                {counts.noAddress > 0 && counts.unchecked > 0 && ' · '}
                {counts.unchecked > 0 && <span className="text-warn">{t('subdomains.countUnchecked', { n: counts.unchecked })}</span>}
              </span>
            )}
            <span className="ml-auto">
              <ExportButtons
                name={`subdomains-${fileSafe(progress?.target ?? domain.trim())}`}
                header={['Subdomain', 'IPs', 'Status', 'Source']}
                rows={() => list.map((h) => [h.subdomain, h.ips.join(' '), h.status, h.source])}
                json={() => list.map(({ subdomain, ips, status, source }) => ({ subdomain, ips, status, source }))}
              />
            </span>
          </div>

          <TableShell>
            <Table>
              <THead>
                <tr>
                  <TH>{t('subdomains.colSubdomain')}</TH>
                  <TH>{t('subdomains.colIps')}</TH>
                  <TH>{t('subdomains.colSource')}</TH>
                  <TH className="w-10" />
                </tr>
              </THead>
              <tbody className="font-mono">
                {list.map((h) => (
                  <TR key={h.subdomain}>
                    <TD className={h.status === 'active' ? undefined : 'text-muted'}>{h.subdomain}</TD>
                    <TD>{statusCell(h)}</TD>
                    <TD>
                      <Badge tone={h.source === 'crtsh' ? 'accent' : 'neutral'}>
                        {h.source === 'crtsh' ? t('subdomains.sourceCrtShShort') : t('subdomains.sourceBruteforceShort')}
                      </Badge>
                    </TD>
                    <TD>
                      <CopyButton value={h.subdomain} />
                    </TD>
                  </TR>
                ))}
              </tbody>
            </Table>
          </TableShell>
        </>
      )}

      {done && all.length === 0 && (
        <EmptyState icon={ListTree} title={t('subdomains.nothingFound')} />
      )}
    </PageContainer>
  )
}
