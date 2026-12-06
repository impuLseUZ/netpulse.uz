import { useCallback, useEffect, useId, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import { createPortal } from 'react-dom'
import { Check, ChevronDown } from 'lucide-react'
import { cn } from '@/lib/cn'

/**
 * Выпадающий список в стиле приложения вместо нативного `<select>`: список
 * нативного select рисует Windows/WebView2 (серый, без темы и скруглений).
 *
 * Поведение как у listbox по WAI-ARIA: фокус остаётся на кнопке, активный пункт —
 * `aria-activedescendant`; ↑/↓/Home/End, Enter/Space, Escape, Tab, поиск по
 * первым буквам. Список — в портале с `position: fixed`, поэтому не обрезается
 * модальным окном и разворачивается вверх, если снизу мало места.
 */

export interface SelectOption<T extends string | number> {
  value: T
  label: ReactNode
  /** Текст для поиска по буквам, если `label` — не строка. */
  text?: string
  /** Дополнительный класс пункта (например, цвет HTTP-метода). */
  className?: string
}

const MAX_LIST_HEIGHT = 280
const GAP = 4
const EDGE = 8

export function Select<T extends string | number>({
  value,
  onChange,
  options,
  size = 'md',
  variant = 'field',
  className,
  listClassName,
  mono,
  disabled,
  renderValue,
  'aria-label': ariaLabel,
  id
}: {
  value: T
  onChange: (v: T) => void
  options: SelectOption<T>[]
  /** sm — h-8 и text-xs, md — h-9 и text-sm. */
  size?: 'sm' | 'md'
  /** field — обычное поле с рамкой; bare — без рамки и фона, для встраивания в составные поля. */
  variant?: 'field' | 'bare'
  className?: string
  listClassName?: string
  mono?: boolean
  disabled?: boolean
  /** Свой вид выбранного значения в кнопке. */
  renderValue?: (o: SelectOption<T> | undefined) => ReactNode
  'aria-label'?: string
  id?: string
}): JSX.Element {
  const [open, setOpen] = useState(false)
  const [active, setActive] = useState(-1)
  const [pos, setPos] = useState<{ left: number; top: number; width: number; maxHeight: number; up: boolean } | null>(null)
  const triggerRef = useRef<HTMLButtonElement>(null)
  const listRef = useRef<HTMLUListElement>(null)
  const typeahead = useRef<{ text: string; at: number }>({ text: '', at: 0 })
  const baseId = useId()
  const listId = `${baseId}-list`
  const selectedIndex = options.findIndex((o) => o.value === value)
  const selected = options[selectedIndex]

  const place = useCallback(() => {
    const el = triggerRef.current
    if (!el) return
    const r = el.getBoundingClientRect()
    const below = window.innerHeight - r.bottom - GAP - EDGE
    const above = r.top - GAP - EDGE
    const wanted = Math.min(MAX_LIST_HEIGHT, options.length * 32 + 8)
    const up = below < wanted && above > below
    const maxHeight = Math.max(80, Math.min(MAX_LIST_HEIGHT, up ? above : below))
    const width = Math.max(r.width, 120)
    const left = Math.min(Math.max(EDGE, r.left), window.innerWidth - width - EDGE)
    setPos({ left, top: up ? r.top - GAP : r.bottom + GAP, width, maxHeight, up })
  }, [options.length])

  const openList = (index = selectedIndex): void => {
    if (disabled) return
    place()
    setActive(index >= 0 ? index : 0)
    setOpen(true)
  }

  const close = (focus = true): void => {
    setOpen(false)
    if (focus) triggerRef.current?.focus()
  }

  const commit = (index: number): void => {
    const o = options[index]
    if (o && o.value !== value) onChange(o.value)
    close()
  }

  useLayoutEffect(() => {
    if (!open) return
    place()
    const onMove = (e: Event): void => {
      // Прокрутка самого списка не должна его двигать.
      if (listRef.current && e.target instanceof Node && listRef.current.contains(e.target)) return
      place()
    }
    window.addEventListener('resize', place)
    window.addEventListener('scroll', onMove, true)
    return () => {
      window.removeEventListener('resize', place)
      window.removeEventListener('scroll', onMove, true)
    }
  }, [open, place])

  useEffect(() => {
    if (!open) return
    const onDown = (e: MouseEvent): void => {
      const t = e.target as Node
      if (triggerRef.current?.contains(t) || listRef.current?.contains(t)) return
      setOpen(false)
    }
    document.addEventListener('mousedown', onDown)
    return () => document.removeEventListener('mousedown', onDown)
  }, [open])

  useEffect(() => {
    if (!open || active < 0) return
    listRef.current?.querySelector<HTMLElement>(`[data-index="${active}"]`)?.scrollIntoView({ block: 'nearest' })
  }, [open, active])

  const findByText = (key: string): number => {
    const now = Date.now()
    const ta = typeahead.current
    ta.text = now - ta.at > 700 ? key : ta.text + key
    ta.at = now
    const needle = ta.text.toLowerCase()
    const label = (o: SelectOption<T>): string => (o.text ?? (typeof o.label === 'string' ? o.label : String(o.value))).toLowerCase()
    const n = options.length
    const from = Math.max(0, open ? active : selectedIndex)
    // Первая буква — следующий подходящий пункт; набор слова — продолжаем с текущего.
    const start = ta.text.length > 1 ? from : from + 1
    for (let i = 0; i < n; i++) {
      const idx = (start + i) % n
      if (label(options[idx]).startsWith(needle)) return idx
    }
    return -1
  }

  const onKeyDown = (e: KeyboardEvent<HTMLButtonElement>): void => {
    const last = options.length - 1
    switch (e.key) {
      case 'ArrowDown':
      case 'ArrowUp': {
        e.preventDefault()
        if (!open) {
          openList()
          return
        }
        const step = e.key === 'ArrowDown' ? 1 : -1
        setActive((a) => Math.min(last, Math.max(0, a + step)))
        return
      }
      case 'Home':
      case 'End':
        if (!open) return
        e.preventDefault()
        setActive(e.key === 'Home' ? 0 : last)
        return
      case 'Enter':
      case ' ':
        e.preventDefault()
        if (open) commit(active)
        else openList()
        return
      case 'Escape':
        if (!open) return
        // Не даём закрыться модальному окну, в котором стоит список.
        e.preventDefault()
        e.stopPropagation()
        close()
        return
      case 'Tab':
        if (open) setOpen(false)
        return
      default:
        if (e.key.length === 1 && !e.ctrlKey && !e.metaKey && !e.altKey) {
          const idx = findByText(e.key)
          if (idx < 0) return
          if (open) setActive(idx)
          else if (options[idx].value !== value) onChange(options[idx].value)
        }
    }
  }

  const sm = size === 'sm'

  return (
    <>
      <button
        ref={triggerRef}
        id={id}
        type="button"
        role="combobox"
        aria-haspopup="listbox"
        aria-expanded={open}
        aria-controls={open ? listId : undefined}
        aria-activedescendant={open && active >= 0 ? `${listId}-${active}` : undefined}
        aria-label={ariaLabel}
        disabled={disabled}
        onClick={() => (open ? close() : openList())}
        onKeyDown={onKeyDown}
        className={cn(
          'group inline-flex items-center gap-1.5 text-left outline-none transition-colors duration-150 disabled:opacity-50 disabled:cursor-not-allowed',
          sm ? 'text-xs' : 'text-sm',
          variant === 'field' && 'w-full rounded-control bg-surface-2 border px-2.5',
          variant === 'field' && (sm ? 'h-8' : 'h-9'),
          variant === 'field' &&
            (open ? 'border-accent shadow-focus-ring' : 'border-border hover:border-border-strong focus-visible:border-accent focus-visible:shadow-focus-ring'),
          // Без скругления: внешний контейнер задаёт форму; padding переопределяется pl-/pr-.
          variant === 'bare' && 'h-full bg-transparent px-1.5 focus-visible:bg-surface-3',
          mono && 'font-mono tabular-nums',
          className
        )}
      >
        <span className={cn('flex-1 min-w-0 truncate', !selected && 'text-muted')}>
          {renderValue ? renderValue(selected) : selected?.label ?? '—'}
        </span>
        <ChevronDown
          size={sm ? 13 : 14}
          aria-hidden
          className={cn('shrink-0 text-muted transition-transform duration-150 ease-out group-hover:text-fg', open && 'rotate-180 text-fg')}
        />
      </button>
      {open &&
        pos &&
        createPortal(
          <ul
            ref={listRef}
            id={listId}
            role="listbox"
            aria-label={ariaLabel}
            tabIndex={-1}
            onMouseDown={(e) => e.preventDefault()}
            style={{
              left: pos.left,
              top: pos.top,
              minWidth: pos.width,
              maxHeight: pos.maxHeight,
              transform: pos.up ? 'translateY(-100%)' : undefined
            }}
            className={cn(
              'fixed z-[60] overflow-y-auto overscroll-contain p-1 rounded-control border border-border-strong bg-surface shadow-elevate-2 animate-pop-in',
              sm ? 'text-xs' : 'text-sm',
              mono && 'font-mono tabular-nums',
              listClassName
            )}
          >
            {options.map((o, i) => {
              const isSelected = i === selectedIndex
              const isActive = i === active
              return (
                <li
                  key={String(o.value)}
                  id={`${listId}-${i}`}
                  data-index={i}
                  role="option"
                  aria-selected={isSelected}
                  onMouseEnter={() => setActive(i)}
                  onClick={() => commit(i)}
                  className={cn(
                    'flex items-center gap-2 rounded-[6px] cursor-pointer select-none whitespace-nowrap',
                    sm ? 'h-7 pl-2 pr-2' : 'h-8 pl-2.5 pr-2.5',
                    isActive ? 'bg-surface-3 text-fg' : 'text-fg/85',
                    isSelected && 'font-medium',
                    o.className
                  )}
                >
                  <span className="flex-1 min-w-0 truncate">{o.label}</span>
                  <Check size={13} aria-hidden className={cn('shrink-0 text-accent', !isSelected && 'invisible')} />
                </li>
              )
            })}
          </ul>,
          document.body
        )}
    </>
  )
}
