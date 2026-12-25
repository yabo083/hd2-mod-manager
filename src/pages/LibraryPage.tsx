import { useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDownToLine,
  ArrowUpToLine,
  Bookmark,
  Bug,
  Copy,
  ExternalLink,
  FolderOpen,
  FolderPlus,
  GripVertical,
  HardDrive,
  Layers,
  LayoutGrid,
  List,
  Lock,
  Power,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  Unlock,
  Upload,
} from "lucide-react";
import { AnimatePresence, Reorder, motion, useDragControls } from "motion/react";
import { toast } from "sonner";
import type { ArchiveConflict, DeployStatusSummary, ModMeta, OptionGroup } from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes, formatDateShort, toAssetUrl } from "@/lib/format";
import { useTranslation } from "react-i18next";
import { EmptyState, PageShell } from "@/components/layout/PageShell";
import { useContextMenu, type ContextMenuItem } from "@/components/ContextMenu";
import {
  Badge,
  Button,
  Checkbox,
  Input,
  SegmentedControl,
  Select,
  Switch,
} from "@/components/ui/primitives";
import { DetailInspector } from "@/components/DetailInspector";

type FilterMode = "all" | "enabled" | "conflict";

function ModListRow({
  mod,
  canDrag,
  isActive,
  isChecked,
  onSelect,
  onContextMenu,
  onToggleEnabled,
  onToggleChecked,
  onDragEndPersist,
}: {
  mod: ModMeta;
  canDrag: boolean;
  isActive: boolean;
  isChecked: boolean;
  onSelect: () => void;
  onContextMenu: (e: React.MouseEvent) => void;
  onToggleEnabled: (enabled: boolean) => void;
  onToggleChecked: (checked: boolean, shiftKey: boolean) => void;
  onDragEndPersist: () => void;
}) {
  const { t } = useTranslation();
  const dragControls = useDragControls();
  const thumb = toAssetUrl(mod.preview_abs);

  const inner = (
    <div
      data-mod-row={mod.id}
      onClick={onSelect}
      onContextMenu={onContextMenu}
      className={cn(
        "group relative flex items-center gap-3 rounded-xl px-3 py-2.5 transition-colors duration-150 cursor-pointer",
        isActive ? "bg-[var(--surface-selected)]" : "hover:bg-[var(--surface-card-hover)]"
      )}
    >
      {/* Tactical Gold left active indicator */}
      {isActive && (
        <span className="absolute left-0 top-2.5 bottom-2.5 w-[3px] rounded-r-full bg-[var(--accent)]" />
      )}

      {/* Pointer-event 6-dot drag handle */}
      <div
        onPointerDown={(e) => {
          if (!canDrag) return;
          e.stopPropagation();
          dragControls.start(e);
        }}
        onClick={(e) => e.stopPropagation()}
        title={canDrag ? "按住上下拖动调整加载顺序" : "清空搜索/筛选后可拖动排序"}
        className={cn(
          "flex h-6 w-4 shrink-0 items-center justify-center rounded text-[var(--text-muted)] transition-opacity",
          canDrag
            ? "cursor-grab active:cursor-grabbing opacity-35 group-hover:opacity-90"
            : "cursor-not-allowed opacity-15"
        )}
      >
        <GripVertical className="h-3.5 w-3.5" />
      </div>

      {/* Generous 44x44px hit-zone label for multi-select checkbox (supports Shift+Click range select) */}
      <label
        aria-label={`选择 ${mod.name}`}
        onClickCapture={(e) => {
          if (e.shiftKey) {
            e.preventDefault();
            e.stopPropagation();
            onToggleChecked(!isChecked, true);
          }
        }}
        onClick={(e) => e.stopPropagation()}
        className="-my-2 -mx-1.5 flex h-11 w-11 shrink-0 items-center justify-center rounded-xl transition-colors hover:bg-[var(--surface-subtle)] cursor-pointer"
      >
        <Checkbox
          checked={isChecked}
          onCheckedChange={(v) => onToggleChecked(v === true, false)}
        />
      </label>

      <div
        onClick={(e) => e.stopPropagation()}
        className="-my-1.5 flex h-9 shrink-0 items-center px-0.5"
      >
        <Switch checked={mod.enabled} onCheckedChange={onToggleEnabled} />
      </div>

      {thumb ? (
        <img
          src={thumb}
          alt=""
          loading="lazy"
          draggable={false}
          className="h-10 w-10 shrink-0 rounded-lg border border-[var(--border-hairline)] object-cover"
        />
      ) : (
        <div className="flex h-10 w-10 shrink-0 items-center justify-center rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-subtle)] text-[10.5px] font-semibold text-[var(--text-muted)]">
          MOD
        </div>
      )}

      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span
            title={mod.name}
            className={cn(
              "truncate text-[13.5px] font-medium tracking-[-0.01em]",
              mod.enabled ? "text-[var(--text-primary)]" : "text-[var(--text-secondary)]"
            )}
          >
            {mod.name}
          </span>
          {mod.category.trim() && <Badge>{mod.category.trim()}</Badge>}
          {mod.is_locked && (
            <Badge tone="ok">
              <Lock className="h-2.5 w-2.5" />
              {t("library.lockedBadge")}
            </Badge>
          )}
          {mod.conflict_count > 0 && (
            <Badge tone="warn">
              <Layers className="h-2.5 w-2.5" />
              {t("library.conflictBadge", { count: mod.conflict_count })}
            </Badge>
          )}
        </div>
        {mod.description.trim() && (
          <div className="mt-0.5 truncate text-xs text-[var(--text-muted)]">
            {mod.description.trim()}
          </div>
        )}
      </div>

      <div className="hidden shrink-0 items-center gap-2.5 text-[11.5px] text-[var(--text-muted)] tabular-nums sm:flex">
        {mod.total_bytes > 0 && <span>{formatBytes(mod.total_bytes)}</span>}
        {mod.payload_mtime > 0 && (
          <span className="opacity-70">{formatDateShort(mod.payload_mtime)}</span>
        )}
      </div>
    </div>
  );

  if (!canDrag) return <div>{inner}</div>;

  return (
    <Reorder.Item
      value={mod}
      dragListener={false}
      dragControls={dragControls}
      onDragEnd={onDragEndPersist}
      whileDrag={{
        scale: 1.01,
        zIndex: 30,
        boxShadow: "0 10px 28px rgba(0, 0, 0, 0.16)",
        borderRadius: "12px",
        backgroundColor: "var(--surface-elevated)",
      }}
      transition={{ type: "spring", stiffness: 460, damping: 36 }}
      className="list-none"
    >
      {inner}
    </Reorder.Item>
  );
}

