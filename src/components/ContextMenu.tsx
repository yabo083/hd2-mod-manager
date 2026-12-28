import React, {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
} from "react";
import * as ContextMenuPrimitive from "@radix-ui/react-context-menu";
import { ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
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
  onSelect?: () => void;
  /** Optional cascading submenu items rendered via Radix `ContextMenu.Sub`. */
  children?: ContextMenuItem[];
}

export interface SlotContextMenuOptions {
  title?: string;
  items: ContextMenuItem[];
  /** Optional explicit slot order override. Defaults to primary -> secondary -> navigation -> danger. */
  slotOrder?: readonly string[];
}

interface ContextMenuContextValue {
  /**
   * Register contextual slot items inside a child element's `onContextMenu` handler.
   * Do NOT call `e.preventDefault()` or `e.stopPropagation()` — let the event bubble to the
   * root Radix `ContextMenu.Trigger` so Radix owns pointer anchoring, collision flipping,
   * roving focus, typeahead, and dismissal natively.
   */
  registerMenu: (opts: SlotContextMenuOptions) => void;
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
  const { t } = useTranslation();
  const [activeMenu, setActiveMenu] = useState<SlotContextMenuOptions | null>(null);
  const pendingMenuRef = useRef<SlotContextMenuOptions | null>(null);
  const getDefaultRef = useRef(getDefaultItems);
  getDefaultRef.current = getDefaultItems;

  const registerMenu = useCallback((opts: SlotContextMenuOptions) => {
    // Innermost bubble target wins; capture phase resets pendingMenuRef before each right-click.
    if (!pendingMenuRef.current && opts.items.length > 0) {
      pendingMenuRef.current = opts;
    }
  }, []);

  // Suppress WebView2's raw browser menu on portaled dialogs/overlays outside the main trigger,
  // while preserving native Cut/Copy/Paste inside editable inputs and textareas.
  useEffect(() => {
    const onWindowContextMenu = (e: MouseEvent) => {
      if (e.defaultPrevented || isNativeEditableTarget(e.target)) return;
      e.preventDefault();
    };
    window.addEventListener("contextmenu", onWindowContextMenu);
    return () => window.removeEventListener("contextmenu", onWindowContextMenu);
  }, []);

  const groups = useMemo(
    () => (activeMenu ? groupItemsBySlot(activeMenu.items, activeMenu.slotOrder) : []),
    [activeMenu]
  );

  const ctxValue = useMemo(() => ({ registerMenu }), [registerMenu]);

