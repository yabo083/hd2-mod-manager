import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import { cn } from "@/lib/cn";

export type ContextMenuSlotId = "primary" | "secondary" | "navigation" | "danger" | (string & {});

export interface ContextMenuItem {
  id: string;
  /** Logical slot for deterministic grouping & automatic hairline dividers between non-empty slots. */
  slot: ContextMenuSlotId;
  label: string;
  shortcut?: string;
  icon?: React.ReactNode;
  danger?: boolean;
  disabled?: boolean;
  onSelect: () => void;
}

export interface OpenContextMenuOptions {
  x: number;
  y: number;
  title?: string;
  items: ContextMenuItem[];
  /** Optional explicit slot order override. Defaults to primary -> secondary -> navigation -> danger. */
  slotOrder?: readonly string[];
}

interface ContextMenuState extends OpenContextMenuOptions {
  open: boolean;
}

interface ContextMenuContextValue {
  openMenu: (opts: OpenContextMenuOptions) => void;
  closeMenu: () => void;
}

const DEFAULT_SLOT_ORDER: readonly string[] = [
  "primary",
  "secondary",
  "navigation",
  "danger",
];

const ContextMenuContext = createContext<ContextMenuContextValue | null>(null);

export function useContextMenu(): ContextMenuContextValue {
  const ctx = useContext(ContextMenuContext);
  if (!ctx) {
    throw new Error("useContextMenu must be used inside ContextMenuProvider");
  }
  return ctx;
}

function isNativeEditableTarget(target: EventTarget | null): boolean {
  if (!(target instanceof Element)) return false;
  return Boolean(
    target.closest(
      'input:not([type="checkbox"]):not([type="radio"]):not([type="range"]):not([type="color"]), textarea, [contenteditable="true"]'
    )
  );
}

/** Group items into ordered non-empty slots so future features can inject actions into any slot cleanly. */
function groupItemsBySlot(
  items: ContextMenuItem[],
  slotOrder: readonly string[] = DEFAULT_SLOT_ORDER
): Array<{ slot: string; items: ContextMenuItem[] }> {
  const map = new Map<string, ContextMenuItem[]>();
  for (const item of items) {
    const list = map.get(item.slot);
    if (list) list.push(item);
    else map.set(item.slot, [item]);
  }
  const ordered: Array<{ slot: string; items: ContextMenuItem[] }> = [];
  const seen = new Set<string>();
  for (const slot of slotOrder) {
    const list = map.get(slot);
    if (list && list.length > 0) {
      ordered.push({ slot, items: list });
      seen.add(slot);
    }
  }
  for (const [slot, list] of map.entries()) {
    if (!seen.has(slot) && list.length > 0) {
      ordered.push({ slot, items: list });
    }
  }
  return ordered;
}

