import type { ReactNode } from 'react'
import { cn } from './cn'
import { Icon, type IconName } from './Icon'

interface Props {
  icon: IconName
  children: ReactNode
  className?: string
}

export function EmptyState({ icon, children, className }: Props) {
  return (
    <div className={cn('flex flex-col items-center justify-center gap-3 py-16 text-center', className)}>
      <span className="flex size-14 items-center justify-center rounded-full bg-[var(--color-surface-1)] text-[var(--color-ink-2)]">
        <Icon name={icon} size={26} />
      </span>
      <p className="max-w-md text-[var(--color-ink-2)] text-xs leading-relaxed">{children}</p>
    </div>
  )
}
