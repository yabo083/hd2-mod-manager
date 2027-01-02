import { useEffect, useId, useLayoutEffect, useRef, useState } from "react";
import { createPortal } from "react-dom";

const OPEN_DELAY_MS = 340;
const SKIP_DELAY_WINDOW_MS = 450;
const FAST_OPEN_DELAY_MS = 70;
const CLOSE_GRACE_MS = 110;
const VIEWPORT_MARGIN = 10;
const ANCHOR_GAP = 8;

interface ActiveTooltip {
  trigger: HTMLElement;
  text: string;
}

function normalizeWs(s: string): string {
  return s.replace(/\s+/g, " ").trim();
}

function triggerAccessibleName(el: HTMLElement): string {
  const ariaLabel = el.getAttribute("aria-label");
  if (ariaLabel && ariaLabel.trim()) return normalizeWs(ariaLabel);
  return normalizeWs(el.textContent ?? "");
}

/**
 * Global Obsidian/Alabaster frosted-glass tooltip layer that automatically upgrades every native
 * `title="..."` attribute across the desktop app while satisfying WCAG 1.4.13 (Dismissible via Esc,
 * Hoverable, Persistent) and collision-aware viewport positioning.
 *
 * Uses `title=""` (empty sentinel, which never triggers native WebView2 tooltips) while stashing
 * the real text in `data-hd2-title` so external React `removeAttribute("title")` or live prop
 * updates remain 100% observable via a scoped `MutationObserver` with zero zombie attributes.
 */
