/** Мониторинг доступности (src-tauri/src/commands/monitor.rs). */

export type MonitorKind = 'ping' | 'tcp' | 'http'
export type Health = 'unknown' | 'up' | 'down' | 'paused'

export interface MonitorTarget {
  /** Пусто — создать новую цель. */
  id: string
  name: string
  kind: MonitorKind
  /** Хост (ping/tcp) или URL (http). */
  target: string
  port?: number
  intervalSec: number
  timeoutMs: number
  enabled: boolean
  /** HTTP: подстрока, которая должна быть в ответе. */
  keyword?: string
}

export interface MonitorSample {
  ts: number
  ok: boolean
  ms?: number
  error?: string
  code?: number
}

export interface MonitorStateChange {
  ts: number
  health: Health
  error?: string
}

export interface MonitorLive {
  health: Health
  since: number
  failsInRow: number
  checks: number
  failures: number
  history: MonitorSample[]
  events: MonitorStateChange[]
}

export interface MonitorView {
  target: MonitorTarget
  live: MonitorLive
}

export interface MonitorOverview {
  notify: boolean
  monitors: MonitorView[]
}

export interface MonitorAlert {
  id: string
  name: string
  health: Health
  error?: string
}
