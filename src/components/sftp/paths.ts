/**
 * Пути двух миров: локальная ФС (Windows `C:\dir` или POSIX `/home/me`) и
 * удалённый сервер (всегда POSIX). На Windows путь `/` в локальной панели —
 * список дисков.
 */

export const isWinPath = (p: string): boolean => /^[A-Za-z]:([\\/]|$)/.test(p) || p.includes('\\')

export function joinLocal(dir: string, name: string): string {
  if (isWinPath(dir)) return dir.replace(/[\\/]+$/, '') + '\\' + name
  return (dir === '/' ? '' : dir.replace(/\/+$/, '')) + '/' + name
}

export function joinRemote(dir: string, name: string): string {
  return (dir === '/' ? '' : dir.replace(/\/+$/, '')) + '/' + name
}

/** Родитель локального пути; у корня диска Windows — `/` (список дисков). */
export function parentLocal(p: string): string {
  if (isWinPath(p)) {
    const trimmed = p.replace(/[\\/]+$/, '')
    if (/^[A-Za-z]:$/.test(trimmed)) return '/'
    const parent = trimmed.replace(/[\\/][^\\/]+$/, '')
    return /^[A-Za-z]:$/.test(parent) ? parent + '\\' : parent
  }
  return parentRemote(p)
}

export function parentRemote(p: string): string {
  if (p === '/' || p === '') return '/'
  return p.replace(/\/+$/, '').replace(/\/[^/]+$/, '') || '/'
}

export function baseName(p: string): string {
  return p.replace(/[\\/]+$/, '').split(/[\\/]/).pop() || p
}

export interface Crumb {
  label: string
  path: string
}

/** Хлебные крошки: первый элемент — корень (`/` или диск Windows). */
export function crumbs(p: string, windowsDrives: boolean): Crumb[] {
  if (isWinPath(p)) {
    const parts = p.split(/[\\/]/).filter(Boolean)
    const out: Crumb[] = windowsDrives ? [{ label: '', path: '/' }] : []
    let acc = ''
    parts.forEach((seg, i) => {
      acc = i === 0 ? seg + '\\' : joinLocal(acc, seg)
      out.push({ label: seg, path: acc })
    })
    return out
  }
  const out: Crumb[] = [{ label: '', path: '/' }]
  let acc = ''
  for (const seg of p.split('/').filter(Boolean)) {
    acc += '/' + seg
    out.push({ label: seg, path: acc })
  }
  return out
}
