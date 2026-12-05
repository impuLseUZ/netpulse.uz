/**
 * Контекстное меню у курсора. Закрывается кликом снаружи, Esc, прокруткой;
 * прижимается к краям окна, чтобы не уезжать за экран.
 */
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import type { LucideIcon } from 'lucide-react'

export interface MenuItem {
  label: string
  icon?: LucideIcon
  hint?: string
  danger?: boolean
  disabled?: boolean
  run: () => void
}

export type MenuEntry = MenuItem | 'separator'

export function ContextMenu({ x, y, items, onClose }: { x: number; y: number; items: MenuEntry[]; onClose: () => void }): JSX.Element {
  const ref = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState({ left: x, top: y })

  useLayoutEffect(() => {
    const el = ref.current
    if (!el) return
    const { width, height } = el.getBoundingClientRect()
    setPos({
      left: Math.min(x, window.innerWidth - width - 8),
      top: Math.min(y, window.innerHeight - height - 8)
    })
  }, [x, y])

  useEffect(() => {
    const down = (e: MouseEvent): void => {
      if (ref.current && !ref.current.contains(e.target as Node)) onClose()
    }
    const key = (e: KeyboardEvent): void => {
      if (e.key === 'Escape') onClose()
    }
    document.addEventListener('mousedown', down)
    document.addEventListener('keydown', key)
    window.addEventListener('blur', onClose)
    document.addEventListener('scroll', onClose, true)
    return () => {
      document.removeEventListener('mousedown', down)
      document.removeEventListener('keydown', key)
      window.removeEventListener('blur', onClose)
      document.removeEventListener('scroll', onClose, true)
    }
  }, [onClose])

  return (
    <div
      ref={ref}
      role="menu"
      style={{ left: pos.left, top: pos.top }}
      className="fixed z-50 min-w-[220px] py-1 rounded-card border border-border-strong bg-surface shadow-elevate-2 animate-pop-in"
      onContextMenu={(e) => e.preventDefault()}
    >
      {items.map((it, i) =>
        it === 'separator' ? (
          <div key={`sep-${i}`} className="h-px bg-border my-1 mx-2" />
        ) : (
          <button
            key={it.label}
            role="menuitem"
            type="button"
            disabled={it.disabled}
            onClick={() => {
              onClose()
              it.run()
            }}
            className={[
              'w-full flex items-center gap-2.5 px-3 py-1.5 text-sm text-left transition-colors disabled:opacity-40 disabled:pointer-events-none',
              it.danger ? 'text-danger hover:bg-danger/10' : 'text-fg hover:bg-surface-2'
            ].join(' ')}
          >
            {it.icon ? <it.icon size={14} className={it.danger ? '' : 'text-muted'} /> : <span className="w-3.5" />}
            <span className="flex-1">{it.label}</span>
            {it.hint && <span className="text-[11px] text-muted font-mono">{it.hint}</span>}
          </button>
        )
      )}
    </div>
  )
}