  return (
    <ContextMenuContext.Provider value={ctxValue}>
      <div
        onContextMenuCapture={(e) => {
          pendingMenuRef.current = null;
          if (isNativeEditableTarget(e.target)) {
            // Stop React propagation without preventDefault so native Cut/Copy/Paste opens cleanly.
            e.stopPropagation();
          }
        }}
        className="h-full w-full"
      >
        <ContextMenuPrimitive.Root modal={false}>
          <ContextMenuPrimitive.Trigger
            asChild
            onContextMenu={(e) => {
              if (document.querySelector('[role="dialog"], [role="alertdialog"]')) {
                pendingMenuRef.current = null;
                e.preventDefault();
                return;
              }
              const pending = pendingMenuRef.current;
              pendingMenuRef.current = null;
              if (pending && pending.items.length > 0) {
                setActiveMenu(pending);
                return;
              }
              const defaults = getDefaultRef.current?.() ?? [];
              if (defaults.length === 0) {
                e.preventDefault();
                return;
              }
              setActiveMenu({ items: defaults });
            }}
          >
            <div className="h-full w-full">{children}</div>
          </ContextMenuPrimitive.Trigger>

          <ContextMenuPrimitive.Portal>
            {activeMenu && groups.length > 0 && (
              <ContextMenuPrimitive.Content
                aria-label={activeMenu.title || t("ctx.menuLabel")}
                collisionPadding={8}
                onContextMenu={(e) => e.preventDefault()}
                className="z-[45] min-w-[210px] max-w-[270px] overflow-hidden rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)]/96 p-1.5 shadow-[0_14px_38px_rgba(0,0,0,0.22)] backdrop-blur-2xl outline-none"
              >
                {activeMenu.title && (
                  <ContextMenuPrimitive.Label className="mb-1 truncate border-b border-[var(--border-hairline)] px-2.5 pt-1 pb-1.5 text-[11px] font-semibold text-[var(--text-muted)]">
                    {activeMenu.title}
                  </ContextMenuPrimitive.Label>
                )}

                {groups.map((group, gIdx) => (
                  <ContextMenuPrimitive.Group key={group.slot}>
                    {gIdx > 0 && (
                      <ContextMenuPrimitive.Separator className="my-1 h-px bg-[var(--border-hairline)]" />
                    )}
                    <div className="space-y-0.5">
                      {group.items.map((item) =>
                        item.children && item.children.length > 0 ? (
                          <ContextMenuPrimitive.Sub key={item.id}>
                            <ContextMenuPrimitive.SubTrigger
                              disabled={item.disabled}
                              className="flex h-8 w-full select-none items-center gap-2.5 rounded-lg px-2.5 text-left text-[12.5px] text-[var(--text-primary)] transition-colors outline-none cursor-pointer data-[highlighted]:bg-[var(--surface-subtle)] data-[state=open]:bg-[var(--surface-subtle)] data-[disabled]:pointer-events-none data-[disabled]:opacity-40"
                            >
                              {item.icon && (
                                <span className="flex h-4 w-4 shrink-0 items-center justify-center text-[var(--text-secondary)]">
                                  {item.icon}
                                </span>
                              )}
                              <span className="min-w-0 flex-1 truncate">{item.label}</span>
                              <ChevronRight className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)]" />
                            </ContextMenuPrimitive.SubTrigger>
                            <ContextMenuPrimitive.Portal>
                              <ContextMenuPrimitive.SubContent
                                sideOffset={6}
                                collisionPadding={8}
                                onContextMenu={(e) => e.preventDefault()}
                                className="z-[46] min-w-[180px] max-w-[240px] overflow-hidden rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)]/96 p-1.5 shadow-[0_14px_38px_rgba(0,0,0,0.22)] backdrop-blur-2xl outline-none"
                              >
                                <div className="space-y-0.5">
                                  {item.children.map((sub) => (
                                    <ContextMenuPrimitive.Item
                                      key={sub.id}
                                      disabled={sub.disabled}
                                      onSelect={() => sub.onSelect?.()}
                                      className={cn(
                                        "flex h-8 w-full select-none items-center gap-2.5 rounded-lg px-2.5 text-left text-[12.5px] transition-colors outline-none cursor-pointer data-[disabled]:pointer-events-none data-[disabled]:opacity-40",
                                        sub.danger
                                          ? "text-rose-600 dark:text-rose-400 data-[highlighted]:bg-rose-500/12"
                                          : "text-[var(--text-primary)] data-[highlighted]:bg-[var(--surface-subtle)]"
                                      )}
                                    >
                                      {sub.icon && (
                                        <span
                                          className={cn(
                                            "flex h-4 w-4 shrink-0 items-center justify-center",
                                            sub.danger
                                              ? "text-rose-500"
                                              : "text-[var(--text-secondary)]"
                                          )}
                                        >
                                          {sub.icon}
                                        </span>
                                      )}
                                      <span className="min-w-0 flex-1 truncate">{sub.label}</span>
                                    </ContextMenuPrimitive.Item>
                                  ))}
                                </div>
                              </ContextMenuPrimitive.SubContent>
                            </ContextMenuPrimitive.Portal>
                          </ContextMenuPrimitive.Sub>
                        ) : (
                          <ContextMenuPrimitive.Item
                            key={item.id}
                            disabled={item.disabled}
                            onSelect={() => item.onSelect?.()}
                            className={cn(
                              "flex h-8 w-full select-none items-center gap-2.5 rounded-lg px-2.5 text-left text-[12.5px] transition-colors outline-none cursor-pointer data-[disabled]:pointer-events-none data-[disabled]:opacity-40",
                              item.danger
                                ? "text-rose-600 dark:text-rose-400 data-[highlighted]:bg-rose-500/12"
                                : "text-[var(--text-primary)] data-[highlighted]:bg-[var(--surface-subtle)]"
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
                          </ContextMenuPrimitive.Item>
                        )
                      )}
                    </div>
                  </ContextMenuPrimitive.Group>
                ))}
              </ContextMenuPrimitive.Content>
            )}
          </ContextMenuPrimitive.Portal>
        </ContextMenuPrimitive.Root>
      </div>
    </ContextMenuContext.Provider>
  );
}
