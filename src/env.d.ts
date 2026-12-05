import type { NetPulseApi } from './bridge/netpulse'

declare global {
  interface Window {
    netpulse: NetPulseApi
  }
}

export {}
