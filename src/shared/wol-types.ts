/** Wake-on-LAN (src-tauri/src/commands/wol.rs). */
export interface WolDevice {
  /** Пусто — новое устройство. */
  id: string
  name: string
  mac: string
  /** Пусто — все локальные сети. */
  broadcast?: string
  port: number
  lastSentAt?: number
}

export interface WolResult {
  mac: string
  sentTo: string[]
}

export interface WolWakeQuery {
  id?: string
  mac?: string
  broadcast?: string
  port?: number
}
