import { getCurrentWindow } from "@tauri-apps/api/window";
import { Minus, Square, X } from "lucide-react";

export function TitleBar({ subtitle }: { subtitle?: string }) {
  const appWindow = getCurrentWindow();

  return (
    <div
      data-tauri-drag-region
      onDoubleClick={() => void appWindow.toggleMaximize()}
      className="flex h-9 shrink-0 items-center justify-between border-b border-[var(--border-hairline)] bg-[var(--surface-rail)] pl-3.5 pr-1 select-none"
    >
      {/* Obsidian + Super Earth Gold Tactical Brand Mark */}
      <div data-tauri-drag-region className="flex items-center gap-2 pointer-events-none">
        <div className="flex h-5 w-5 items-center justify-center rounded-md bg-[#18181b] text-[9.5px] font-extrabold tracking-tight text-[#f5c518] ring-1 ring-inset ring-[#f5c518]/30">
          H2
        </div>
        <span className="text-xs font-semibold tracking-[-0.015em] text-[var(--text-primary)]">
          HD2MM
        </span>
        {subtitle && (
          <span className="text-[11px] text-[var(--text-muted)]">· {subtitle}</span>
        )}
      </div>

      {/* Minimalist Win11 Window Controls */}
      <div className="flex h-full items-center">
        <button
          type="button"
          onClick={() => void appWindow.minimize()}
          className="flex h-7 w-10 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)] cursor-pointer"
          aria-label="最小化"
        >
          <Minus className="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          onClick={() => void appWindow.toggleMaximize()}
          className="flex h-7 w-10 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)] cursor-pointer"
          aria-label="最大化"
        >
          <Square className="h-3 w-3" />
        </button>
        <button
          type="button"
          onClick={() => void appWindow.close()}
          className="flex h-7 w-10 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-rose-600 hover:text-white cursor-pointer"
          aria-label="关闭"
        >
          <X className="h-3.5 w-3.5" />
        </button>
      </div>
    </div>
  );
}
