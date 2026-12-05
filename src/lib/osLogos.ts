/**
 * Логотипы ОС для карточек SSH-хостов.
 *
 * Иконки — simple-icons (CC0-1.0; торговые марки принадлежат владельцам, логотип
 * используется только чтобы обозначить ОС сервера). Импортируются поимённо, в сборку
 * попадают только перечисленные. Логотипов Windows/Microsoft в simple-icons нет —
 * для Windows-серверов во фронте используется нейтральный значок окна.
 *
 * Ключи — идентификаторы, которые бэкенд возвращает в `osId`
 * (src-tauri/src/commands/ssh.rs → KNOWN_OS).
 */
import {
  siAlmalinux,
  siAlpinelinux,
  siApple,
  siArchlinux,
  siAstra,
  siCentos,
  siDebian,
  siDeepin,
  siElementary,
  siEndeavouros,
  siFedora,
  siFreebsd,
  siGentoo,
  siKalilinux,
  siKubuntu,
  siLinux,
  siLinuxmint,
  siManjaro,
  siNixos,
  siOpenbsd,
  siOpensuse,
  siOpenwrt,
  siPopos,
  siRaspberrypi,
  siRedhat,
  siRockylinux,
  siSlackware,
  siSuse,
  siUbuntu,
  siVoidlinux,
  siZorin,
  type SimpleIcon
} from 'simple-icons'

const BY_ID: Record<string, SimpleIcon> = {
  ubuntu: siUbuntu,
  kubuntu: siKubuntu,
  debian: siDebian,
  centos: siCentos,
  fedora: siFedora,
  arch: siArchlinux,
  alpine: siAlpinelinux,
  rhel: siRedhat,
  rocky: siRockylinux,
  almalinux: siAlmalinux,
  opensuse: siOpensuse,
  sles: siSuse,
  linuxmint: siLinuxmint,
  manjaro: siManjaro,
  kali: siKalilinux,
  raspbian: siRaspberrypi,
  gentoo: siGentoo,
  nixos: siNixos,
  pop: siPopos,
  elementary: siElementary,
  zorin: siZorin,
  void: siVoidlinux,
  slackware: siSlackware,
  endeavouros: siEndeavouros,
  deepin: siDeepin,
  astra: siAstra,
  openwrt: siOpenwrt,
  freebsd: siFreebsd,
  openbsd: siOpenbsd,
  // Логотип «macOS» в simple-icons — надпись, в плитке 22px нечитаема; знак Apple узнаётся сразу.
  macos: siApple,
  linux: siLinux
}

export interface OsLogo {
  title: string
  /** SVG-путь в системе координат 24×24 (`null` — нейтральный значок). */
  path: string | null
  /** Фон плитки. */
  background: string
  /** Цвет значка — контрастный к фону. */
  foreground: string
}

/** Тёмные/чёрные фирменные цвета сливаются с тёмной темой — подменяем графитовым. */
const DARK_FALLBACK = '#3F3F46'

function luminance(hex: string): number {
  const n = parseInt(hex, 16)
  const [r, g, b] = [(n >> 16) & 255, (n >> 8) & 255, n & 255].map((c) => {
    const v = c / 255
    return v <= 0.03928 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4
  })
  return 0.2126 * r + 0.7152 * g + 0.0722 * b
}

export function osLogo(osId: string | undefined): OsLogo | null {
  if (!osId) return null
  if (osId === 'windows') {
    return { title: 'Windows', path: null, background: '#0078D4', foreground: '#FFFFFF' }
  }
  const icon = BY_ID[osId]
  if (!icon) return null
  const lum = luminance(icon.hex)
  const background = lum < 0.02 ? DARK_FALLBACK : `#${icon.hex}`
  const foreground = lum > 0.45 ? '#1F2937' : '#FFFFFF'
  return { title: icon.title, path: icon.path, background, foreground }
}
