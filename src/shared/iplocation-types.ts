/** IP-локация: офлайн-базы DB-IP Lite + RDAP (см. src-tauri/src/commands/iplocation.rs). */

export type GeoDataset = 'country' | 'city' | 'asn'

export interface DatasetStatus {
  id: GeoDataset
  installed: boolean
  sizeBytes: number
  /** Время сборки базы, секунды Unix. */
  buildEpoch?: number
}

export interface IpLocationStatus {
  datasets: DatasetStatus[]
  downloading?: GeoDataset
}

export interface DownloadProgress {
  dataset: GeoDataset
  received: number
  total?: number
}

export interface LocalName {
  en?: string
  ru?: string
}

export interface GeoInfo {
  countryCode?: string
  country?: LocalName
  continentCode?: string
  region?: LocalName
  city?: LocalName
  latitude?: number
  longitude?: number
  inEu?: boolean
  network?: string
  precision: 'city' | 'country'
}

export interface AsnInfo {
  number: number
  organization?: string
  network?: string
}

export type IpScope =
  | 'public'
  | 'private'
  | 'loopback'
  | 'link-local'
  | 'cgnat'
  | 'multicast'
  | 'broadcast'
  | 'documentation'
  | 'benchmark'
  | 'reserved'
  | 'unspecified'

export interface IpInfo {
  ip: string
  version: 4 | 6
  scope: IpScope
  ptr?: string
  geo?: GeoInfo
  asn?: AsnInfo
}

export interface LookupItem {
  input: string
  host?: string
  ips: IpInfo[]
  error?: string
}

export interface LookupQuery {
  targets: string[]
  ptr?: boolean
}

export interface RdapInfo {
  registry?: string
  handle?: string
  name?: string
  kind?: string
  country?: string
  range?: string
  cidrs: string[]
  organization?: string
  address?: string
  abuseEmail?: string
  registered?: string
  updated?: string
  remarks: string[]
  source: string
}
