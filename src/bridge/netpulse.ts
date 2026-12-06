/**
 * Мост renderer <-> Rust. Замена `src/preload/index.ts` Electron-версии.
 *
 * Форма объекта (`window.netpulse.*`) и контракт `IpcResult<T>` сохранены 1:1,
 * поэтому страницы и сторы не меняются — меняется только транспорт:
 *   ipcRenderer.invoke(channel)  →  @tauri-apps/api invoke(command)
 *   ipcRenderer.on(event)        →  событие бэкенда (`app.emit` в Rust) + `listen()`
 *
 * Новое относительно Electron-версии: `ssh.onHostKey` / `ssh.hostKeyDecision`,
 * `ssh.onProfilesChanged` (например, определена ОС сервера — логотип в списке хостов);
 * (подтверждение ключа SSH-сервера, TOFU).
 */
import { invoke, type InvokeArgs } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { AppSettings, IpcError, IpcResult, PlatformInfo, UpdateState } from '@shared/types'
import type { DnsLookupResult, DnsQuery, WhoisQuery, WhoisResult, SslQuery, SslResult } from '@shared/dns-types'
import type {
  ContinuousStartQuery,
  ContinuousTick,
  PortCheckQuery,
  PingResult,
  PortResult
} from '@shared/pingport-types'
import type { LocalSubnet, ScanHostEvent, ScanProgress, ScanQuery } from '@shared/scanner-types'
import type { TraceRouteEvent, TraceSample, TraceStartQuery } from '@shared/trace-types'
import type { NetworkInfo } from '@shared/speedtest-types'
import type { NetAddresses } from '@shared/netinfo-types'
import type {
  SshProfile,
  SshProfilePublic,
  SshConnectQuery,
  SshResizeQuery,
  SshInputQuery,
  SshDataEvent,
  SshStatusEvent,
  SshHostKeyEvent,
  SshHostKeyDecision,
  SftpListQuery,
  SftpListResult,
  SftpDownloadQuery,
  SftpUploadQuery,
  SftpMkdirQuery,
  SftpRenameQuery,
  SftpDeleteQuery,
  SftpProgressEvent,
  LocalListQuery,
  LocalListResult,
  LocalEntry,
  SftpTransferQuery,
  SftpCancelQuery,
  TunnelSpec,
  TunnelStatus,
  TunnelsChangedEvent
} from '@shared/ssh-types'
import type { SubdomainHost, SubdomainProgress, SubdomainQuery } from '@shared/subdomains-types'
import type { PortScanHost, PortScanProgress, PortScanQuery } from '@shared/portscan-types'
import type { LocalPortEntry } from '@shared/localports-types'
import type {
  SshKeyMeta,
  SshKeyGenerateQuery,
  SshKeyImportQuery,
  SshKeyExportResult
} from '@shared/sshkeys-types'
import type { HttpRequestQuery, HttpResponseResult } from '@shared/httpinspect-types'
import type { CollectionsDoc } from '@shared/httpcol-types'
import type {
  DatasetStatus,
  DownloadProgress,
  GeoDataset,
  IpLocationStatus,
  LookupItem,
  LookupQuery,
  RdapInfo
} from '@shared/iplocation-types'
import type { WolDevice, WolResult, WolWakeQuery } from '@shared/wol-types'
import type { MonitorAlert, MonitorOverview, MonitorTarget, MonitorView } from '@shared/monitor-types'

type Unsubscribe = () => void

/** Приводит отказ `invoke()` (сериализованный `AppError` из Rust или строку) к `IpcError`. */
function toIpcError(err: unknown): IpcError {
  if (err && typeof err === 'object' && 'code' in err && 'message' in err) {
    const e = err as IpcError
    return { code: String(e.code), message: String(e.message), details: e.details }
  }
  return { code: 'E_INTERNAL', message: typeof err === 'string' ? err : String(err) }
}

/** Аналог `handle()` из `ipc/handle.ts`: любой вызов → `IpcResult<T>`, без throw. */
async function call<T>(command: string, args?: InvokeArgs): Promise<IpcResult<T>> {
  try {
    return { ok: true, data: await invoke<T>(command, args) }
  } catch (err) {
    return { ok: false, error: toIpcError(err) }
  }
}

/**
 * Аналог `ipcRenderer.on(channel)`: подписка на событие бэкенда (`app.emit` в Rust).
 * `listen()` асинхронный, а прежний контракт — синхронная функция отписки, поэтому
 * отписка, вызванная до готовности подписки, выполняется сразу по её готовности.
 */
function subscribe<T>(event: string, cb: (payload: T) => void): Unsubscribe {
  let unlisten: (() => void) | null = null
  let cancelled = false
  listen<T>(event, (e) => cb(e.payload))
    .then((fn) => {
      if (cancelled) fn()
      else unlisten = fn
    })
    .catch((err: unknown) => console.error(`[bridge] listen(${event}) failed:`, err))
  return () => {
    cancelled = true
    unlisten?.()
    unlisten = null
  }
}