export function GlobalTooltipLayer() {
  const tooltipId = useId();
  const [active, setActive] = useState<ActiveTooltip | null>(null);
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null);

  const activeRef = useRef<ActiveTooltip | null>(null);
  activeRef.current = active;

  const pendingTriggerRef = useRef<HTMLElement | null>(null);
  const stashedTriggerRef = useRef<HTMLElement | null>(null);
  const dismissedTriggerRef = useRef<HTMLElement | null>(null);
  const describedTriggerRef = useRef<HTMLElement | null>(null);
  const observerRef = useRef<MutationObserver | null>(null);
  const tooltipElRef = useRef<HTMLDivElement | null>(null);
  const openTimerRef = useRef<number | null>(null);
  const closeTimerRef = useRef<number | null>(null);
  const lastClosedAtRef = useRef(0);
  const pointerOverTooltipRef = useRef(false);
  const hideRef = useRef<(keepDismissed?: HTMLElement | null) => void>(() => {});

  useEffect(() => {
    const clearTimers = () => {
      if (openTimerRef.current !== null) {
        window.clearTimeout(openTimerRef.current);
        openTimerRef.current = null;
      }
      if (closeTimerRef.current !== null) {
        window.clearTimeout(closeTimerRef.current);
        closeTimerRef.current = null;
      }
    };

    const disconnectObserver = () => {
      if (observerRef.current) {
        observerRef.current.disconnect();
        observerRef.current = null;
      }
    };

    const clearDescribedBy = () => {
      const el = describedTriggerRef.current;
      if (el) {
        if (el.getAttribute("aria-describedby") === tooltipId) {
          el.removeAttribute("aria-describedby");
        }
        describedTriggerRef.current = null;
      }
    };

    const restoreStashedTitle = (el: HTMLElement | null) => {
      if (!el) return;
      const saved = el.getAttribute("data-hd2-title");
      if (saved !== null) {
        // Restore ONLY if our empty sentinel `title=""` is still intact (never resurrect a
        // `title` that React removed or already replaced with a newer value). Observer is already
        // disconnected by callers prior to restoring, so this write cannot re-enter the callback.
        if (el.isConnected && el.getAttribute("title") === "") {
          el.setAttribute("title", saved);
        }
        el.removeAttribute("data-hd2-title");
      }
      if (stashedTriggerRef.current === el) {
        stashedTriggerRef.current = null;
      }
      if (dismissedTriggerRef.current === el) {
        dismissedTriggerRef.current = null;
      }
    };

    const hide = (keepDismissedTrigger: HTMLElement | null = null) => {
      clearTimers();
      clearDescribedBy();
      pendingTriggerRef.current = null;
      pointerOverTooltipRef.current = false;

      if (
        keepDismissedTrigger &&
        stashedTriggerRef.current === keepDismissedTrigger &&
        observerRef.current !== null
      ) {
        // Keep `title=""` stashed while pointer stays on the Esc/click-dismissed trigger so
        // native WebView2 tooltips cannot pop up behind our backs; restored on pointerout/blur.
        dismissedTriggerRef.current = keepDismissedTrigger;
      } else {
        disconnectObserver();
        restoreStashedTitle(stashedTriggerRef.current);
        dismissedTriggerRef.current = null;
      }

      if (activeRef.current !== null) {
        lastClosedAtRef.current = Date.now();
      }
      setActive(null);
      setPos(null);
    };
    hideRef.current = hide;

    const observeTrigger = (el: HTMLElement) => {
      disconnectObserver();
      const obs = new MutationObserver(() => {
        const updated = el.getAttribute("title");
        if (updated === null || updated === "") {
          // React removed or cleared the `title` prop: drop stashed copy cleanly & hide.
          el.removeAttribute("data-hd2-title");
          if (stashedTriggerRef.current === el) stashedTriggerRef.current = null;
          if (dismissedTriggerRef.current === el) dismissedTriggerRef.current = null;
          if (activeRef.current?.trigger === el || pendingTriggerRef.current === el) {
            hide(null);
          } else {
            disconnectObserver();
          }
          return;
        }
        const trimmed = updated.trim();
        el.setAttribute("data-hd2-title", updated);
        // Re-apply the empty sentinel and synchronously discard our own mutation record via
        // `takeRecords()` so the observer microtask never misinterprets our write as an external clear.
        el.setAttribute("title", "");
        obs.takeRecords();
        if (!trimmed) {
          if (activeRef.current?.trigger === el || pendingTriggerRef.current === el) {
            hide(null);
          }
        } else if (activeRef.current?.trigger === el) {
          setActive({ trigger: el, text: trimmed });
        }
      });
      obs.observe(el, { attributes: true, attributeFilter: ["title"] });
      observerRef.current = obs;
    };

    const stashTitle = (el: HTMLElement): string => {
      if (stashedTriggerRef.current && stashedTriggerRef.current !== el) {
        disconnectObserver();
        restoreStashedTitle(stashedTriggerRef.current);
      }
      const liveTitle = el.getAttribute("title");
      if (liveTitle !== null && liveTitle !== "") {
        el.setAttribute("data-hd2-title", liveTitle);
        // Write sentinel BEFORE `observeTrigger(el)` attaches so no self-mutation is queued.
        el.setAttribute("title", "");
        stashedTriggerRef.current = el;
        observeTrigger(el);
        return liveTitle.trim();
      }
      const stashed = el.getAttribute("data-hd2-title");
      if (stashed !== null && el.getAttribute("title") === "") {
        stashedTriggerRef.current = el;
        if (!observerRef.current) observeTrigger(el);
        return stashed.trim();
      }
      return "";
    };

    const showFor = (trigger: HTMLElement, text: string, immediate: boolean) => {
      if (!text) {
        hide(null);
        return;
      }
      clearTimers();
      pendingTriggerRef.current = trigger;

      const commit = () => {
        if (!trigger.isConnected) {
          hide(null);
          return;
        }
        const latestText = stashTitle(trigger);
        if (!latestText) {
          hide(null);
          return;
        }

        // Wire `aria-describedby` ONLY if author did not supply one AND tooltip text does not
        // duplicate the trigger's own accessible name (avoids double-announcement).
        clearDescribedBy();
        if (
          !trigger.hasAttribute("aria-describedby") &&
          normalizeWs(latestText) !== triggerAccessibleName(trigger)
        ) {
          trigger.setAttribute("aria-describedby", tooltipId);
          describedTriggerRef.current = trigger;
        }

        setActive({ trigger, text: latestText });
      };

      if (immediate || activeRef.current !== null) {
        commit();
      } else {
        const delay =
          Date.now() - lastClosedAtRef.current < SKIP_DELAY_WINDOW_MS
            ? FAST_OPEN_DELAY_MS
            : OPEN_DELAY_MS;
        openTimerRef.current = window.setTimeout(() => {
          openTimerRef.current = null;
          commit();
        }, delay);
      }
    };

    const scheduleClose = () => {
      if (openTimerRef.current !== null) {
        window.clearTimeout(openTimerRef.current);
        openTimerRef.current = null;
      }
      if (closeTimerRef.current !== null) {
        window.clearTimeout(closeTimerRef.current);
      }
      closeTimerRef.current = window.setTimeout(() => {
        closeTimerRef.current = null;
        if (!pointerOverTooltipRef.current) {
          hide(null);
        }
      }, CLOSE_GRACE_MS);
    };

    const findTooltipTarget = (raw: EventTarget | null): HTMLElement | null => {
      if (!(raw instanceof Element)) return null;
      return raw.closest<HTMLElement>("[title], [data-hd2-title]");
    };

    const onPointerOver = (e: PointerEvent) => {
      if (e.pointerType === "touch") return;
      if (
        tooltipElRef.current &&
        e.target instanceof Node &&
        tooltipElRef.current.contains(e.target)
      ) {
        if (closeTimerRef.current !== null) {
          window.clearTimeout(closeTimerRef.current);
          closeTimerRef.current = null;
        }
        return;
      }
      const target = findTooltipTarget(e.target);
      if (!target) {
        if (dismissedTriggerRef.current) {
          disconnectObserver();
          restoreStashedTitle(dismissedTriggerRef.current);
        }
        if (activeRef.current || pendingTriggerRef.current) {
          scheduleClose();
        }
        return;
      }
      // Stay dismissed while pointer moves within the same Esc/click-dismissed trigger (WCAG 1.4.13).
      if (target === dismissedTriggerRef.current) {
        return;
      }
      if (dismissedTriggerRef.current && dismissedTriggerRef.current !== target) {
        disconnectObserver();
        restoreStashedTitle(dismissedTriggerRef.current);
      }
      if (target === activeRef.current?.trigger || target === pendingTriggerRef.current) {
        if (closeTimerRef.current !== null) {
          window.clearTimeout(closeTimerRef.current);
          closeTimerRef.current = null;
        }
        return;
      }
      const text = stashTitle(target);
      if (!text) {
        scheduleClose();
        return;
      }
      showFor(target, text, false);
    };

    const onPointerOut = (e: PointerEvent) => {
      const related = e.relatedTarget;
      if (related instanceof Node) {
        if (tooltipElRef.current?.contains(related)) return;
        const nextTarget = findTooltipTarget(related);
        if (nextTarget && nextTarget === dismissedTriggerRef.current) return;
        if (
          nextTarget &&
          (nextTarget === activeRef.current?.trigger || nextTarget === pendingTriggerRef.current)
        ) {
          return;
        }
      }
      if (dismissedTriggerRef.current) {
        disconnectObserver();
        restoreStashedTitle(dismissedTriggerRef.current);
      }
      if (activeRef.current || pendingTriggerRef.current) {
        scheduleClose();
      }
    };

    const onFocusIn = (e: FocusEvent) => {
      if (!(e.target instanceof Element)) return;
      // Check `:focus-visible` on the actual focused element (works even when `title` lives on a
      // wrapping `<label>` or container ancestor).
      let isFocusVisible = false;
      try {
        isFocusVisible = e.target.matches(":focus-visible");
      } catch {
        isFocusVisible = false;
      }
      if (!isFocusVisible) return;
      const target = findTooltipTarget(e.target);
      if (!target) return;
      dismissedTriggerRef.current = null;
      const text = stashTitle(target);
      if (text) showFor(target, text, true);
    };

    const onFocusOut = () => {
      if (activeRef.current || pendingTriggerRef.current || dismissedTriggerRef.current) {
        hide(null);
      }
    };

    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      const currentTrigger = activeRef.current?.trigger ?? pendingTriggerRef.current;
      if (!currentTrigger) return;
      const wasVisible = activeRef.current !== null;
      hide(currentTrigger);
      // Stop Esc from simultaneously closing an open Modal / Popover underneath when the user
      // pressed Esc to dismiss a visible tooltip.
      if (wasVisible) {
        e.stopPropagation();
      }
    };

    const onPointerDown = (e: PointerEvent) => {
      if (
        tooltipElRef.current &&
        e.target instanceof Node &&
        tooltipElRef.current.contains(e.target)
      ) {
        return;
      }
      const currentTrigger = activeRef.current?.trigger ?? pendingTriggerRef.current;
      if (currentTrigger) {
        hide(currentTrigger);
      }
    };

    const onViewportChange = () => {
      if (activeRef.current || pendingTriggerRef.current) {
        hide(null);
      }
    };

    document.addEventListener("pointerover", onPointerOver, true);
    document.addEventListener("pointerout", onPointerOut, true);
    document.addEventListener("focusin", onFocusIn, true);
    document.addEventListener("focusout", onFocusOut, true);
    document.addEventListener("pointerdown", onPointerDown, true);
    document.addEventListener("scroll", onViewportChange, true);
    window.addEventListener("keydown", onKeyDown, true);
    window.addEventListener("blur", onViewportChange);
    window.addEventListener("resize", onViewportChange);

    return () => {
      document.removeEventListener("pointerover", onPointerOver, true);
      document.removeEventListener("pointerout", onPointerOut, true);
      document.removeEventListener("focusin", onFocusIn, true);
      document.removeEventListener("focusout", onFocusOut, true);
      document.removeEventListener("pointerdown", onPointerDown, true);
      document.removeEventListener("scroll", onViewportChange, true);
      window.removeEventListener("keydown", onKeyDown, true);
      window.removeEventListener("blur", onViewportChange);
      window.removeEventListener("resize", onViewportChange);
      hide(null);
    };
  }, [tooltipId]);

  useLayoutEffect(() => {
    if (!active || !tooltipElRef.current) return;
    if (!active.trigger.isConnected) {
      hideRef.current(null);
      return;
    }
    const anchor = active.trigger.getBoundingClientRect();
    const tip = tooltipElRef.current.getBoundingClientRect();
    const vw = window.innerWidth;
    const vh = window.innerHeight;

    // Default to bottom placement and flip above when near the bottom viewport edge.
    const needed = tip.height + ANCHOR_GAP;
    const spaceBelow = vh - anchor.bottom - VIEWPORT_MARGIN;
    const spaceAbove = anchor.top - VIEWPORT_MARGIN;
    const placeBelow = spaceBelow >= needed || spaceBelow >= spaceAbove;

    const rawTop = placeBelow
      ? anchor.bottom + ANCHOR_GAP
      : anchor.top - tip.height - ANCHOR_GAP;
    const top = Math.max(VIEWPORT_MARGIN, Math.min(vh - tip.height - VIEWPORT_MARGIN, rawTop));

    const centeredLeft = anchor.left + anchor.width / 2 - tip.width / 2;
    const left = Math.max(
      VIEWPORT_MARGIN,
      Math.min(vw - tip.width - VIEWPORT_MARGIN, centeredLeft)
    );

    setPos({ top, left });
  }, [active]);

  if (!active) return null;

  return createPortal(
    <div
      ref={tooltipElRef}
      id={tooltipId}
      role="tooltip"
      onPointerEnter={() => {
        pointerOverTooltipRef.current = true;
        if (closeTimerRef.current !== null) {
          window.clearTimeout(closeTimerRef.current);
          closeTimerRef.current = null;
        }
      }}
      onPointerLeave={() => {
        pointerOverTooltipRef.current = false;
        if (closeTimerRef.current !== null) {
          window.clearTimeout(closeTimerRef.current);
        }
        closeTimerRef.current = window.setTimeout(() => {
          closeTimerRef.current = null;
          if (!pointerOverTooltipRef.current) {
            hideRef.current(null);
          }
        }, CLOSE_GRACE_MS);
      }}
      style={
        pos
          ? { top: `${pos.top}px`, left: `${pos.left}px`, opacity: 1 }
          : { top: "-9999px", left: "-9999px", opacity: 0 }
      }
      className="hd2-tooltip fixed z-[95] max-w-[340px] break-words rounded-lg border border-[var(--border-strong)] bg-[var(--surface-elevated)]/96 px-2.5 py-1.5 text-[11.5px] font-medium leading-snug text-[var(--text-primary)] select-none"
    >
      {active.text}
    </div>,
    document.body
  );
}
