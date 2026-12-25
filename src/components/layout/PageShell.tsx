import * as React from "react";
import { cn } from "@/lib/cn";

/**
 * Single source of truth for EVERY top-level page's layout rhythm.
 * Guarantees mathematically identical header height (52px), horizontal padding,
 * and hairline dividers across Library, Marketplace, Downloads, and Settings.
 */
export function PageShell({
  header,
  headerLeft,
  headerRight,
  subbar,
  footer,
  children,
  className,
}: {
  header?: React.ReactNode;
  headerLeft?: React.ReactNode;
  headerRight?: React.ReactNode;
  subbar?: React.ReactNode;
  footer?: React.ReactNode;
  children: React.ReactNode;
  className?: string;
}) {
  const usesZones = headerLeft !== undefined || headerRight !== undefined;
  return (
    <div className={cn("flex h-full min-h-0 flex-1 flex-col", className)}>
      <header className="flex h-[52px] shrink-0 items-center justify-between gap-4 border-b border-[var(--border-hairline)] px-5">
        {usesZones ? (
          <>
            <div className="flex min-w-0 flex-1 items-center gap-2.5">{headerLeft}</div>
            {headerRight !== undefined && (
              <div className="flex shrink-0 items-center gap-2">{headerRight}</div>
            )}
          </>
        ) : (
          header
        )}
      </header>
      {subbar && (
        <div className="flex min-h-[40px] shrink-0 items-center gap-2.5 border-b border-[var(--border-hairline)] px-5">
          {subbar}
        </div>
      )}
      <div className="relative flex min-h-0 flex-1 flex-col overflow-hidden">{children}</div>
      {footer && (
        <footer className="flex h-12 shrink-0 items-center justify-between border-t border-[var(--border-hairline)] px-5">
          {footer}
        </footer>
      )}
    </div>
  );
}

export function PageHeaderTitle({
  title,
  badge,
}: {
  title: string;
  badge?: React.ReactNode;
}) {
  return (
    <div className="flex items-center gap-2.5">
      <h1 className="text-[15px] font-semibold tracking-[-0.02em] text-[var(--text-primary)]">
        {title}
      </h1>
      {badge}
    </div>
  );
}

export function SectionGroup({
  title,
  children,
}: {
  title: string;
  children: React.ReactNode;
}) {
  return (
    <section className="space-y-2">
      <h2 className="px-1 text-[11.5px] font-medium tracking-wide text-[var(--text-muted)]">
        {title}
      </h2>
      <div className="space-y-2">{children}</div>
    </section>
  );
}

export function EmptyState({
  icon,
  title,
  description,
  action,
}: {
  icon: React.ReactNode;
  title: string;
  description?: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="flex h-64 flex-col items-center justify-center px-6 text-center">
      <div className="mb-3 flex h-11 w-11 items-center justify-center rounded-2xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] text-[var(--text-muted)]">
        {icon}
      </div>
      <div className="text-[13.5px] font-medium text-[var(--text-primary)]">{title}</div>
      {description && (
        <p className="mt-1 max-w-md text-xs leading-relaxed text-[var(--text-secondary)]">
          {description}
        </p>
      )}
      {action && <div className="mt-4">{action}</div>}
    </div>
  );
}
