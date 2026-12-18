import type { ReactNode } from 'react'
import { cn } from './cn'

interface Props {
  title: string
  fluid?: boolean
  actions?: ReactNode
  children: ReactNode
}

export function Page({ title, fluid = false, actions, children }: Props) {
  return (
    <div className={cn('w-full space-y-6 px-6 py-6', fluid ? '' : 'mx-auto max-w-2xl')}>
      <header className="flex flex-wrap items-center justify-between gap-3">
        <h2 className="font-semibold text-[var(--color-ink-0)] text-base">{title}</h2>
        {actions}
      </header>
      {children}
    </div>
  )
}