export function ContextMenuProvider({
  children,
  getDefaultItems,
}: {
  children: React.ReactNode;
  /** Fallback global workspace menu items when user right-clicks anywhere not handled by a child. */
  getDefaultItems?: () => ContextMenuItem[];
}) {
  const [menu, setMenu] = useState<ContextMenuState | null>(null);
  const [pos, setPos] = useState<{ left: number; top: number }>({ left: 0, top: 0 });
  const popoverRef = useRef<HTMLDivElement>(null);
  const getDefaultRef = useRef(getDefaultItems);
  getDefaultRef.current = getDefaultItems;

  const closeMenu = useCallback(() => {
    const el = popoverRef.current;
    if (el && "hidePopover" in el) {
      try {
        if (el.matches(":popover-open")) el.hidePopover();
      } catch {
        // ignore if already hidden
      }
    }
    setMenu(null);
  }, []);

  const openMenu = useCallback((opts: OpenContextMenuOptions) => {
    if (opts.items.length === 0) return;
    setPos({ left: opts.x, top: opts.y });
    setMenu({ ...opts, open: true });
  }, []);

  // Global contextmenu takeover: preserve native edit menu inside text inputs, suppress raw
  // browser menu inside modal dialogs without fighting Radix FocusScope/disableOutsidePointerEvents,
  // and open the slot-based workspace menu everywhere else.
  useEffect(() => {
    const onGlobalContextMenu = (e: MouseEvent) => {
      if (e.defaultPrevented) return;
      if (isNativeEditableTarget(e.target)) return;
      e.preventDefault();
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) {
        return;
      }
      const defaults = getDefaultRef.current?.() ?? [];
      if (defaults.length > 0) {
        openMenu({ x: e.clientX, y: e.clientY, items: defaults });
      }
    };
    window.addEventListener("contextmenu", onGlobalContextMenu);
    return () => window.removeEventListener("contextmenu", onGlobalContextMenu);
  }, [openMenu]);

  // Promote to native top-layer Popover, clamp within viewport boundaries, and focus first enabled item
  useLayoutEffect(() => {
    if (!menu?.open) return;
    const el = popoverRef.current;
    if (!el) return;

    if ("showPopover" in el) {
      try {
        if (!el.matches(":popover-open")) {
          el.showPopover();
        }
      } catch {
        // Fallback to fixed z-50 positioning if browser lacks Popover API
      }
    }

    const pad = 8;
    const rect = el.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;
    let left = menu.x;
    let top = menu.y;
    if (left + rect.width + pad > vw) {
      left = Math.max(pad, menu.x - rect.width);
    }
    if (top + rect.height + pad > vh) {
      top = Math.max(pad, menu.y - rect.height);
    }
    left = Math.max(pad, Math.min(left, vw - rect.width - pad));
    top = Math.max(pad, Math.min(top, vh - rect.height - pad));
    setPos({ left, top });

    const firstEnabled = el.querySelector<HTMLButtonElement>(
      'button[role="menuitem"]:not(:disabled)'
    );
    firstEnabled?.focus();
  }, [menu]);

  // Dismiss on outside click, blur, scroll, resize, or Escape; Arrow/Home/End keyboard navigation
  useEffect(() => {
    if (!menu?.open) return;
    const onPointerDown = (e: PointerEvent) => {
      const el = popoverRef.current;
      if (el && !el.contains(e.target as Node)) {
        closeMenu();
      }
    };
    const onKeyDown = (e: KeyboardEvent) => {
      const el = popoverRef.current;
      if (!el) return;
      if (e.key === "Escape" || e.key === "Tab") {
        e.preventDefault();
        closeMenu();
        return;
      }
      const buttons = Array.from(
        el.querySelectorAll<HTMLButtonElement>('button[role="menuitem"]:not(:disabled)')
      );
      if (buttons.length === 0) return;
      const curIdx = buttons.findIndex((b) => b === document.activeElement);
      if (e.key === "ArrowDown") {
        e.preventDefault();
        buttons[(curIdx + 1 + buttons.length) % buttons.length].focus();
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        buttons[(curIdx - 1 + buttons.length) % buttons.length].focus();
      } else if (e.key === "Home") {
        e.preventDefault();
        buttons[0].focus();
      } else if (e.key === "End") {
        e.preventDefault();
        buttons[buttons.length - 1].focus();
      }
    };
    const onDismiss = () => closeMenu();

    window.addEventListener("pointerdown", onPointerDown, true);
    window.addEventListener("keydown", onKeyDown);
    window.addEventListener("blur", onDismiss);
    window.addEventListener("resize", onDismiss);
    window.addEventListener("wheel", onDismiss, { passive: true });
    return () => {
      window.removeEventListener("pointerdown", onPointerDown, true);
      window.removeEventListener("keydown", onKeyDown);
      window.removeEventListener("blur", onDismiss);
      window.removeEventListener("resize", onDismiss);
      window.removeEventListener("wheel", onDismiss);
    };
  }, [menu, closeMenu]);

  const groups = useMemo(
    () => (menu ? groupItemsBySlot(menu.items, menu.slotOrder) : []),
    [menu]
  );

  const ctxValue = useMemo(() => ({ openMenu, closeMenu }), [openMenu, closeMenu]);

  return (
    <ContextMenuContext.Provider value={ctxValue}>
      {children}

      {menu?.open && (
        <div
          ref={popoverRef}
          // Native Popover API for top-layer promotion above dialogs/overlays; manual mode keeps
          // pointer/escape lifecycle deterministic with React state.
          {...({ popover: "manual" } as Record<string, string>)}
          role="menu"
          aria-label={menu.title || "快捷操作菜单"}
          onContextMenu={(e) => e.preventDefault()}
          style={{ left: `${pos.left}px`, top: `${pos.top}px` }}
          className="hd2-context-popover fixed z-[100]"
        >
          <div className="min-w-[210px] max-w-[270px] overflow-hidden rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)]/96 p-1.5 shadow-[0_14px_38px_rgba(0,0,0,0.22)] backdrop-blur-2xl">
            {menu.title && (
              <div className="truncate px-2.5 pt-1 pb-1.5 text-[11px] font-semibold text-[var(--text-muted)] border-b border-[var(--border-hairline)] mb-1">
                {menu.title}
              </div>
            )}

            {groups.map((group, gIdx) => (
              <div key={group.slot}>
                {gIdx > 0 && (
                  <div
                    role="separator"
                    className="my-1 h-px bg-[var(--border-hairline)]"
                  />
                )}
                <div className="space-y-0.5">
                  {group.items.map((item) => (
                    <button
                      key={item.id}
                      type="button"
                      role="menuitem"
                      disabled={item.disabled}
                      onClick={() => {
                        closeMenu();
                        item.onSelect();
                      }}
                      className={cn(
                        "flex h-8 w-full items-center gap-2.5 rounded-lg px-2.5 text-left text-[12.5px] transition-colors outline-none cursor-pointer disabled:pointer-events-none disabled:opacity-40",
                        item.danger
                          ? "text-rose-600 dark:text-rose-400 hover:bg-rose-500/12 focus-visible:bg-rose-500/12"
                          : "text-[var(--text-primary)] hover:bg-[var(--surface-subtle)] focus-visible:bg-[var(--surface-subtle)]"
                      )}
                    >
                      {item.icon && (
                        <span
                          className={cn(
                            "flex h-4 w-4 shrink-0 items-center justify-center",
                            item.danger ? "text-rose-500" : "text-[var(--text-secondary)]"
                          )}
                        >
                          {item.icon}
                        </span>
                      )}
                      <span className="min-w-0 flex-1 truncate">{item.label}</span>
                      {item.shortcut && (
                        <kbd className="shrink-0 font-mono-code text-[10px] text-[var(--text-muted)]">
                          {item.shortcut}
                        </kbd>
                      )}
                    </button>
                  ))}
                </div>
              </div>
            ))}
          </div>
        </div>
      )}
    </ContextMenuContext.Provider>
  );
}