export function LibraryPage({
  mods,
  status,
  viewMode,
  activeModId,
  activeGroups,
  busy,
  onViewModeChange,
  onSelectMod,
  onCloseDetail,
  onToggleMod,
  onBatchToggle,
  onLockMods,
  onUnlockMods,
  onReorderMods,
  onSaveModMeta,
  onSaveModOptions,
  onDeleteMod,
  onDeploy,
  onPurge,
  onImportFiles,
  onImportFolder,
  onExportMods,
  onOpenDir,
  onOpenLink,
  onOpenProfiles,
  onOpenBisect,
}: {
  mods: ModMeta[];
  status: DeployStatusSummary;
  viewMode: "list" | "grid";
  activeModId: string | null;
  activeGroups: OptionGroup[];
  busy: boolean;
  onViewModeChange: (view: "list" | "grid") => void;
  onSelectMod: (modId: string) => void;
  onCloseDetail: () => void;
  onToggleMod: (modId: string, enabled: boolean) => void;
  onBatchToggle: (modIds: string[], enabled: boolean) => void;
  onLockMods: (modIds: string[]) => void;
  onUnlockMods: (modIds: string[]) => void;
  onReorderMods: (orderedIds: string[]) => void;
  onSaveModMeta: (payload: {
    id: string;
    name: string;
    author: string;
    link: string;
    category: string;
    description: string;
  }) => Promise<void>;
  onSaveModOptions: (modId: string, groups: OptionGroup[]) => Promise<void>;
  onDeleteMod: (mod: ModMeta) => void;
  onDeploy: () => void;
  onPurge: () => void;
  onImportFiles: () => void;
  onImportFolder: () => void;
  onExportMods: (mods: ModMeta[]) => void;
  onOpenDir: (path: string) => void;
  onOpenLink: (url: string) => void;
  onOpenProfiles: () => void;
  onOpenBisect: () => void;
}) {
  const [search, setSearch] = useState("");
  const [filterMode, setFilterMode] = useState<FilterMode>("all");
  const [categoryFilter, setCategoryFilter] = useState("__ALL__");
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [importMenuOpen, setImportMenuOpen] = useState(false);

  const [orderedMods, setOrderedMods] = useState<ModMeta[]>(mods);
  const dirtyOrderRef = useRef(false);
  const lastCheckedIdRef = useRef<string | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const { registerMenu } = useContextMenu();
  const { t } = useTranslation();
  /**
   * Mirror of the live drag order. `handleDragEndPersist` runs in the same render that the
   * final `onReorder` fired, so reading React state there would persist an order one frame
   * stale — the ref is already up to date.
   */
  const latestOrderRef = useRef<ModMeta[]>(mods);

  useEffect(() => {
    setOrderedMods(mods);
    latestOrderRef.current = mods;
    dirtyOrderRef.current = false;
  }, [mods]);

  // Clear batch selection when switching to gallery view so hidden checkboxes don't confuse users
  useEffect(() => {
    if (viewMode === "grid") setSelectedIds(new Set());
  }, [viewMode]);

  const categories = useMemo(() => {
    const s = new Set<string>();
    for (const m of mods) {
      if (m.category.trim()) s.add(m.category.trim());
    }
    return Array.from(s).sort();
  }, [mods]);

  const isUnfiltered =
    !search.trim() && filterMode === "all" && categoryFilter === "__ALL__";

  const filteredMods = useMemo(() => {
    if (isUnfiltered) return orderedMods;
    const kw = search.trim().toLowerCase();
    return orderedMods.filter((m) => {
      if (filterMode === "enabled" && !m.enabled) return false;
      if (filterMode === "conflict" && m.conflict_count === 0) return false;
      if (categoryFilter === "__UNCATEGORIZED__" && m.category.trim()) return false;
      if (
        categoryFilter !== "__ALL__" &&
        categoryFilter !== "__UNCATEGORIZED__" &&
        m.category.trim() !== categoryFilter
      ) {
        return false;
      }
      if (kw) {
        const hay = `${m.name} ${m.author} ${m.description} ${m.category}`.toLowerCase();
        if (!hay.includes(kw)) return false;
      }
      return true;
    });
  }, [orderedMods, isUnfiltered, search, filterMode, categoryFilter]);

  const activeMod = useMemo(
    () => (activeModId ? orderedMods.find((m) => m.id === activeModId) ?? null : null),
    [orderedMods, activeModId]
  );

  const activeConflicts = useMemo<ArchiveConflict[]>(() => {
    if (!activeModId) return [];
    return status.conflicts.filter((c) => c.entries.some((e) => e.mod_id === activeModId));
  }, [status.conflicts, activeModId]);

  const visibleIds = useMemo(() => filteredMods.map((m) => m.id), [filteredMods]);
  const selectedVisibleCount = useMemo(
    () => visibleIds.filter((id) => selectedIds.has(id)).length,
    [visibleIds, selectedIds]
  );
  const selectAllState: boolean | "indeterminate" =
    visibleIds.length > 0 && selectedVisibleCount === visibleIds.length
      ? true
      : selectedVisibleCount > 0
        ? "indeterminate"
        : false;

  const toggleSelectAll = (checked: boolean) => {
    lastCheckedIdRef.current = null;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) visibleIds.forEach((id) => next.add(id));
      else visibleIds.forEach((id) => next.delete(id));
      return next;
    });
  };

  const toggleSelectOne = (id: string, checked: boolean, shiftKey: boolean) => {
    const anchor = lastCheckedIdRef.current;
    lastCheckedIdRef.current = id;
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (shiftKey && anchor) {
        const startIdx = visibleIds.indexOf(anchor);
        const endIdx = visibleIds.indexOf(id);
        if (startIdx !== -1 && endIdx !== -1) {
          const [lo, hi] = startIdx < endIdx ? [startIdx, endIdx] : [endIdx, startIdx];
          for (let i = lo; i <= hi; i++) {
            if (checked) next.add(visibleIds[i]);
            else next.delete(visibleIds[i]);
          }
          return next;
        }
      }
      if (checked) next.add(id);
      else next.delete(id);
      return next;
    });
  };

  const handleReorderLive = (nextOrder: ModMeta[]) => {
    latestOrderRef.current = nextOrder;
    setOrderedMods(nextOrder);
    dirtyOrderRef.current = true;
  };

  const handleDragEndPersist = () => {
    if (!dirtyOrderRef.current) return;
    dirtyOrderRef.current = false;
    onReorderMods(latestOrderRef.current.map((m) => m.id));
  };

  const handleMoveEdge = (modId: string, edge: "top" | "bottom") => {
    const ids = orderedMods.map((m) => m.id).filter((id) => id !== modId);
    const next = edge === "top" ? [modId, ...ids] : [...ids, modId];
    onReorderMods(next);
  };

  const openModContextMenu = (mod: ModMeta) => {
    const batchTargets =
      selectedIds.has(mod.id) && selectedIds.size >= 2 ? Array.from(selectedIds) : null;

    const items: ContextMenuItem[] = [
      {
        id: "mod:toggle",
        slot: "primary",
        label: mod.enabled ? t("ctx.modDisable") : t("ctx.modEnable"),
        icon: <Power className="h-3.5 w-3.5" />,
        onSelect: () => onToggleMod(mod.id, !mod.enabled),
      },
      {
        id: "mod:inspect",
        slot: "primary",
        label: t("ctx.modInspect"),
        icon: <SlidersHorizontal className="h-3.5 w-3.5" />,
        onSelect: () => onSelectMod(mod.id),
      },
      {
        id: "mod:deploy",
        slot: "primary",
        label: status.is_dirty ? t("ctx.deployDirty") : t("ctx.deployClean"),
        icon: <RefreshCw className="h-3.5 w-3.5" />,
        disabled: busy,
        onSelect: onDeploy,
      },
      {
        id: "mod:top",
        slot: "secondary",
        label: t("ctx.modMoveTop"),
        icon: <ArrowUpToLine className="h-3.5 w-3.5" />,
        onSelect: () => handleMoveEdge(mod.id, "top"),
      },
      {
        id: "mod:bottom",
        slot: "secondary",
        label: t("ctx.modMoveBottom"),
        icon: <ArrowDownToLine className="h-3.5 w-3.5" />,
        onSelect: () => handleMoveEdge(mod.id, "bottom"),
      },
      ...(mod.is_locked
        ? [
            {
              id: "mod:unlock",
              slot: "secondary" as const,
              label: t("ctx.modUnlock"),
              icon: <Unlock className="h-3.5 w-3.5" />,
              onSelect: () => onUnlockMods([mod.id]),
            },
          ]
        : batchTargets
          ? [
              {
                id: "mod:lock-batch",
                slot: "secondary" as const,
                label: t("ctx.modLockBatch", { count: batchTargets.length }),
                icon: <Lock className="h-3.5 w-3.5" />,
                onSelect: () => onLockMods(batchTargets),
              },
            ]
          : []),
      {
        id: "mod:export",
        slot: "secondary",
        label: batchTargets
          ? t("ctx.modExportBatch", { count: batchTargets.length })
          : t("ctx.modExport"),
        icon: <Upload className="h-3.5 w-3.5" />,
        onSelect: () => {
          if (batchTargets) {
            const selectedSet = new Set(batchTargets);
            const list = orderedMods.filter((m) => selectedSet.has(m.id));
            if (list.length > 0) onExportMods(list);
          } else {
            onExportMods([mod]);
          }
        },
      },
      {
        id: "mod:open-dir",
        slot: "navigation",
        label: t("ctx.modOpenDir"),
        icon: <FolderOpen className="h-3.5 w-3.5" />,
        onSelect: () => onOpenDir(mod.mod_dir),
      },
      ...(mod.link.trim().startsWith("https://")
        ? [
            {
              id: "mod:open-link",
              slot: "navigation" as const,
              label: t("ctx.modOpenLink"),
              icon: <ExternalLink className="h-3.5 w-3.5" />,
              onSelect: () => onOpenLink(mod.link.trim()),
            },
          ]
        : []),
      {
        id: "mod:copy-name",
        slot: "navigation",
        label: t("ctx.modCopyName"),
        icon: <Copy className="h-3.5 w-3.5" />,
        onSelect: () => {
          void navigator.clipboard
            .writeText(mod.name)
            .then(() => toast.success(t("ctx.modCopyName")))
            .catch(() => {});
        },
      },
      {
        id: "mod:delete",
        slot: "danger",
        label: t("ctx.modDelete"),
        icon: <Trash2 className="h-3.5 w-3.5" />,
        danger: true,
        onSelect: () => onDeleteMod(mod),
      },
    ];

    registerMenu({
      title: mod.name,
      items,
    });
  };

  const handleJumpToMod = (modId: string) => {
    onSelectMod(modId);
    window.requestAnimationFrame(() => {
      document
        .querySelector(`[data-mod-row="${CSS.escape(modId)}"]`)
        ?.scrollIntoView({ behavior: "smooth", block: "nearest" });
    });
  };

  const selectedArray = Array.from(selectedIds);
  const categoryOptions = useMemo(
    () => [
      { value: "__ALL__", label: t("library.categoryAll") },
      { value: "__UNCATEGORIZED__", label: t("library.categoryUncategorized") },
      ...categories.map((c) => ({ value: c, label: c })),
    ],
    [categories, t]
  );

  return (
    <PageShell
      headerLeft={
        <>
          <div className="relative w-64 min-w-[120px] shrink">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
            <Input
              ref={searchInputRef}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t("library.searchPlaceholder", { count: mods.length })}
              className="pl-8"
            />
          </div>

          <SegmentedControl
            value={filterMode}
            onChange={setFilterMode}
            layoutId="library-filter-seg"
            className="shrink-0"
            options={[
              { value: "all", label: t("library.filterAll") },
              { value: "enabled", label: t("library.filterEnabled") },
              { value: "conflict", label: t("library.filterConflict") },
            ]}
          />

          <Select
            value={categoryFilter}
            onValueChange={setCategoryFilter}
            options={categoryOptions}
            className="w-28 shrink-0"
          />

          {/* Dual view toggle: List vs Gallery */}
          <div className="inline-flex h-8 shrink-0 items-center rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-0.5">
            <button
              type="button"
              onClick={() => onViewModeChange("list")}
              title={t("library.viewListTitle")}
              className={cn(
                "flex h-7 w-7 items-center justify-center rounded-md transition-colors cursor-pointer",
                viewMode === "list"
                  ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] shadow-xs"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              )}
            >
              <List className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() => onViewModeChange("grid")}
              title={t("library.viewGridTitle")}
              className={cn(
                "flex h-7 w-7 items-center justify-center rounded-md transition-colors cursor-pointer",
                viewMode === "grid"
                  ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] shadow-xs"
                  : "text-[var(--text-secondary)] hover:text-[var(--text-primary)]"
              )}
            >
              <LayoutGrid className="h-3.5 w-3.5" />
            </button>
          </div>
        </>
      }
      headerRight={
        <>
          <div className="relative">
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => setImportMenuOpen((v) => !v)}
            >
              <FolderPlus className="h-3.5 w-3.5" />
              {t("library.import")}
            </Button>
            <AnimatePresence>
              {importMenuOpen && (
                <>
                  <div
                    className="fixed inset-0 z-30"
                    onClick={() => setImportMenuOpen(false)}
                  />
                  <motion.div
                    initial={{ opacity: 0, y: -4, scale: 0.98 }}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={{ opacity: 0, y: -4, scale: 0.98 }}
                    transition={{ duration: 0.12 }}
                    className="absolute right-0 top-9.5 z-40 w-52 rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] p-1 shadow-xl backdrop-blur-xl"
                  >
                    <button
                      type="button"
                      onClick={() => {
                        setImportMenuOpen(false);
                        onImportFiles();
                      }}
                      className="flex w-full items-center rounded-lg px-3 py-2 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-subtle)] cursor-pointer"
                    >
                      {t("library.importArchives")}
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setImportMenuOpen(false);
                        onImportFolder();
                      }}
                      className="flex w-full items-center rounded-lg px-3 py-2 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-subtle)] cursor-pointer"
                    >
                      {t("library.importFolder")}
                    </button>
                  </motion.div>
                </>
              )}
            </AnimatePresence>
          </div>

          <Button variant="ghost" disabled={busy} onClick={onPurge} title={t("library.purgeTitle")}>
            <Trash2 className="h-3.5 w-3.5" />
            {t("library.purge")}
          </Button>

          <Button
            variant={status.is_dirty ? "accent" : "primary"}
            disabled={busy}
            onClick={onDeploy}
            className="min-w-[116px]"
          >
            <RefreshCw className={cn("h-3.5 w-3.5", busy && "animate-spin")} />
            {status.is_dirty ? t("library.applyDirty") : t("library.applyClean")}
          </Button>
        </>
      }
      subbar={
        <div className="flex w-full items-center justify-between gap-3 text-xs">
          <div className="flex min-w-0 flex-1 items-center gap-3">
            <label className="-ml-2 inline-flex h-9 shrink-0 items-center gap-2 rounded-lg px-2 cursor-pointer text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]">
              <Checkbox
                checked={selectAllState}
                onCheckedChange={(v) => toggleSelectAll(v === true)}
              />
              <span>{t("library.selectAll")}</span>
            </label>

            {selectedArray.length > 0 ? (
              <div className="flex min-w-0 items-center gap-1.5">
                <Badge tone="accent" className="min-w-[60px] justify-center tabular-nums">
                  {t("library.selectedCount", { count: selectedArray.length })}
                </Badge>
                <Button size="sm" variant="ghost" onClick={() => onBatchToggle(selectedArray, true)}>
                  {t("library.enable")}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onBatchToggle(selectedArray, false)}>
                  {t("library.disable")}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={selectedArray.length < 2}
                  onClick={() => onLockMods(selectedArray)}
                >
                  <Lock className="h-3 w-3" />
                  {t("library.lock")}
                </Button>
                <Button size="sm" variant="ghost" onClick={() => onUnlockMods(selectedArray)}>
                  <Unlock className="h-3 w-3" />
                  {t("library.unlock")}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    const list = orderedMods.filter((m) => selectedIds.has(m.id));
                    if (list.length > 0) onExportMods(list);
                  }}
                >
                  <Upload className="h-3 w-3" />
                  {t("library.export")}
                </Button>
              </div>
            ) : (
              <>
                <Badge
                  tone={
                    !status.install_dir ? "danger" : status.can_hardlink ? "ok" : "warn"
                  }
                >
                  <HardDrive className="h-3 w-3" />
                  {!status.install_dir
                    ? t("library.dirUnset")
                    : status.can_hardlink
                      ? t("library.modeHardlink")
                      : t("library.modeCopy")}
                </Badge>
                <span className="truncate text-[var(--text-muted)] tabular-nums">
                  {t("library.statusSummary", {
                    files: status.total_patch_files,
                    size: formatBytes(status.total_bytes),
                  })}
                  {status.conflicts.length > 0 &&
                    t("library.statusConflicts", { count: status.conflicts.length })}
                </span>
              </>
            )}
          </div>

          <div className="flex shrink-0 items-center gap-1.5">
            <Button size="sm" variant="ghost" onClick={onOpenProfiles}>
              <Bookmark className="h-3.5 w-3.5" />
              {t("library.profiles")}
            </Button>
            <Button size="sm" variant="ghost" onClick={onOpenBisect}>
              <Bug className="h-3.5 w-3.5" />
              {t("library.bisect")}
            </Button>
          </div>
        </div>
      }
    >
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <div className="relative z-10 flex min-w-0 flex-1 flex-col">
          <div className="min-h-0 flex-1 overflow-y-auto px-3 py-2.5 pb-16">
            {filteredMods.length === 0 ? (
              <EmptyState
                icon={<Layers className="h-5 w-5" />}
                title={t("library.emptyTitle")}
                description={t("library.emptyDesc")}
              />
            ) : viewMode === "grid" ? (
              <div className="grid grid-cols-1 gap-3 px-2 py-1 sm:grid-cols-2 xl:grid-cols-3">
                {filteredMods.map((mod) => {
                  const thumb = toAssetUrl(mod.preview_abs);
                  const isActive = mod.id === activeModId;
                  return (
                    <div
                      key={mod.id}
                      data-mod-row={mod.id}
                      onClick={() => onSelectMod(mod.id)}
                      onContextMenu={() => openModContextMenu(mod)}
                      className={cn(
                        "group flex flex-col overflow-hidden rounded-xl border transition-all duration-150 cursor-pointer",
                        isActive
                          ? "border-[var(--accent)] bg-[var(--surface-selected)] shadow-md"
                          : "border-[var(--border-hairline)] bg-[var(--surface-card)] hover:-translate-y-0.5 hover:border-[var(--border-strong)] hover:shadow-md"
                      )}
                    >
                      <div className="relative aspect-[16/9] w-full overflow-hidden bg-[var(--surface-subtle)]">
                        {thumb ? (
                          <img
                            src={thumb}
                            alt=""
                            loading="lazy"
                            className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
                          />
                        ) : (
                          <div className="flex h-full w-full items-center justify-center text-xs font-semibold tracking-wider text-[var(--text-muted)]">
                            MOD
                          </div>
                        )}
                        {(mod.conflict_count > 0 || mod.is_locked) && (
                          <div className="absolute left-2.5 top-2.5 flex items-center gap-1.5">
                            {mod.is_locked && (
                              <Badge
                                tone="ok"
                                className="border-emerald-500/30 bg-emerald-50/92 text-emerald-800 shadow-xs backdrop-blur-md dark:border-emerald-400/30 dark:bg-zinc-900/88 dark:text-emerald-400"
                              >
                                <Lock className="h-2.5 w-2.5" />
                                {t("library.lockedBadge")}
                              </Badge>
                            )}
                            {mod.conflict_count > 0 && (
                              <Badge
                                tone="warn"
                                className="border-[var(--accent-border)] bg-[var(--surface-elevated)]/90 text-[var(--accent)] shadow-xs backdrop-blur-md"
                              >
                                <Layers className="h-2.5 w-2.5" />
                                {t("library.conflictBadge", { count: mod.conflict_count })}
                              </Badge>
                            )}
                          </div>
                        )}
                      </div>
                      <div className="flex flex-1 flex-col p-3">
                        <div className="flex items-center justify-between gap-2.5">
                          <div
                            className={cn(
                              "min-w-0 flex-1 truncate text-[13px] font-semibold",
                              mod.enabled
                                ? "text-[var(--text-primary)]"
                                : "text-[var(--text-secondary)]"
                            )}
                          >
                            {mod.name}
                          </div>
                          <div
                            onClick={(e) => e.stopPropagation()}
                            className="-m-1.5 flex shrink-0 items-center p-1.5"
                          >
                            <Switch
                              checked={mod.enabled}
                              onCheckedChange={(v) => onToggleMod(mod.id, v)}
                            />
                          </div>
                        </div>
                        <div className="mt-0.5 truncate text-[11.5px] text-[var(--text-muted)]">
                          {mod.description.trim() || t("library.noDesc")}
                        </div>
                        <div className="mt-2 flex items-center justify-between text-[11px] text-[var(--text-muted)] tabular-nums">
                          <span>{formatBytes(mod.total_bytes)}</span>
                          <span>{mod.category.trim() || formatDateShort(mod.payload_mtime)}</span>
                        </div>
                      </div>
                    </div>
                  );
                })}
              </div>
            ) : isUnfiltered ? (
              <Reorder.Group
                axis="y"
                values={orderedMods}
                onReorder={handleReorderLive}
                className="divide-y divide-[var(--border-hairline)]"
              >
                {orderedMods.map((mod) => (
                  <ModListRow
                    key={mod.id}
                    mod={mod}
                    canDrag={true}
                    isActive={mod.id === activeModId}
                    isChecked={selectedIds.has(mod.id)}
                    onSelect={() => onSelectMod(mod.id)}
                    onContextMenu={() => openModContextMenu(mod)}
                    onToggleEnabled={(v) => onToggleMod(mod.id, v)}
                    onToggleChecked={(v, shift) => toggleSelectOne(mod.id, v, shift)}
                    onDragEndPersist={handleDragEndPersist}
                  />
                ))}
              </Reorder.Group>
            ) : (
              <div className="divide-y divide-[var(--border-hairline)]">
                {filteredMods.map((mod) => (
                  <ModListRow
                    key={mod.id}
                    mod={mod}
                    canDrag={false}
                    isActive={mod.id === activeModId}
                    isChecked={selectedIds.has(mod.id)}
                    onSelect={() => onSelectMod(mod.id)}
                    onContextMenu={() => openModContextMenu(mod)}
                    onToggleEnabled={(v) => onToggleMod(mod.id, v)}
                    onToggleChecked={(v, shift) => toggleSelectOne(mod.id, v, shift)}
                    onDragEndPersist={handleDragEndPersist}
                  />
                ))}
              </div>
            )}
          </div>

          {/* Floating Super Earth Gold Dirty Sync Pill */}
          <AnimatePresence>
            {status.is_dirty && (
              <motion.div
                initial={{ opacity: 0, y: 18, scale: 0.96 }}
                animate={{ opacity: 1, y: 0, scale: 1 }}
                exit={{ opacity: 0, y: 14, scale: 0.96 }}
                transition={{ type: "spring", stiffness: 420, damping: 30 }}
                className="pointer-events-auto absolute bottom-4 left-1/2 z-20 flex -translate-x-1/2 items-center gap-3 rounded-full border border-[var(--accent-border)] bg-[var(--surface-elevated)]/95 py-1.5 pl-4 pr-1.5 shadow-xl backdrop-blur-xl"
              >
                <span className="flex items-center gap-2 text-xs font-medium text-[var(--text-primary)]">
                  <Sparkles className="h-3.5 w-3.5 text-[var(--accent)]" />
                  {t("library.dirtyBanner")}
                </span>
                <Button
                  variant="accent"
                  size="sm"
                  disabled={busy}
                  onClick={onDeploy}
                  className="rounded-full px-3.5"
                >
                  <RefreshCw className={cn("h-3 w-3", busy && "animate-spin")} />
                  {t("library.dirtySyncNow")}
                </Button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>

        <DetailInspector
          mod={activeMod}
          groups={activeGroups}
          categories={categories}
          conflicts={activeConflicts}
          onClose={onCloseDetail}
          onToggleEnabled={onToggleMod}
          onSaveMeta={onSaveModMeta}
          onSaveOptions={onSaveModOptions}
          onDelete={onDeleteMod}
          onExport={(m) => onExportMods([m])}
          onOpenDir={onOpenDir}
          onOpenLink={onOpenLink}
          onJumpToMod={handleJumpToMod}
          onMoveEdge={handleMoveEdge}
        />
      </div>
    </PageShell>
  );
}