export const netpulse = {
  app: {
    getPlatformInfo: (): Promise<IpcResult<PlatformInfo>> => call('app_get_platform_info'),
    getSettings: (): Promise<IpcResult<AppSettings>> => call('app_get_settings'),
    setSettings: (patch: Partial<AppSettings>): Promise<IpcResult<AppSettings>> =>
      call('app_set_settings', { patch }),
    /** Новое для Tauri-версии: «Сохранить как» + запись файла; `null` — отменено. */
    saveFile: (fileName: string, content: string): Promise<IpcResult<string | null>> =>
      call('app_save_file', { query: { fileName, content } })
  },

  dns: {
    lookup: (query: DnsQuery): Promise<IpcResult<DnsLookupResult>> => call('dns_lookup', { query }),
    whois: (query: WhoisQuery): Promise<IpcResult<WhoisResult>> => call('dns_whois', { query }),
    ssl: (query: SslQuery): Promise<IpcResult<SslResult>> => call('dns_ssl', { query })
  },

  ping: {
    once: (host: string, timeoutMs?: number): Promise<IpcResult<PingResult>> =>
      call('ping_once', { query: { host, timeoutMs } }),
    checkPorts: (query: PortCheckQuery): Promise<IpcResult<PortResult[]>> => call('ping_check_ports', { query }),
    startContinuous: (query: ContinuousStartQuery): Promise<IpcResult<void>> =>
      call('ping_start_continuous', { query }),
    stopContinuous: (sessionId: string): Promise<IpcResult<void>> =>
      call('ping_stop_continuous', { query: { sessionId } }),
    onTick: (cb: (tick: ContinuousTick) => void): Unsubscribe => subscribe('ping:tick', cb)
  },

  scanner: {
    detectSubnet: (): Promise<IpcResult<LocalSubnet | null>> => call('scanner_detect_subnet'),
    start: (query: ScanQuery): Promise<IpcResult<void>> => call('scanner_start', { query }),
    cancel: (sessionId: string): Promise<IpcResult<void>> => call('scanner_cancel', { query: { sessionId } }),
    onHost: (cb: (ev: ScanHostEvent) => void): Unsubscribe => subscribe('scanner:host', cb),
    onProgress: (cb: (ev: ScanProgress) => void): Unsubscribe => subscribe('scanner:progress', cb)
  },

  tracer: {
    start: (query: TraceStartQuery): Promise<IpcResult<void>> => call('tracer_start', { query }),
    stop: (sessionId: string): Promise<IpcResult<void>> => call('tracer_stop', { query: { sessionId } }),
    onRoute: (cb: (ev: TraceRouteEvent) => void): Unsubscribe => subscribe('tracer:route', cb),
    onSample: (cb: (ev: TraceSample) => void): Unsubscribe => subscribe('tracer:sample', cb)
  },

  speedtest: {
    getNetworkInfo: (): Promise<IpcResult<NetworkInfo>> => call('speedtest_get_network_info')
  },

  netinfo: {
    getAddresses: (): Promise<IpcResult<NetAddresses>> => call('netinfo_get_addresses')
  },

  updater: {
    getState: (): Promise<IpcResult<UpdateState>> => call('updater_get_state'),
    check: (): Promise<IpcResult<void>> => call('updater_check'),
    // Как в исходнике: обе кнопки просто открывают страницу релиза — пользователь скачивает сам.
    download: (): Promise<IpcResult<void>> => call('updater_open_releases'),
    quitAndInstall: (): Promise<IpcResult<void>> => call('updater_open_releases'),
    onState: (cb: (state: UpdateState) => void): Unsubscribe => subscribe('updater:state', cb)
  },

  ssh: {
    listProfiles: (): Promise<IpcResult<SshProfilePublic[]>> => call('ssh_list_profiles'),
    saveProfile: (profile: SshProfile): Promise<IpcResult<SshProfilePublic>> =>
      call('ssh_save_profile', { query: profile }),
    deleteProfile: (id: string): Promise<IpcResult<void>> => call('ssh_delete_profile', { query: { id } }),
    connect: (query: SshConnectQuery): Promise<IpcResult<void>> => call('ssh_connect', { query }),
    disconnect: (sessionId: string): Promise<IpcResult<void>> => call('ssh_disconnect', { query: { sessionId } }),
    input: (query: SshInputQuery): Promise<IpcResult<void>> => call('ssh_input', { query }),
    resize: (query: SshResizeQuery): Promise<IpcResult<void>> => call('ssh_resize', { query }),
    onData: (cb: (ev: SshDataEvent) => void): Unsubscribe => subscribe('ssh:data', cb),
    onStatus: (cb: (ev: SshStatusEvent) => void): Unsubscribe => subscribe('ssh:status', cb),
    /** Новый для Tauri-версии: запрос подтверждения ключа сервера (TOFU). */
    onHostKey: (cb: (ev: SshHostKeyEvent) => void): Unsubscribe => subscribe('ssh:hostkey', cb),
    /** Бэкенд изменил профили (например, определил ОС сервера) — перечитать список. */
    onProfilesChanged: (cb: () => void): Unsubscribe => subscribe('ssh:profiles-changed', cb),
    /** Ответ на `onHostKey`; `false` в data — запрос уже неактуален. */
    hostKeyDecision: (query: SshHostKeyDecision): Promise<IpcResult<boolean>> =>
      call('ssh_hostkey_decision', { query }),
    /** Новое для Tauri-версии: SSH-туннели (-L / -R / SOCKS). */
    saveTunnels: (profileId: string, tunnels: TunnelSpec[]): Promise<IpcResult<SshProfilePublic>> =>
      call('ssh_save_tunnels', { query: { profileId, tunnels } }),
    tunnelStart: (sessionId: string, spec: TunnelSpec): Promise<IpcResult<TunnelStatus>> =>
      call('ssh_tunnel_start', { query: { sessionId, spec } }),
    tunnelStop: (sessionId: string, tunnelId: string): Promise<IpcResult<boolean>> =>
      call('ssh_tunnel_stop', { query: { sessionId, tunnelId } }),
    tunnelList: (sessionId: string): Promise<IpcResult<TunnelStatus[]>> => call('ssh_tunnel_list', { query: { sessionId } }),
    onTunnels: (cb: (ev: TunnelsChangedEvent) => void): Unsubscribe => subscribe('ssh:tunnels', cb)
  },

  sftp: {
    open: (sessionId: string): Promise<IpcResult<void>> => call('sftp_open', { query: { sessionId } }),
    close: (sessionId: string): Promise<IpcResult<void>> => call('sftp_close', { query: { sessionId } }),
    list: (query: SftpListQuery): Promise<IpcResult<SftpListResult>> => call('sftp_list', { query }),
    download: (query: SftpDownloadQuery): Promise<IpcResult<void>> => call('sftp_download', { query }),
    upload: (query: SftpUploadQuery): Promise<IpcResult<void>> => call('sftp_upload', { query }),
    mkdir: (query: SftpMkdirQuery): Promise<IpcResult<void>> => call('sftp_mkdir', { query }),
    rename: (query: SftpRenameQuery): Promise<IpcResult<void>> => call('sftp_rename', { query }),
    delete: (query: SftpDeleteQuery): Promise<IpcResult<void>> => call('sftp_delete', { query }),
    localList: (query: LocalListQuery & { getHome?: boolean }): Promise<IpcResult<LocalListResult>> =>
      call('sftp_local_list', { query }),
    /** Новые для Tauri-версии: домашняя папка на сервере и операции в локальной панели. */
    realpath: (sessionId: string, remotePath: string): Promise<IpcResult<string>> =>
      call('sftp_realpath', { query: { sessionId, remotePath } }),
    localStat: (path: string): Promise<IpcResult<LocalEntry>> => call('sftp_local_stat', { query: { path } }),
    localMkdir: (path: string): Promise<IpcResult<void>> => call('sftp_local_mkdir', { query: { path } }),
    localRename: (oldPath: string, newPath: string): Promise<IpcResult<void>> =>
      call('sftp_local_rename', { query: { oldPath, newPath } }),
    /** В корзину ОС, не безвозвратно. */
    localDelete: (path: string): Promise<IpcResult<void>> => call('sftp_local_delete', { query: { path } }),
    transferToRemote: (query: SftpTransferQuery): Promise<IpcResult<void>> =>
      call('sftp_transfer_to_remote', { query }),
    transferToLocal: (query: SftpTransferQuery): Promise<IpcResult<void>> =>
      call('sftp_transfer_to_local', { query }),
    cancelTransfer: (query: SftpCancelQuery): Promise<IpcResult<boolean>> =>
      call('sftp_cancel_transfer', { query }),
    onProgress: (cb: (ev: SftpProgressEvent) => void): Unsubscribe => subscribe('sftp:progress', cb)
  },

  subdomains: {
    start: (query: SubdomainQuery): Promise<IpcResult<void>> => call('subdomains_start', { query }),
    cancel: (sessionId: string): Promise<IpcResult<void>> =>
      call('subdomains_cancel', { query: { sessionId } }),
    onHost: (cb: (ev: SubdomainHost) => void): Unsubscribe => subscribe('subdomains:host', cb),
    onProgress: (cb: (ev: SubdomainProgress) => void): Unsubscribe => subscribe('subdomains:progress', cb)
  },

  portscan: {
    start: (query: PortScanQuery): Promise<IpcResult<void>> => call('portscan_start', { query }),
    cancel: (sessionId: string): Promise<IpcResult<void>> => call('portscan_cancel', { query: { sessionId } }),
    onHost: (cb: (ev: PortScanHost) => void): Unsubscribe => subscribe('portscan:host', cb),
    onProgress: (cb: (ev: PortScanProgress) => void): Unsubscribe => subscribe('portscan:progress', cb)
  },

  localports: {
    list: (): Promise<IpcResult<LocalPortEntry[]>> => call('localports_list')
  },

  sshkeys: {
    list: (): Promise<IpcResult<SshKeyMeta[]>> => call('sshkeys_list'),
    generate: (query: SshKeyGenerateQuery): Promise<IpcResult<SshKeyMeta>> => call('sshkeys_generate', { query }),
    import: (query: SshKeyImportQuery): Promise<IpcResult<SshKeyMeta>> => call('sshkeys_import', { query }),
    delete: (id: string): Promise<IpcResult<void>> => call('sshkeys_delete', { query: { id } }),
    export: (id: string): Promise<IpcResult<SshKeyExportResult>> => call('sshkeys_export', { query: { id } })
  },

  httpinspect: {
    send: (query: HttpRequestQuery): Promise<IpcResult<HttpResponseResult>> =>
      call('httpinspect_send', { query }),
    /** Новое для Tauri-версии: отменить запрос в полёте; `false` — он уже завершился. */
    cancel: (requestId: string): Promise<IpcResult<boolean>> => call('httpinspect_cancel', { query: { requestId } }),
    /** Коллекции и окружения (секреты на диске зашифрованы бэкендом). */
    loadCollections: (): Promise<IpcResult<CollectionsDoc>> => call('httpcol_load'),
    saveCollections: (doc: CollectionsDoc): Promise<IpcResult<CollectionsDoc>> => call('httpcol_save', { query: doc })
  },

  /** Новое для Tauri-версии: IP-локация по офлайн-базам DB-IP + RDAP. */
  iplocation: {
    status: (): Promise<IpcResult<IpLocationStatus>> => call('iplocation_status'),
    lookup: (query: LookupQuery): Promise<IpcResult<LookupItem[]>> => call('iplocation_lookup', { query }),
    download: (dataset: GeoDataset): Promise<IpcResult<DatasetStatus>> =>
      call('iplocation_download', { query: { dataset } }),
    cancelDownload: (): Promise<IpcResult<boolean>> => call('iplocation_cancel_download'),
    delete: (dataset: GeoDataset): Promise<IpcResult<DatasetStatus>> => call('iplocation_delete', { query: { dataset } }),
    rdap: (ip: string): Promise<IpcResult<RdapInfo>> => call('iplocation_rdap', { query: { ip } }),
    openMap: (lat: number, lon: number): Promise<IpcResult<void>> => call('iplocation_open_map', { query: { lat, lon } }),
    onProgress: (cb: (p: DownloadProgress) => void): Unsubscribe => subscribe('iplocation:progress', cb)
  },

  /** Новое для Tauri-версии: мониторинг доступности (ping / TCP / HTTP). */
  monitor: {
    list: (): Promise<IpcResult<MonitorOverview>> => call('monitor_list'),
    save: (target: MonitorTarget): Promise<IpcResult<MonitorView>> => call('monitor_save', { query: target }),
    delete: (id: string): Promise<IpcResult<void>> => call('monitor_delete', { query: { id } }),
    setEnabled: (id: string, enabled: boolean): Promise<IpcResult<MonitorView>> =>
      call('monitor_set_enabled', { query: { id, enabled } }),
    checkNow: (id: string): Promise<IpcResult<MonitorView>> => call('monitor_check_now', { query: { id } }),
    setNotify: (notify: boolean): Promise<IpcResult<boolean>> => call('monitor_set_notify', { query: { notify } }),
    onUpdate: (cb: (v: MonitorView) => void): Unsubscribe => subscribe('monitor:update', cb),
    onAlert: (cb: (a: MonitorAlert) => void): Unsubscribe => subscribe('monitor:alert', cb)
  },

  /** Новое для Tauri-версии: Wake-on-LAN. */
  wol: {
    list: (): Promise<IpcResult<WolDevice[]>> => call('wol_list'),
    save: (device: WolDevice): Promise<IpcResult<WolDevice>> => call('wol_save', { query: device }),
    delete: (id: string): Promise<IpcResult<void>> => call('wol_delete', { query: { id } }),
    wake: (query: WolWakeQuery): Promise<IpcResult<WolResult>> => call('wol_wake', { query })
  }
}

export type NetPulseApi = typeof netpulse
