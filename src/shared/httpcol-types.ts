/** Коллекции и окружения HTTP-инспектора (src-tauri/src/commands/httpcollections.rs). */
import type { RequestDraft } from '@/components/http/model'

export interface SavedRequest {
  id: string
  name: string
  draft: RequestDraft
}

export interface HttpCollection {
  id: string
  name: string
  requests: SavedRequest[]
}

export interface EnvVar {
  key: string
  value: string
  /** Хранится на диске зашифрованным, в интерфейсе скрыт. */
  secret: boolean
  enabled: boolean
}

export interface HttpEnvironment {
  id: string
  name: string
  variables: EnvVar[]
}

export interface CollectionsDoc {
  collections: HttpCollection[]
  environments: HttpEnvironment[]
  activeEnvironment?: string
}
