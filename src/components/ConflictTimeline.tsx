import { useState } from "react";
import { ArrowDown, ArrowUpRight, ChevronDown, ChevronRight, Layers, ShieldCheck } from "lucide-react";
import type { ArchiveConflict, ArchiveConflictEntry } from "@/lib/api";
import { cn } from "@/lib/cn";
import { toAssetUrl } from "@/lib/format";
import { Badge } from "@/components/ui/primitives";

interface GroupedSlot {
  modId: string;
  modName: string;
  previewAbs: string | null;
  startPatch: number;
  endPatch: number;
  slots: number[];
}

function groupConsecutiveSlots(entries: ArchiveConflictEntry[]): GroupedSlot[] {
  const groups: GroupedSlot[] = [];
  for (const e of entries) {
    const prev = groups[groups.length - 1];
    if (prev && prev.modId === e.mod_id && e.patch_number === prev.endPatch + 1) {
      prev.endPatch = e.patch_number;
      prev.slots.push(e.patch_number);
    } else {
      groups.push({
        modId: e.mod_id,
        modName: e.mod_name,
        previewAbs: e.preview_abs,
        startPatch: e.patch_number,
        endPatch: e.patch_number,
        slots: [e.patch_number],
      });
    }
  }
  return groups;
}

export function ConflictTimeline({
  conflicts,
  currentModId,
  onSelectMod,
}: {
  conflicts: ArchiveConflict[];
  currentModId: string;
  onSelectMod: (modId: string) => void;
}) {
  const [expandedKeys, setExpandedKeys] = useState<Record<string, boolean>>({});

  if (conflicts.length === 0) {
    return (
      <div className="flex flex-col items-center justify-center rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-5 py-10 text-center">
        <div className="mb-3 flex h-10 w-10 items-center justify-center rounded-full bg-emerald-500/12 text-emerald-600 dark:text-emerald-400">
          <ShieldCheck className="h-5 w-5" />
        </div>
        <div className="text-[13.5px] font-semibold text-[var(--text-primary)]">
          无共享 Archive 叠加
        </div>
        <p className="mt-1 text-xs text-[var(--text-secondary)]">
          当前 Mod 独占其游戏档案，未与其他已启用 Mod 发生覆盖顺延。
        </p>
      </div>
    );
  }

  return (
    <div className="space-y-3">
      <div className="flex items-center justify-between rounded-xl border border-amber-500/20 bg-amber-500/8 px-3.5 py-2.5 text-xs">
        <div className="flex items-center gap-2 font-medium text-amber-700 dark:text-amber-300">
          <Layers className="h-3.5 w-3.5 shrink-0" />
          <span>共 {conflicts.length} 个共享 Archive</span>
        </div>
        <span className="inline-flex items-center gap-1 text-[11px] text-[var(--text-secondary)]">
          <ArrowDown className="h-3 w-3" />
          后加载覆盖优先
        </span>
      </div>

      {conflicts.map((conf) => {
        const grouped = groupConsecutiveSlots(conf.entries);
        const totalSlots = conf.entries.length;
        const mySlots = conf.entries
          .filter((e) => e.mod_id === currentModId)
          .map((e) => e.patch_number);
        const myRange =
          mySlots.length === 0
            ? ""
            : mySlots.length === 1
              ? `patch_${mySlots[0]}`
              : `patch_${mySlots[0]}–${mySlots[mySlots.length - 1]}`;

        return (
          <div
            key={conf.archive_hash}
            className="overflow-hidden rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)]"
          >
            {/* Archive Header */}
            <div className="flex items-center justify-between gap-2 border-b border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-3.5 py-2.5">
              <div className="min-w-0">
                <div className="font-mono-code truncate text-xs font-semibold text-[var(--text-primary)]">
                  {conf.archive_hash}
                </div>
                <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
                  共 {totalSlots} 个槽位 · 当前位于{" "}
                  <span className="font-mono-code font-semibold text-[var(--accent)]">
                    {myRange}
                  </span>
                </div>
              </div>
              <Badge tone="warn">{totalSlots} 槽</Badge>
            </div>

            {/* Visual Timeline List */}
            <div className="relative px-3 py-2.5">
              {/* Vertical connector rail */}
              <div className="pointer-events-none absolute left-[21px] top-5 bottom-5 w-px bg-[var(--border-strong)]" />

              <div className="space-y-1">
                {grouped.map((g, idx) => {
                  const isCurrent = g.modId === currentModId;
                  const isRange = g.slots.length > 1;
                  const key = `${conf.archive_hash}:${idx}`;
                  const isOpen = !!expandedKeys[key];
                  const thumb = toAssetUrl(g.previewAbs);

                  return (
                    <div key={key}>
                      <div
                        onClick={() => {
                          if (!isCurrent) onSelectMod(g.modId);
                          else if (isRange)
                            setExpandedKeys((prev) => ({ ...prev, [key]: !prev[key] }));
                        }}
                        className={cn(
                          "group relative flex items-center gap-2.5 rounded-lg px-2 py-1.5 transition-colors",
                          isCurrent
                            ? "bg-[var(--accent-soft)] ring-1 ring-[var(--accent-border)]"
                            : "hover:bg-[var(--surface-subtle)] cursor-pointer"
                        )}
                      >
                        {/* Timeline dot */}
                        <span
                          className={cn(
                            "relative z-10 h-2.5 w-2.5 shrink-0 rounded-full border-2",
                            isCurrent
                              ? "border-[var(--accent)] bg-[var(--accent)] shadow-[0_0_0_3px_var(--accent-soft)]"
                              : "border-[var(--border-strong)] bg-[var(--surface-card)]"
                          )}
                        />

                        {/* Slot badge */}
                        <span
                          className={cn(
                            "font-mono-code shrink-0 rounded px-1.5 py-0.5 text-[11px] font-semibold",
                            isCurrent
                              ? "bg-[var(--accent-solid)] accent-contrast-fg"
                              : "bg-[var(--surface-subtle)] text-[var(--text-secondary)]"
                          )}
                        >
                          {isRange
                            ? `patch_${String(g.startPatch).padStart(2, "0")}–${String(g.endPatch).padStart(2, "0")}`
                            : `patch_${String(g.startPatch).padStart(2, "0")}`}
                        </span>

                        {/* Mod mini thumbnail */}
                        {thumb ? (
                          <img
                            src={thumb}
                            alt=""
                            className="h-5 w-5 shrink-0 rounded object-cover"
                          />
                        ) : null}

                        {/* Mod name */}
                        <span
                          title={g.modName}
                          className={cn(
                            "min-w-0 flex-1 truncate text-xs",
                            isCurrent
                              ? "font-semibold text-[var(--text-primary)]"
                              : "text-[var(--text-primary)]"
                          )}
                        >
                          {g.modName}
                        </span>

                        {/* Right tag / jump action */}
                        {isRange && (
                          <button
                            type="button"
                            onClick={(ev) => {
                              ev.stopPropagation();
                              setExpandedKeys((prev) => ({ ...prev, [key]: !prev[key] }));
                            }}
                            className="inline-flex items-center gap-0.5 rounded px-1 py-0.5 text-[10.5px] text-[var(--text-secondary)] hover:bg-[var(--surface-subtle)] cursor-pointer"
                            title="展开查看全部子槽位"
                          >
                            ×{g.slots.length}
                            {isOpen ? (
                              <ChevronDown className="h-3 w-3" />
                            ) : (
                              <ChevronRight className="h-3 w-3" />
                            )}
                          </button>
                        )}
                        {isCurrent ? (
                          <Badge tone="accent" className="h-4.5 px-1.5 text-[10px]">
                            当前
                          </Badge>
                        ) : (
                          <ArrowUpRight className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)] opacity-0 transition-opacity group-hover:opacity-100" />
                        )}
                      </div>

                      {/* Expanded individual sub-slots if range */}
                      {isRange && isOpen && (
                        <div className="ml-8 mt-1 mb-1.5 flex flex-wrap gap-1.5">
                          {g.slots.map((s) => (
                            <span
                              key={s}
                              className="font-mono-code rounded border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-1.5 py-0.5 text-[10.5px] text-[var(--text-secondary)]"
                            >
                              patch_{String(s).padStart(2, "0")}
                            </span>
                          ))}
                        </div>
                      )}
                    </div>
                  );
                })}
              </div>
            </div>
          </div>
        );
      })}
    </div>
  );
}
