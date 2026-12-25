import { getCurrentWindow } from "@tauri-apps/api/window";
import { Minus, Search, Square, X } from "lucide-react";
import { useTranslation } from "react-i18next";

const appWindow = getCurrentWindow();

export function TitleBar({
  subtitle,
  onOpenPalette,
  rightSlot,
}: {
  subtitle?: string;
  onOpenPalette?: () => void;
  rightSlot?: React.ReactNode;
}) {
  const { t } = useTranslation();

  return (
    <div
      data-tauri-drag-region
      onDoubleClick={() => void appWindow.toggleMaximize()}
      className="grid h-9 shrink-0 grid-cols-[1fr_auto_1fr] items-center border-b border-[var(--border-hairline)] bg-[var(--surface-rail)] pl-3.5 pr-1 select-none"
    >
      {/* Left compact brand */}
      <div
        data-tauri-drag-region
        className="flex min-w-0 items-center gap-2 justify-self-start pointer-events-none"
      >
        <div className="flex h-5 w-5 shrink-0 items-center justify-center rounded-md bg-[var(--accent-solid)] text-[9.5px] font-extrabold tracking-tight accent-contrast-fg ring-1 ring-inset ring-[var(--accent-border)]">
          H2
        </div>
        <span className="text-xs font-semibold tracking-[-0.015em] text-[var(--text-primary)]">
          HD2MM
        </span>
        {subtitle && (
          <span className="hidden truncate text-[11px] text-[var(--text-muted)] sm:inline">
            · {subtitle}
          </span>
        )}
      </div>

      {/* Center subtle Raycast-style Command Palette trigger */}
      {onOpenPalette ? (
        <button
          type="button"
          onClick={onOpenPalette}
          onDoubleClick={(e) => e.stopPropagation()}
          className="justify-self-center flex h-6.5 w-64 items-center justify-between rounded-md border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-2.5 text-[11px] text-[var(--text-muted)] transition-colors hover:border-[var(--border-strong)] hover:text-[var(--text-primary)] cursor-pointer"
        >
          <span className="inline-flex items-center gap-1.5">
            <Search className="h-3 w-3" />
            {t("titlebar.searchPlaceholder")}
          </span>
          <kbd className="font-mono-code text-[10px]">Ctrl K</kbd>
        </button>
      ) : (
        <div />
      )}

      {/* Right slot + Minimalist Win11 window controls */}
      <div
        className="flex h-full min-w-0 items-center gap-1 justify-self-end"
        onDoubleClick={(e) => e.stopPropagation()}
      >
        {rightSlot}
        <button
          type="button"
          onClick={() => void appWindow.minimize()}
          className="flex h-7 w-9 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)] cursor-pointer"
          aria-label={t("titlebar.minimize")}
        >
          <Minus className="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          onClick={() => void appWindow.toggleMaximize()}
          className="flex h-7 w-9 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)] cursor-pointer"
          aria-label={t("titlebar.maximize")}
        >
          <Square className="h-3 w-3" />
        </button>
        <button
          type="button"
          onClick={() => void appWindow.close()}
          className="flex h-7 w-9 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-rose-600 hover:text-white cursor-pointer"
          aria-label={t("titlebar.close")}
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
