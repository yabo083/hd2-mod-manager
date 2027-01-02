import { memo, useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  ArrowDown,
  ArrowDownToLine,
  ArrowUp,
  ArrowUpDown,
  ArrowUpToLine,
  Bookmark,
  Bug,
  CheckSquare,
  ChevronDown,
  ChevronsDownUp,
  ChevronsUpDown,
  Copy,
  ExternalLink,
  FileArchive,
  FolderInput,
  FolderKanban,
  FolderOpen,
  FolderPlus,
  FolderSync,
  GripVertical,
  HardDrive,
  Layers,
  LayoutGrid,
  List,
  Lock,
  MoreHorizontal,
  Pencil,
  Plus,
  Power,
  RefreshCw,
  Search,
  SlidersHorizontal,
  Sparkles,
  Trash2,
  Unlock,
  Upload,
  Wand2,
} from "lucide-react";
import { AnimatePresence, Reorder, motion, useDragControls } from "motion/react";
import { toast } from "sonner";
import type {
  ArchiveConflict,
  DeployStatusSummary,
  ModGroup,
  ModMeta,
  OptionGroup,
} from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes, formatDateShort, formatTimeShort, toAssetUrl } from "@/lib/format";
import { useTranslation } from "react-i18next";
import { EmptyState, PageShell } from "@/components/layout/PageShell";
import { useContextMenu, type ContextMenuItem } from "@/components/ContextMenu";
import {
  Badge,
  Button,
  Checkbox,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  SegmentedControl,
  Switch,
} from "@/components/ui/primitives";
import { DetailInspector } from "@/components/DetailInspector";
import { GroupEditModal } from "@/components/GroupEditModal";

type FilterMode = "all" | "enabled" | "conflict";
type LayoutMode = "grouped" | "flat";

const DEFAULT_GROUP_ID = "__default__";
const DEFAULT_GROUP_COLLAPSED_STORAGE_KEY = "hd2mm_default_group_collapsed";

const ModListRow = memo(function ModListRow({
  mod,
  batchMode,
  canDragReorder,
  canPointerDragToGroup,
  isActive,
  isChecked,
  groupColor,
  onSelect,
  onContextMenu,
  onToggleEnabled,
  onToggleChecked,
  onDragEndPersist,
  onPointerGroupDragStart,
  onSyncLocalSource,
}: {
  mod: ModMeta;
  batchMode: boolean;
  canDragReorder: boolean;
  canPointerDragToGroup: boolean;
  isActive: boolean;
  isChecked: boolean;
  groupColor?: string;
  onSelect: (e: React.MouseEvent, mod: ModMeta) => void;
  onContextMenu: (mod: ModMeta) => void;
  onToggleEnabled: (modId: string, enabled: boolean) => void;
  onToggleChecked: (modId: string, checked: boolean, shiftKey: boolean) => void;
  onDragEndPersist: () => void;
  onPointerGroupDragStart?: (e: React.PointerEvent, mod: ModMeta) => void;
  onSyncLocalSource: (mod: ModMeta) => void;
}) {
  const { t } = useTranslation();
  const dragControls = useDragControls();
  const thumb = toAssetUrl(mod.preview_abs);

  const inner = (
    <div
      data-mod-row={mod.id}
      onClick={(e) => onSelect(e, mod)}
      onContextMenu={() => onContextMenu(mod)}
      className={cn(
        "group relative flex items-center gap-3 rounded-xl px-3 py-2.5 transition-colors duration-150 cursor-pointer",
        batchMode && isChecked
          ? "bg-[var(--surface-selected)]"
          : isActive
            ? "bg-[var(--surface-selected)]"
            : "hover:bg-[var(--surface-card-hover)]"
      )}
    >
      {/* Active left bar */}
      {(isActive || (batchMode && isChecked)) && (
        <span className="absolute left-0 top-2.5 bottom-2.5 w-[3px] rounded-r-full bg-[var(--accent)]" />
      )}

      {/* Pointer-event 6-dot drag handle (works cleanly in Tauri WebView2 with native file drop enabled) */}
      <div
        onPointerDown={(e) => {
          if (e.button !== 0) return;
          if (canDragReorder) {
            e.stopPropagation();
            dragControls.start(e);
            return;
          }
          if (canPointerDragToGroup) {
            e.stopPropagation();
            onPointerGroupDragStart?.(e, mod);
          }
        }}
        onClick={(e) => e.stopPropagation()}
        title={
          canDragReorder
            ? "按住上下拖动调整加载顺序"
            : canPointerDragToGroup
              ? "按住拖到其他分组标题或分组标签即可归类"
              : "切换到「按加载顺序」并清空筛选后可拖动排序"
        }
        className={cn(
          "flex h-6 w-4 shrink-0 items-center justify-center rounded text-[var(--text-muted)] transition-opacity touch-none",
          canDragReorder || canPointerDragToGroup
            ? "cursor-grab active:cursor-grabbing opacity-35 group-hover:opacity-90"
            : "cursor-not-allowed opacity-15"
        )}
      >
        <GripVertical className="h-3.5 w-3.5" />
      </div>

      {/* Multi-select checkbox shown only in Batch Management mode (clean UI by default) */}
      {batchMode && (
        <label
          onClickCapture={(e) => {
            if (e.shiftKey) {
              e.preventDefault();
              e.stopPropagation();
              onToggleChecked(mod.id, !isChecked, true);
            }
          }}
          onClick={(e) => e.stopPropagation()}
          className="-my-2 -mx-1.5 flex h-11 w-11 shrink-0 items-center justify-center rounded-xl transition-colors hover:bg-[var(--surface-subtle)] cursor-pointer"
        >
          <Checkbox
            aria-label={mod.name}
            checked={isChecked}
            onCheckedChange={(v) => onToggleChecked(mod.id, v === true, false)}
          />
        </label>
      )}

      <div
        onClick={(e) => e.stopPropagation()}
        className="-my-1.5 flex h-9 shrink-0 items-center px-0.5"
      >
        <Switch checked={mod.enabled} onCheckedChange={(v) => onToggleEnabled(mod.id, v)} />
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
          {!canPointerDragToGroup && mod.category.trim() && (
            <Badge className="gap-1.5">
              {groupColor && (
                <span
                  className="h-1.5 w-1.5 rounded-full shrink-0"
                  style={{ backgroundColor: groupColor }}
                />
              )}
              {mod.category.trim()}
            </Badge>
          )}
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
          {mod.local_source_status?.state === "update_available" && (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onSyncLocalSource(mod);
              }}
              title={t("localSource.badgeUpdateTitle", {
                file: mod.local_source_status.resolved_name ?? "",
              })}
              className="inline-flex h-5 shrink-0 items-center gap-1 rounded-full border border-[var(--accent-border)] bg-[var(--accent-soft)] px-2 text-[11px] font-semibold text-[var(--accent)] transition-colors hover:bg-[var(--accent-solid)] hover:text-[var(--accent-fg)] cursor-pointer"
            >
              <RefreshCw className="h-2.5 w-2.5" />
              {t("localSource.badgeUpdate")}
            </button>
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

  if (!canDragReorder) return <div>{inner}</div>;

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
});

const ModGridCard = memo(function ModGridCard({
  mod,
  batchMode,
  isActive,
  isChecked,
  canPointerDragToGroup,
  onSelect,
  onContextMenu,
  onToggleEnabled,
  onToggleChecked,
  onPointerGroupDragStart,
  onSyncLocalSource,
}: {
  mod: ModMeta;
  batchMode: boolean;
  isActive: boolean;
  isChecked: boolean;
  canPointerDragToGroup: boolean;
  onSelect: (e: React.MouseEvent, mod: ModMeta) => void;
  onContextMenu: (mod: ModMeta) => void;
  onToggleEnabled: (modId: string, enabled: boolean) => void;
  onToggleChecked: (modId: string, checked: boolean, shiftKey: boolean) => void;
  onPointerGroupDragStart?: (e: React.PointerEvent, mod: ModMeta) => void;
  onSyncLocalSource: (mod: ModMeta) => void;
}) {
  const { t } = useTranslation();
  const thumb = toAssetUrl(mod.preview_abs);

  return (
    <div
      data-mod-row={mod.id}
      onClick={(e) => onSelect(e, mod)}
      onContextMenu={() => onContextMenu(mod)}
      className={cn(
        "group flex flex-col overflow-hidden rounded-xl border transition-all duration-150 cursor-pointer",
        isActive
          ? "border-[var(--accent)] bg-[var(--surface-selected)] shadow-md"
          : batchMode && isChecked
            ? "border-[var(--accent-border)] bg-[var(--surface-selected)]/70"
            : "border-[var(--border-hairline)] bg-[var(--surface-card)] hover:-translate-y-0.5 hover:border-[var(--border-strong)] hover:shadow-md"
      )}
    >
      <div className="relative aspect-[16/9] w-full overflow-hidden bg-[var(--surface-subtle)]">
        {thumb ? (
          <img
            src={thumb}
            alt=""
            loading="lazy"
            draggable={false}
            className="h-full w-full object-cover transition-transform duration-300 group-hover:scale-[1.03]"
          />
        ) : (
          <div className="flex h-full w-full items-center justify-center text-xs font-semibold tracking-wider text-[var(--text-muted)]">
            MOD
          </div>
        )}

        {/* Top-right hover/batch controls: drag-to-group handle + Batch Mode checkbox */}
        <div
          onClick={(e) => e.stopPropagation()}
          className="absolute right-2 top-2 flex items-center gap-1"
        >
          {canPointerDragToGroup && (
            <div
              onPointerDown={(e) => {
                if (e.button !== 0) return;
                e.stopPropagation();
                onPointerGroupDragStart?.(e, mod);
              }}
              title="按住拖到其他分组即可归类"
              className="flex h-7 w-7 items-center justify-center rounded-lg border border-white/15 bg-black/45 text-white/85 opacity-0 backdrop-blur-md transition-opacity group-hover:opacity-100 cursor-grab active:cursor-grabbing touch-none"
            >
              <GripVertical className="h-3.5 w-3.5" />
            </div>
          )}
          {batchMode && (
            <label
              onClickCapture={(e) => {
                if (e.shiftKey) {
                  e.preventDefault();
                  e.stopPropagation();
                  onToggleChecked(mod.id, !isChecked, true);
                }
              }}
              className="flex h-7 w-7 items-center justify-center rounded-lg border border-white/15 bg-black/45 backdrop-blur-md cursor-pointer"
            >
              <Checkbox
                aria-label={mod.name}
                checked={isChecked}
                onCheckedChange={(v) => onToggleChecked(mod.id, v === true, false)}
              />
            </label>
          )}
        </div>

        {(mod.conflict_count > 0 ||
          mod.is_locked ||
          mod.local_source_status?.state === "update_available") && (
          <div className="absolute left-2.5 top-2.5 flex items-center gap-1.5">
            {mod.local_source_status?.state === "update_available" && (
              <button
                type="button"
                onClick={(e) => {
                  e.stopPropagation();
                  onSyncLocalSource(mod);
                }}
                title={t("localSource.badgeUpdateTitle", {
                  file: mod.local_source_status.resolved_name ?? "",
                })}
                className="inline-flex h-5 items-center gap-1 rounded-full border border-[var(--accent-border)] bg-[var(--accent-solid)] px-2 text-[10.5px] font-semibold accent-contrast-fg shadow-xs cursor-pointer"
              >
                <RefreshCw className="h-2.5 w-2.5" />
                {t("localSource.badgeUpdate")}
              </button>
            )}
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
              mod.enabled ? "text-[var(--text-primary)]" : "text-[var(--text-secondary)]"
            )}
          >
            {mod.name}
          </div>
          <div
            onClick={(e) => e.stopPropagation()}
            className="-m-1.5 flex shrink-0 items-center p-1.5"
          >
            <Switch checked={mod.enabled} onCheckedChange={(v) => onToggleEnabled(mod.id, v)} />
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
});

export function LibraryPage({
  mods,
  groups,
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
  onBatchDeleteMods,
  onCreateGroup,
  onUpdateGroup,
  onToggleGroupCollapsed,
  onToggleAllGroupsCollapsed,
  onDeleteGroup,
  onReorderGroups,
  onAssignModsToGroup,
  onAutoCategorize,
  onSyncOrderByGroups,
  onDeploy,
  onPurge,
  onImportFiles,
  onImportFolder,
  onExportMods,
  onOpenDir,
  onOpenLink,
  onOpenProfiles,
  onOpenBisect,
  onReplaceModFromFile,
  onReplaceModFromFolder,
  onOpenLocalSource,
  onSyncLocalSource,
  onClearLocalSource,
  onSyncAllLocalSources,
}: {
  mods: ModMeta[];
  groups: ModGroup[];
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
  onBatchDeleteMods: (mods: ModMeta[]) => void;
  onCreateGroup: (name: string, color: string) => Promise<void>;
  onUpdateGroup: (params: {
    groupId: string;
    name?: string;
    color?: string;
    collapsed?: boolean;
  }) => Promise<void>;
  onToggleGroupCollapsed: (groupId: string, collapsed: boolean) => void;
  onToggleAllGroupsCollapsed: (collapsed: boolean, groupIds: string[]) => void;
  onDeleteGroup: (group: ModGroup) => void;
  onReorderGroups: (orderedIds: string[]) => void;
  onAssignModsToGroup: (modIds: string[], groupId: string | null) => void;
  onAutoCategorize: () => void;
  onSyncOrderByGroups: () => void;
  onDeploy: () => void;
  onPurge: () => void;
  onImportFiles: () => void;
  onImportFolder: () => void;
  onExportMods: (mods: ModMeta[]) => void;
  onOpenDir: (path: string) => void;
  onOpenLink: (url: string) => void;
  onOpenProfiles: () => void;
  onOpenBisect: () => void;
  onReplaceModFromFile: (mod: ModMeta) => void;
  onReplaceModFromFolder: (mod: ModMeta) => void;
  onOpenLocalSource: (mod: ModMeta) => void;
  onSyncLocalSource: (mod: ModMeta) => void;
  onClearLocalSource: (mod: ModMeta) => void;
  onSyncAllLocalSources: () => void;
}) {
  const [search, setSearch] = useState("");
  const [filterMode, setFilterMode] = useState<FilterMode>("all");
  const [layoutMode, setLayoutMode] = useState<LayoutMode>("grouped");
  const [groupFilter, setGroupFilter] = useState<string>("__ALL__");
  const [batchMode, setBatchMode] = useState(false);
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [importMenuOpen, setImportMenuOpen] = useState(false);
  const [defaultCollapsed, setDefaultCollapsed] = useState(() => {
    try {
      return window.localStorage.getItem(DEFAULT_GROUP_COLLAPSED_STORAGE_KEY) === "1";
    } catch {
      return false;
    }
  });
  // Ephemeral collapse overrides used ONLY while text/status filters are active so filtering
  // auto-expands matches without silently mutating persisted group collapse states on disk.
  const [filterCollapsedIds, setFilterCollapsedIds] = useState<Set<string>>(new Set());

  useEffect(() => {
    try {
      window.localStorage.setItem(
        DEFAULT_GROUP_COLLAPSED_STORAGE_KEY,
        defaultCollapsed ? "1" : "0"
      );
    } catch {
      // ignore storage errors
    }
  }, [defaultCollapsed]);

  const hasActiveTextOrStatusFilter = Boolean(search.trim()) || filterMode !== "all";
  useEffect(() => {
    if (!hasActiveTextOrStatusFilter) {
      setFilterCollapsedIds((prev) => (prev.size > 0 ? new Set() : prev));
    }
  }, [hasActiveTextOrStatusFilter]);

  const toggleDefaultCollapsed = useCallback((next?: boolean) => {
    setDefaultCollapsed((prev) => (typeof next === "boolean" ? next : !prev));
  }, []);

  // Group edit modal state
  const [groupModalOpen, setGroupModalOpen] = useState(false);
  const [editingGroup, setEditingGroup] = useState<ModGroup | null>(null);

  // Pointer-event drag-to-group state (works reliably in Tauri WebView2 even with dragDropEnabled: true)
  const [pointerDrag, setPointerDrag] = useState<{
    modIds: string[];
    label: string;
    x: number;
    y: number;
  } | null>(null);
  const [dropTargetGroupId, setDropTargetGroupId] = useState<string | null>(null);
  const isModDragging = pointerDrag !== null;
  const onAssignModsToGroupRef = useRef(onAssignModsToGroup);
  onAssignModsToGroupRef.current = onAssignModsToGroup;

  // Pointer-event drag-to-reorder groups state
  const [groupReorderDrag, setGroupReorderDrag] = useState<{
    groupId: string;
    name: string;
    color: string;
    x: number;
    y: number;
  } | null>(null);
  const [groupReorderTarget, setGroupReorderTarget] = useState<{
    groupId: string;
    position: "before" | "after";
  } | null>(null);
  const groupsRef = useRef(groups);
  groupsRef.current = groups;
  const onReorderGroupsRef = useRef(onReorderGroups);
  onReorderGroupsRef.current = onReorderGroups;

  const exitBatchMode = () => {
    setBatchMode(false);
    setSelectedIds(new Set());
    lastCheckedIdRef.current = null;
  };

  // Exit batch selection mode on Escape (only when no modal, menu, or detail drawer is open)
  useEffect(() => {
    if (!batchMode) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (activeModId) return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"], [role="menu"][data-state="open"]')) {
        return;
      }
      e.preventDefault();
      setBatchMode(false);
      setSelectedIds(new Set());
      lastCheckedIdRef.current = null;
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [batchMode, activeModId]);

  const [orderedMods, setOrderedMods] = useState<ModMeta[]>(mods);
  const dirtyOrderRef = useRef(false);
  const lastCheckedIdRef = useRef<string | null>(null);
  const searchInputRef = useRef<HTMLInputElement>(null);
  const { registerMenu } = useContextMenu();
  const { t } = useTranslation();
  const latestOrderRef = useRef<ModMeta[]>(mods);

  useEffect(() => {
    setOrderedMods(mods);
    latestOrderRef.current = mods;
    dirtyOrderRef.current = false;
    // Prune deleted mod IDs from active multi-selection cleanly
    const valid = new Set(mods.map((m) => m.id));
    setSelectedIds((prev) => {
      let changed = false;
      const next = new Set<string>();
      for (const id of prev) {
        if (valid.has(id)) next.add(id);
        else changed = true;
      }
      return changed ? next : prev;
    });
  }, [mods]);

  // Reset groupFilter if the filtered group was deleted
  useEffect(() => {
    if (
      groupFilter !== "__ALL__" &&
      groupFilter !== DEFAULT_GROUP_ID &&
      !groups.some((g) => g.id === groupFilter)
    ) {
      setGroupFilter("__ALL__");
    }
  }, [groups, groupFilter]);

  // Fast mod -> group lookup
  const modToGroup = useMemo(() => {
    const map = new Map<string, ModGroup>();
    for (const g of groups) {
      for (const mid of g.mod_ids) {
        if (!map.has(mid)) map.set(mid, g);
      }
    }
    return map;
  }, [groups]);

  const categories = useMemo(() => {
    const s = new Set<string>();
    for (const g of groups) s.add(g.name);
    for (const m of mods) {
      if (m.category.trim()) s.add(m.category.trim());
    }
    return Array.from(s).sort();
  }, [groups, mods]);

  const isUnfiltered =
    !search.trim() && filterMode === "all" && groupFilter === "__ALL__";

  const filteredMods = useMemo(() => {
    if (isUnfiltered) return orderedMods;
    const kw = search.trim().toLowerCase();
    return orderedMods.filter((m) => {
      if (filterMode === "enabled" && !m.enabled) return false;
      if (filterMode === "conflict" && m.conflict_count === 0) return false;
      const g = modToGroup.get(m.id);
      if (groupFilter === DEFAULT_GROUP_ID && g) return false;
      if (groupFilter !== "__ALL__" && groupFilter !== DEFAULT_GROUP_ID && g?.id !== groupFilter) {
        return false;
      }
      if (kw) {
        const hay = `${m.name} ${m.author} ${m.description} ${m.category} ${g?.name ?? ""}`.toLowerCase();
        if (!hay.includes(kw)) return false;
      }
      return true;
    });
  }, [orderedMods, isUnfiltered, search, filterMode, groupFilter, modToGroup]);

  // Build grouped sections: `allMods` holds the TRUE full group membership (used for all
  // group-level batch actions & counts so active filters never cause partial accidental actions),
  // while `mods` holds the filtered visible subset rendered inside the section.
  const groupedSections = useMemo(() => {
    const allByGroupId = new Map<string, ModMeta[]>();
    const visByGroupId = new Map<string, ModMeta[]>();
    for (const g of groups) {
      allByGroupId.set(g.id, []);
      visByGroupId.set(g.id, []);
    }
    const allUngrouped: ModMeta[] = [];
    const visUngrouped: ModMeta[] = [];

    for (const m of orderedMods) {
      const g = modToGroup.get(m.id);
      if (g && allByGroupId.has(g.id)) allByGroupId.get(g.id)!.push(m);
      else allUngrouped.push(m);
    }
    for (const m of filteredMods) {
      const g = modToGroup.get(m.id);
      if (g && visByGroupId.has(g.id)) visByGroupId.get(g.id)!.push(m);
      else visUngrouped.push(m);
    }

    const sections: Array<{
      id: string;
      group: ModGroup | null;
      name: string;
      color: string;
      collapsed: boolean;
      allMods: ModMeta[];
      mods: ModMeta[];
    }> = [];

    for (const g of groups) {
      if (groupFilter !== "__ALL__" && groupFilter !== g.id) continue;
      const visList = visByGroupId.get(g.id) ?? [];
      if (hasActiveTextOrStatusFilter && visList.length === 0) continue;
      sections.push({
        id: g.id,
        group: g,
        name: g.name,
        color: g.color,
        collapsed: hasActiveTextOrStatusFilter ? filterCollapsedIds.has(g.id) : g.collapsed,
        allMods: allByGroupId.get(g.id) ?? [],
        mods: visList,
      });
    }

    const showDefault =
      (groupFilter === "__ALL__" || groupFilter === DEFAULT_GROUP_ID) &&
      (visUngrouped.length > 0 ||
        (!hasActiveTextOrStatusFilter && allUngrouped.length > 0) ||
        isModDragging ||
        groups.length === 0);

    if (showDefault) {
      sections.push({
        id: DEFAULT_GROUP_ID,
        group: null,
        name: t("groups.defaultName"),
        color: "#7e7e8a",
        collapsed: hasActiveTextOrStatusFilter
          ? filterCollapsedIds.has(DEFAULT_GROUP_ID)
          : defaultCollapsed,
        allMods: allUngrouped,
        mods: visUngrouped,
      });
    }

    return sections;
  }, [
    groups,
    orderedMods,
    filteredMods,
    modToGroup,
    groupFilter,
    hasActiveTextOrStatusFilter,
    filterCollapsedIds,
    isModDragging,
    defaultCollapsed,
    t,
  ]);

  const ungroupedTotalCount = useMemo(
    () => orderedMods.filter((m) => !modToGroup.has(m.id)).length,
    [orderedMods, modToGroup]
  );

  const activeMod = useMemo(
    () => (activeModId ? orderedMods.find((m) => m.id === activeModId) ?? null : null),
    [orderedMods, activeModId]
  );

  const activeConflicts = useMemo<ArchiveConflict[]>(() => {
    if (!activeModId) return [];
    return status.conflicts.filter((c) => c.entries.some((e) => e.mod_id === activeModId));
  }, [status.conflicts, activeModId]);

  // All matching IDs across ALL groups (including collapsed groups) for Select All!
  const allMatchingIds = useMemo(() => {
    if (layoutMode === "grouped") {
      return groupedSections.flatMap((s) => s.mods.map((m) => m.id));
    }
    return filteredMods.map((m) => m.id);
  }, [layoutMode, groupedSections, filteredMods]);

  const selectedMatchingCount = useMemo(
    () => allMatchingIds.filter((id) => selectedIds.has(id)).length,
    [allMatchingIds, selectedIds]
  );
  const selectAllState: boolean | "indeterminate" =
    allMatchingIds.length > 0 && selectedMatchingCount === allMatchingIds.length
      ? true
      : selectedMatchingCount > 0
        ? "indeterminate"
        : false;

  const selectedMods = useMemo(
    () => orderedMods.filter((m) => selectedIds.has(m.id)),
    [orderedMods, selectedIds]
  );
  const selectedArray = useMemo(() => selectedMods.map((m) => m.id), [selectedMods]);

  const toggleSelectAll = (checked: boolean) => {
    lastCheckedIdRef.current = null;
    if (checked && !batchMode) setBatchMode(true);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) allMatchingIds.forEach((id) => next.add(id));
      else allMatchingIds.forEach((id) => next.delete(id));
      return next;
    });
  };

  const toggleSelectGroup = (groupMods: ModMeta[], checked: boolean) => {
    lastCheckedIdRef.current = null;
    if (checked && !batchMode) setBatchMode(true);
    setSelectedIds((prev) => {
      const next = new Set(prev);
      for (const m of groupMods) {
        if (checked) next.add(m.id);
        else next.delete(m.id);
      }
      return next;
    });
  };

  const toggleSelectOne = useCallback(
    (id: string, checked: boolean, shiftKey: boolean) => {
      const anchor = lastCheckedIdRef.current;
      lastCheckedIdRef.current = id;
      if (checked) setBatchMode(true);
      setSelectedIds((prev) => {
        const next = new Set(prev);
        if (shiftKey && anchor) {
          const startIdx = allMatchingIds.indexOf(anchor);
          const endIdx = allMatchingIds.indexOf(id);
          if (startIdx !== -1 && endIdx !== -1) {
            const [lo, hi] = startIdx < endIdx ? [startIdx, endIdx] : [endIdx, startIdx];
            for (let i = lo; i <= hi; i++) {
              if (checked) next.add(allMatchingIds[i]);
              else next.delete(allMatchingIds[i]);
            }
            return next;
          }
        }
        if (checked) next.add(id);
        else next.delete(id);
        return next;
      });
    },
    [allMatchingIds]
  );

  const batchModeRef = useRef(batchMode);
  batchModeRef.current = batchMode;
  const selectedIdsRef = useRef(selectedIds);
  selectedIdsRef.current = selectedIds;

  const handleRowClick = useCallback(
    (e: React.MouseEvent, mod: ModMeta) => {
      if (batchModeRef.current) {
        toggleSelectOne(mod.id, !selectedIdsRef.current.has(mod.id), e.shiftKey);
        return;
      }
      // Industry-standard shortcut: Ctrl/Cmd+Click or Shift+Click enters Batch Mode smoothly
      if (e.ctrlKey || e.metaKey || e.shiftKey) {
        e.preventDefault();
        setBatchMode(true);
        toggleSelectOne(mod.id, true, e.shiftKey);
        return;
      }
      onSelectMod(mod.id);
    },
    [toggleSelectOne, onSelectMod]
  );

  const handleReorderLive = (nextOrder: ModMeta[]) => {
    latestOrderRef.current = nextOrder;
    setOrderedMods(nextOrder);
    dirtyOrderRef.current = true;
  };

  const handleDragEndPersist = useCallback(() => {
    if (!dirtyOrderRef.current) return;
    dirtyOrderRef.current = false;
    onReorderMods(latestOrderRef.current.map((m) => m.id));
  }, [onReorderMods]);

  const handleMoveEdge = (modId: string, edge: "top" | "bottom") => {
    const ids = orderedMods.map((m) => m.id).filter((id) => id !== modId);
    const next = edge === "top" ? [modId, ...ids] : [...ids, modId];
    onReorderMods(next);
  };

  const handleMoveGroupStep = (groupId: string, dir: -1 | 1) => {
    const idx = groups.findIndex((g) => g.id === groupId);
    const targetIdx = idx + dir;
    if (idx === -1 || targetIdx < 0 || targetIdx >= groups.length) return;
    const ids = groups.map((g) => g.id);
    [ids[idx], ids[targetIdx]] = [ids[targetIdx], ids[idx]];
    onReorderGroups(ids);
  };

  const handlePointerGroupDragStart = (e: React.PointerEvent, mod: ModMeta) => {
    const modIds =
      selectedIds.has(mod.id) && selectedIds.size >= 2 ? Array.from(selectedIds) : [mod.id];
    const label =
      modIds.length > 1 ? t("library.selectedCount", { count: modIds.length }) : mod.name;
    const startX = e.clientX;
    const startY = e.clientY;
    let active = false;
    let currentTarget: string | null = null;

    const hitTestGroup = (x: number, y: number): string | null => {
      const el = document.elementFromPoint(x, y);
      return el?.closest<HTMLElement>("[data-drop-group]")?.getAttribute("data-drop-group") ?? null;
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKeyDown);
      setPointerDrag(null);
      setDropTargetGroupId(null);
    };

    const onMove = (ev: PointerEvent) => {
      if (!active) {
        if (Math.hypot(ev.clientX - startX, ev.clientY - startY) < 6) return;
        active = true;
      }
      setPointerDrag({ modIds, label, x: ev.clientX, y: ev.clientY });
      const target = hitTestGroup(ev.clientX, ev.clientY);
      if (target !== currentTarget) {
        currentTarget = target;
        setDropTargetGroupId(target);
      }
    };

    const onUp = (ev: PointerEvent) => {
      const dropGroup = active ? hitTestGroup(ev.clientX, ev.clientY) : null;
      cleanup();
      if (dropGroup) {
        onAssignModsToGroupRef.current(
          modIds,
          dropGroup === DEFAULT_GROUP_ID ? null : dropGroup
        );
      }
    };

    const onCancel = () => cleanup();
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") cleanup();
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKeyDown);
  };

  const handlePointerGroupReorderStart = (e: React.PointerEvent, grp: ModGroup) => {
    if (e.button !== 0 || groupsRef.current.length < 2) return;
    e.stopPropagation();
    const startX = e.clientX;
    const startY = e.clientY;
    let active = false;
    let currentTarget: { groupId: string; position: "before" | "after" } | null = null;

    const hitTestReorder = (
      x: number,
      y: number
    ): { groupId: string; position: "before" | "after" } | null => {
      const el = document
        .elementFromPoint(x, y)
        ?.closest<HTMLElement>("[data-reorder-group-id]");
      const targetId = el?.getAttribute("data-reorder-group-id");
      if (!el || !targetId || targetId === grp.id) return null;
      const rect = el.getBoundingClientRect();
      const position = y < rect.top + rect.height / 2 ? "before" : "after";
      return { groupId: targetId, position };
    };

    const cleanup = () => {
      window.removeEventListener("pointermove", onMove);
      window.removeEventListener("pointerup", onUp);
      window.removeEventListener("pointercancel", onCancel);
      window.removeEventListener("keydown", onKeyDown);
      setGroupReorderDrag(null);
      setGroupReorderTarget(null);
    };

    const onMove = (ev: PointerEvent) => {
      if (!active) {
        if (Math.hypot(ev.clientX - startX, ev.clientY - startY) < 6) return;
        active = true;
      }
      setGroupReorderDrag({
        groupId: grp.id,
        name: grp.name,
        color: grp.color,
        x: ev.clientX,
        y: ev.clientY,
      });
      const hit = hitTestReorder(ev.clientX, ev.clientY);
      if (
        hit?.groupId !== currentTarget?.groupId ||
        hit?.position !== currentTarget?.position
      ) {
        currentTarget = hit;
        setGroupReorderTarget(hit);
      }
    };

    const onUp = (ev: PointerEvent) => {
      const hit = active ? hitTestReorder(ev.clientX, ev.clientY) : null;
      cleanup();
      if (!hit) return;
      const currentIds = groupsRef.current.map((g) => g.id);
      const without = currentIds.filter((id) => id !== grp.id);
      const targetIdx = without.indexOf(hit.groupId);
      if (targetIdx === -1) return;
      const insertAt = hit.position === "before" ? targetIdx : targetIdx + 1;
      without.splice(insertAt, 0, grp.id);
      const changed = without.some((id, idx) => id !== currentIds[idx]);
      if (changed) {
        onReorderGroupsRef.current(without);
      }
    };

    const onCancel = () => cleanup();
    const onKeyDown = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") {
        ev.preventDefault();
        cleanup();
      }
    };

    window.addEventListener("pointermove", onMove);
    window.addEventListener("pointerup", onUp);
    window.addEventListener("pointercancel", onCancel);
    window.addEventListener("keydown", onKeyDown);
  };

  const buildMoveGroupSubItems = (targetIds: string[]): ContextMenuItem[] => [
    ...groups.map((g) => ({
      id: `move-grp:${g.id}`,
      slot: "primary" as const,
      label: g.name,
      icon: (
        <span
          className="h-2.5 w-2.5 rounded-full shrink-0"
          style={{ backgroundColor: g.color }}
        />
      ),
      onSelect: () => onAssignModsToGroup(targetIds, g.id),
    })),
    {
      id: "move-grp:default",
      slot: "secondary" as const,
      label: t("groups.defaultName"),
      icon: <span className="h-2.5 w-2.5 rounded-full shrink-0 bg-[var(--text-muted)]/50" />,
      onSelect: () => onAssignModsToGroup(targetIds, null),
    },
  ];

  const openModContextMenu = (mod: ModMeta) => {
    const isBatchCtx = selectedIds.has(mod.id) && selectedIds.size >= 2;
    const batchMods = isBatchCtx ? selectedMods : null;
    const batchIds = batchMods ? batchMods.map((m) => m.id) : null;

    if (batchMods && batchIds) {
      // Full batch context menu regardless of locked/unlocked state
      registerMenu({
        title: t("library.selectedCount", { count: batchMods.length }),
        items: [
          {
            id: "batch:enable",
            slot: "primary",
            label: t("ctx.modEnableBatch", { count: batchMods.length }),
            icon: <Power className="h-3.5 w-3.5" />,
            onSelect: () => onBatchToggle(batchIds, true),
          },
          {
            id: "batch:disable",
            slot: "primary",
            label: t("ctx.modDisableBatch", { count: batchMods.length }),
            icon: <Power className="h-3.5 w-3.5" />,
            onSelect: () => onBatchToggle(batchIds, false),
          },
          {
            id: "batch:move-group",
            slot: "secondary",
            label: t("ctx.modMoveGroupBatch", { count: batchMods.length }),
            icon: <FolderInput className="h-3.5 w-3.5" />,
            children: buildMoveGroupSubItems(batchIds),
          },
          {
            id: "batch:lock",
            slot: "secondary",
            label: t("ctx.modLockBatch", { count: batchMods.length }),
            icon: <Lock className="h-3.5 w-3.5" />,
            onSelect: () => onLockMods(batchIds),
          },
          {
            id: "batch:unlock",
            slot: "secondary",
            label: t("ctx.modUnlockBatch", { count: batchMods.length }),
            icon: <Unlock className="h-3.5 w-3.5" />,
            onSelect: () => onUnlockMods(batchIds),
          },
          {
            id: "batch:export",
            slot: "navigation",
            label: t("ctx.modExportBatch", { count: batchMods.length }),
            icon: <Upload className="h-3.5 w-3.5" />,
            onSelect: () => onExportMods(batchMods),
          },
          {
            id: "batch:delete",
            slot: "danger",
            label: t("ctx.modDeleteBatch", { count: batchMods.length }),
            icon: <Trash2 className="h-3.5 w-3.5" />,
            danger: true,
            onSelect: () => onBatchDeleteMods(batchMods),
          },
        ],
      });
      return;
    }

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
        id: "mod:move-group",
        slot: "secondary",
        label: t("ctx.modMoveGroup"),
        icon: <FolderInput className="h-3.5 w-3.5" />,
        children: buildMoveGroupSubItems([mod.id]),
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
        : []),
      {
        id: "mod:export",
        slot: "secondary",
        label: t("ctx.modExport"),
        icon: <Upload className="h-3.5 w-3.5" />,
        onSelect: () => onExportMods([mod]),
      },
      {
        id: "mod:replace-file",
        slot: "secondary",
        label: t("ctx.modReplaceFile"),
        icon: <FileArchive className="h-3.5 w-3.5" />,
        disabled: busy,
        onSelect: () => onReplaceModFromFile(mod),
      },
      ...(mod.local_source
        ? [
            {
              id: "mod:sync-source",
              slot: "secondary" as const,
              label: t("ctx.modSyncSource"),
              icon: <RefreshCw className="h-3.5 w-3.5" />,
              disabled: busy || mod.local_source_status?.state === "missing",
              onSelect: () => onSyncLocalSource(mod),
            },
          ]
        : []),
      {
        id: "mod:local-source",
        slot: "secondary",
        label: t("ctx.modLocalSource"),
        icon: <FolderSync className="h-3.5 w-3.5" />,
        onSelect: () => onOpenLocalSource(mod),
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

  const openGroupContextMenu = (section: (typeof groupedSections)[number]) => {
    const groupMods = section.allMods;
    const ids = groupMods.map((m) => m.id);
    const hasMods = ids.length > 0;
    const grp = section.group;
    const grpIdx = grp ? groups.findIndex((g) => g.id === grp.id) : -1;

    registerMenu({
      title: section.name,
      items: [
        {
          id: "grp:select",
          slot: "primary",
          label: t("groups.selectGroup"),
          icon: <CheckSquare className="h-3.5 w-3.5" />,
          disabled: !hasMods,
          onSelect: () => toggleSelectGroup(groupMods, true),
        },
        {
          id: "grp:enable",
          slot: "primary",
          label: t("groups.enableGroup"),
          icon: <Power className="h-3.5 w-3.5" />,
          disabled: !hasMods,
          onSelect: () => onBatchToggle(ids, true),
        },
        {
          id: "grp:disable",
          slot: "primary",
          label: t("groups.disableGroup"),
          icon: <Power className="h-3.5 w-3.5" />,
          disabled: !hasMods,
          onSelect: () => onBatchToggle(ids, false),
        },
        {
          id: "grp:lock",
          slot: "secondary",
          label: t("groups.lockGroup"),
          icon: <Lock className="h-3.5 w-3.5" />,
          disabled: ids.length < 2,
          onSelect: () => onLockMods(ids),
        },
        {
          id: "grp:unlock",
          slot: "secondary",
          label: t("groups.unlockGroup"),
          icon: <Unlock className="h-3.5 w-3.5" />,
          disabled: !hasMods,
          onSelect: () => onUnlockMods(ids),
        },
        {
          id: "grp:export",
          slot: "secondary",
          label: t("groups.exportGroup"),
          icon: <Upload className="h-3.5 w-3.5" />,
          disabled: !hasMods,
          onSelect: () => onExportMods(groupMods),
        },
        ...(grp
          ? [
              {
                id: "grp:up",
                slot: "navigation" as const,
                label: t("groups.moveGroupUp"),
                icon: <ArrowUp className="h-3.5 w-3.5" />,
                disabled: grpIdx <= 0,
                onSelect: () => handleMoveGroupStep(grp.id, -1),
              },
              {
                id: "grp:down",
                slot: "navigation" as const,
                label: t("groups.moveGroupDown"),
                icon: <ArrowDown className="h-3.5 w-3.5" />,
                disabled: grpIdx === -1 || grpIdx >= groups.length - 1,
                onSelect: () => handleMoveGroupStep(grp.id, 1),
              },
              {
                id: "grp:edit",
                slot: "navigation" as const,
                label: t("groups.editGroup"),
                icon: <Pencil className="h-3.5 w-3.5" />,
                onSelect: () => {
                  setEditingGroup(grp);
                  setGroupModalOpen(true);
                },
              },
              {
                id: "grp:dissolve",
                slot: "danger" as const,
                label: t("groups.deleteGroup"),
                icon: <FolderKanban className="h-3.5 w-3.5" />,
                onSelect: () => onDeleteGroup(grp),
              },
            ]
          : []),
        {
          id: "grp:delete-mods",
          slot: "danger",
          label: t("groups.deleteGroupMods"),
          icon: <Trash2 className="h-3.5 w-3.5" />,
          danger: true,
          disabled: !hasMods,
          onSelect: () => onBatchDeleteMods(groupMods),
        },
      ],
    });
  };

  const handleToggleModStable = useCallback(
    (modId: string, enabled: boolean) => {
      onToggleMod(modId, enabled);
    },
    [onToggleMod]
  );

  const openModContextMenuRef = useRef<(mod: ModMeta) => void>(() => {});
  const handleModContextMenuStable = useCallback((mod: ModMeta) => {
    openModContextMenuRef.current(mod);
  }, []);

  const pointerGroupDragRef = useRef<(e: React.PointerEvent, mod: ModMeta) => void>(() => {});
  const handlePointerGroupDragStable = useCallback((e: React.PointerEvent, mod: ModMeta) => {
    pointerGroupDragRef.current(e, mod);
  }, []);

  const syncLocalSourceRef = useRef<(mod: ModMeta) => void>(onSyncLocalSource);
  syncLocalSourceRef.current = onSyncLocalSource;
  const handleSyncLocalSourceStable = useCallback((mod: ModMeta) => {
    syncLocalSourceRef.current(mod);
  }, []);

  const localUpdateCount = useMemo(
    () =>
      orderedMods.filter((m) => m.local_source_status?.state === "update_available").length,
    [orderedMods]
  );

  const handleJumpToMod = (modId: string) => {
    onSelectMod(modId);
    window.requestAnimationFrame(() => {
      document
        .querySelector(`[data-mod-row="${CSS.escape(modId)}"]`)
        ?.scrollIntoView({ behavior: "smooth", block: "center" });
    });
  };

  openModContextMenuRef.current = openModContextMenu;
  pointerGroupDragRef.current = handlePointerGroupDragStart;

  const syncState: "unconfigured" | "synced" | "dirty" =
    status.diff?.state ?? (status.install_dir ? (status.is_dirty ? "dirty" : "synced") : "unconfigured");
  const isMissingConfiguredDir =
    syncState === "unconfigured" &&
    Boolean(status.install_dir) &&
    (status.diff?.reasons?.includes("install_dir_missing") ?? false);
  const pendingDiffCount =
    (status.diff?.added_or_updated ?? 0) + (status.diff?.removed ?? 0);
  const syncTooltip = (() => {
    if (syncState === "unconfigured") {
      return isMissingConfiguredDir
        ? t("library.syncTooltipMissingDir")
        : t("library.syncTooltipUnconfigured");
    }
    if (syncState === "dirty") {
      const changed = status.diff?.added_or_updated ?? 0;
      const removed = status.diff?.removed ?? 0;
      if ((status.diff?.disk_modified ?? 0) > 0) {
        return t("library.syncTooltipDirtyDisk", { changed, removed });
      }
      if ((status.diff?.game_dir_drifted ?? 0) > 0) {
        return t("library.syncTooltipDirtyGame", { changed, removed });
      }
      return t("library.syncTooltipDirtyConfig", { changed, removed });
    }
    if (status.diff?.last_deployed_at) {
      return t("library.syncTooltipSyncedAt", {
        files: status.total_patch_files,
        time: formatTimeShort(status.diff.last_deployed_at),
      });
    }
    return t("library.syncTooltipSynced", { files: status.total_patch_files });
  })();

  const dirtyBannerText =
    (status.diff?.disk_modified ?? 0) > 0
      ? t("library.dirtyBannerDisk")
      : (status.diff?.game_dir_drifted ?? 0) > 0
        ? t("library.dirtyBannerGame")
        : t("library.dirtyBanner");

  const hasVisibleCollapsedToggle = layoutMode === "grouped" && groupedSections.length >= 2;
  const allSectionsExpanded =
    hasVisibleCollapsedToggle && groupedSections.every((s) => !s.collapsed);

  const handleToggleAllSections = () => {
    const nextCollapsed = allSectionsExpanded;
    if (hasActiveTextOrStatusFilter) {
      setFilterCollapsedIds(
        nextCollapsed ? new Set(groupedSections.map((s) => s.id)) : new Set()
      );
      return;
    }
    const realGroupIds = groupedSections
      .filter((s) => s.group !== null)
      .map((s) => s.id);
    if (realGroupIds.length > 0) {
      onToggleAllGroupsCollapsed(nextCollapsed, realGroupIds);
    }
    if (groupedSections.some((s) => s.group === null)) {
      toggleDefaultCollapsed(nextCollapsed);
    }
  };

  return (
    <PageShell
      headerLeft={
        <>
          <div className="relative w-56 lg:w-64">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
            <Input
              ref={searchInputRef}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={t("library.searchPlaceholder", { count: mods.length })}
              className="pl-8"
            />
          </div>

          <SegmentedControl<FilterMode>
            layoutId="lib-filter"
            value={filterMode}
            onChange={setFilterMode}
            options={[
              { value: "all", label: t("library.filterAll") },
              { value: "enabled", label: t("library.filterEnabled") },
              { value: "conflict", label: t("library.filterConflict") },
            ]}
          />

          {/* Layout mode toggle: Grouped Organization vs Flat Load Order */}
          <div className="flex h-8 items-center rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-0.5">
            <button
              type="button"
              aria-pressed={layoutMode === "grouped"}
              onClick={() => setLayoutMode("grouped")}
              title={t("library.groupedView")}
              className={cn(
                "flex h-7 items-center gap-1 rounded-md px-2 text-xs font-medium transition-colors cursor-pointer",
                layoutMode === "grouped"
                  ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] shadow-xs"
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              )}
            >
              <FolderKanban className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              aria-pressed={layoutMode === "flat"}
              onClick={() => setLayoutMode("flat")}
              title={t("library.flatOrderView")}
              className={cn(
                "flex h-7 items-center gap-1 rounded-md px-2 text-xs font-medium transition-colors cursor-pointer",
                layoutMode === "flat"
                  ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] shadow-xs"
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              )}
            >
              <ArrowUpDown className="h-3.5 w-3.5" />
            </button>
          </div>

          {/* List vs Grid Switcher */}
          <div className="flex h-8 items-center rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-0.5">
            <button
              type="button"
              onClick={() => onViewModeChange("list")}
              title={t("library.viewListTitle")}
              className={cn(
                "flex h-7 w-7 items-center justify-center rounded-md transition-colors cursor-pointer",
                viewMode === "list"
                  ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] shadow-xs"
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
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
                  : "text-[var(--text-muted)] hover:text-[var(--text-primary)]"
              )}
            >
              <LayoutGrid className="h-3.5 w-3.5" />
            </button>
          </div>
        </>
      }
      headerRight={
        <>
          {/* Import dropdown */}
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
                    initial={{ opacity: 0, y: -4, scale: 0.97 }}
                    animate={{ opacity: 1, y: 0, scale: 1 }}
                    exit={{ opacity: 0, y: -4, scale: 0.97 }}
                    transition={{ duration: 0.14 }}
                    className="absolute right-0 top-10 z-40 w-48 rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] p-1 shadow-xl"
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

          {/* Live Disk-Aware Sync Status Indicator Button */}
          <span role="status" aria-live="polite" className="sr-only">
            {syncTooltip}
          </span>
          <button
            type="button"
            disabled={busy}
            onClick={onDeploy}
            title={syncTooltip}
            className={cn(
              "inline-flex h-8 min-w-[118px] items-center justify-center gap-2 whitespace-nowrap rounded-lg border px-3 text-[12.5px] transition-all duration-200 active:scale-[0.975] cursor-pointer disabled:pointer-events-none disabled:opacity-65 select-none",
              busy
                ? "border-[var(--border-strong)] bg-[var(--surface-subtle)] text-[var(--text-primary)] font-medium"
                : syncState === "dirty"
                  ? "border-transparent bg-[var(--accent-solid)] hover:bg-[var(--accent-hover)] accent-contrast-fg font-semibold shadow-[0_2px_12px_rgb(var(--accent-rgb)/0.34)]"
                  : syncState === "unconfigured"
                    ? "border-rose-500/35 bg-rose-500/12 text-rose-700 dark:text-rose-300 hover:bg-rose-500/18 font-medium"
                    : "border-emerald-500/35 bg-emerald-500/12 text-emerald-800 dark:text-emerald-300 hover:bg-emerald-500/18 font-medium"
            )}
          >
            {busy ? (
              <>
                <RefreshCw className="h-3.5 w-3.5 animate-spin" />
                <span>{t("library.applyBusy")}</span>
              </>
            ) : syncState === "dirty" ? (
              <>
                <span className="relative flex h-2 w-2 shrink-0" aria-hidden="true">
                  <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-current opacity-60 motion-reduce:animate-none" />
                  <span className="relative inline-flex h-2 w-2 rounded-full bg-current" />
                </span>
                <span className="tabular-nums">
                  {pendingDiffCount > 0
                    ? t("library.applyDirtyCount", { count: pendingDiffCount })
                    : t("library.applyDirty")}
                </span>
              </>
            ) : syncState === "unconfigured" ? (
              <>
                <span
                  aria-hidden="true"
                  className="h-2 w-2 shrink-0 rounded-full bg-rose-600 dark:bg-rose-400"
                />
                <span>
                  {isMissingConfiguredDir
                    ? t("library.applyMissingDir")
                    : t("library.applyUnconfigured")}
                </span>
              </>
            ) : (
              <>
                <span
                  aria-hidden="true"
                  className="h-2 w-2 shrink-0 rounded-full bg-emerald-500 shadow-[0_0_8px_rgba(16,185,129,0.65)]"
                />
                <span>{t("library.applySynced")}</span>
              </>
            )}
          </button>
        </>
      }
      subbar={
        <div className="flex w-full items-center justify-between gap-3 text-xs">
          <div className="flex min-w-0 flex-1 items-center gap-3">
            {batchMode ? (
              <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                <label className="-ml-2 inline-flex h-8 shrink-0 items-center gap-2 rounded-lg px-2 cursor-pointer text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]">
                  <Checkbox
                    aria-label={t("library.selectAll")}
                    checked={selectAllState}
                    onCheckedChange={(v) => toggleSelectAll(v === true)}
                  />
                  <span>{t("library.selectAll")}</span>
                </label>

                <Badge
                  tone={selectedArray.length > 0 ? "accent" : "neutral"}
                  className="min-w-[60px] justify-center tabular-nums"
                >
                  {t("library.selectedCount", { count: selectedArray.length })}
                </Badge>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={selectedArray.length === 0}
                  onClick={() => onBatchToggle(selectedArray, true)}
                >
                  {t("library.enable")}
                </Button>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={selectedArray.length === 0}
                  onClick={() => onBatchToggle(selectedArray, false)}
                >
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
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={selectedArray.length === 0}
                  onClick={() => onUnlockMods(selectedArray)}
                >
                  <Unlock className="h-3 w-3" />
                  {t("library.unlock")}
                </Button>

                {/* Batch Move to Group Dropdown */}
                <DropdownMenu>
                  <DropdownMenuTrigger asChild>
                    <Button size="sm" variant="ghost" disabled={selectedArray.length === 0}>
                      <FolderInput className="h-3 w-3" />
                      {t("library.moveToGroup")}
                    </Button>
                  </DropdownMenuTrigger>
                  <DropdownMenuContent align="start">
                    <DropdownMenuLabel>{t("library.moveToGroup")}</DropdownMenuLabel>
                    {groups.map((g) => (
                      <DropdownMenuItem
                        key={g.id}
                        onSelect={() => onAssignModsToGroup(selectedArray, g.id)}
                      >
                        <span
                          className="h-2.5 w-2.5 shrink-0 rounded-full"
                          style={{ backgroundColor: g.color }}
                        />
                        <span className="truncate">{g.name}</span>
                      </DropdownMenuItem>
                    ))}
                    <DropdownMenuItem onSelect={() => onAssignModsToGroup(selectedArray, null)}>
                      <span className="h-2.5 w-2.5 shrink-0 rounded-full bg-[var(--text-muted)]/50" />
                      <span className="truncate">{t("groups.defaultName")}</span>
                    </DropdownMenuItem>
                    <DropdownMenuSeparator />
                    <DropdownMenuItem
                      onSelect={() => {
                        setEditingGroup(null);
                        setGroupModalOpen(true);
                      }}
                    >
                      <Plus className="h-3.5 w-3.5 text-[var(--accent)]" />
                      <span>{t("groups.newGroup")}</span>
                    </DropdownMenuItem>
                  </DropdownMenuContent>
                </DropdownMenu>

                <Button
                  size="sm"
                  variant="ghost"
                  disabled={selectedArray.length === 0}
                  onClick={() => onExportMods(selectedMods)}
                >
                  <Upload className="h-3 w-3" />
                  {t("library.export")}
                </Button>
                <Button
                  size="sm"
                  variant="danger-ghost"
                  disabled={selectedArray.length === 0}
                  onClick={() => onBatchDeleteMods(selectedMods)}
                >
                  <Trash2 className="h-3 w-3" />
                  {t("library.batchDelete")}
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
            {batchMode ? (
              <Button size="sm" variant="secondary" onClick={exitBatchMode}>
                {t("library.batchDone")}
              </Button>
            ) : (
              <>
                <Button
                  size="sm"
                  variant="ghost"
                  disabled={mods.length === 0}
                  onClick={() => setBatchMode(true)}
                >
                  <CheckSquare className="h-3.5 w-3.5" />
                  {t("library.batchManage")}
                </Button>
                <Button size="sm" variant="ghost" onClick={onOpenProfiles}>
                  <Bookmark className="h-3.5 w-3.5" />
                  {t("library.profiles")}
                </Button>
                <Button size="sm" variant="ghost" onClick={onOpenBisect}>
                  <Bug className="h-3.5 w-3.5" />
                  {t("library.bisect")}
                </Button>
              </>
            )}
          </div>
        </div>
      }
    >
      <div className="relative flex min-h-0 flex-1 overflow-hidden">
        <div className="relative z-10 flex min-w-0 flex-1 flex-col">
          {/* Calm Group Filter & Organization Bar */}
          {mods.length > 0 && (
            <div className="flex items-center justify-between gap-2 border-b border-[var(--border-hairline)] bg-[var(--surface-rail)]/35 px-4 py-1.5">
              <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto no-scrollbar">
                <button
                  type="button"
                  onClick={() => setGroupFilter("__ALL__")}
                  className={cn(
                    "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-[11.5px] font-medium transition-colors cursor-pointer",
                    groupFilter === "__ALL__"
                      ? "bg-[var(--accent-soft)] text-[var(--accent)] ring-1 ring-inset ring-[var(--accent-border)]"
                      : "text-[var(--text-secondary)] hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]"
                  )}
                >
                  <span>{t("groups.all")}</span>
                  <span className="text-[10.5px] opacity-70 tabular-nums">{orderedMods.length}</span>
                </button>

                {groups.map((g) => {
                  const active = groupFilter === g.id;
                  const count = g.mod_ids.length;
                  return (
                    <button
                      key={g.id}
                      type="button"
                      data-drop-group={g.id}
                      onClick={() => setGroupFilter(active ? "__ALL__" : g.id)}
                      className={cn(
                        "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-[11.5px] font-medium transition-all cursor-pointer",
                        dropTargetGroupId === g.id
                          ? "ring-2 ring-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)] scale-[1.03]"
                          : active
                            ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] ring-1 ring-inset ring-[var(--border-strong)] shadow-xs"
                            : "text-[var(--text-secondary)] hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]"
                      )}
                    >
                      <span
                        className="h-2 w-2 shrink-0 rounded-full"
                        style={{ backgroundColor: g.color }}
                      />
                      <span className="max-w-[120px] truncate">{g.name}</span>
                      <span className="text-[10.5px] opacity-65 tabular-nums">{count}</span>
                    </button>
                  );
                })}

                {ungroupedTotalCount > 0 && (
                  <button
                    type="button"
                    data-drop-group={DEFAULT_GROUP_ID}
                    onClick={() =>
                      setGroupFilter(groupFilter === DEFAULT_GROUP_ID ? "__ALL__" : DEFAULT_GROUP_ID)
                    }
                    className={cn(
                      "inline-flex h-6 shrink-0 items-center gap-1.5 rounded-full px-2.5 text-[11.5px] font-medium transition-all cursor-pointer",
                      dropTargetGroupId === DEFAULT_GROUP_ID
                        ? "ring-2 ring-[var(--accent)] bg-[var(--accent-soft)] text-[var(--accent)]"
                        : groupFilter === DEFAULT_GROUP_ID
                          ? "bg-[var(--surface-elevated)] text-[var(--text-primary)] ring-1 ring-inset ring-[var(--border-strong)] shadow-xs"
                          : "text-[var(--text-muted)] hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]"
                    )}
                  >
                    <span>{t("groups.defaultName")}</span>
                    <span className="text-[10.5px] opacity-65 tabular-nums">
                      {ungroupedTotalCount}
                    </span>
                  </button>
                )}
              </div>

              <div className="flex shrink-0 items-center gap-1">
                {localUpdateCount > 0 && (
                  <Button
                    size="sm"
                    variant="accent"
                    disabled={busy}
                    title={t("localSource.syncAllTitle")}
                    onClick={onSyncAllLocalSources}
                    className="h-6 px-2 text-[11px]"
                  >
                    <FolderSync className="h-3 w-3" />
                    {t("localSource.syncAllBtn", { count: localUpdateCount })}
                  </Button>
                )}
                {ungroupedTotalCount > 0 && groups.length > 0 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    title={t("groups.autoCategorizeTitle")}
                    onClick={onAutoCategorize}
                    className="h-6 px-2 text-[11px]"
                  >
                    <Wand2 className="h-3 w-3 text-[var(--accent)]" />
                    {t("groups.autoCategorize")}
                  </Button>
                )}
                {groups.length > 0 && (
                  <Button
                    size="sm"
                    variant="ghost"
                    title={t("groups.syncOrderTitle")}
                    onClick={onSyncOrderByGroups}
                    className="h-6 px-2 text-[11px]"
                  >
                    <ArrowUpDown className="h-3 w-3" />
                    {t("groups.syncOrder")}
                  </Button>
                )}
                <Button
                  size="sm"
                  variant="ghost"
                  onClick={() => {
                    setEditingGroup(null);
                    setGroupModalOpen(true);
                  }}
                  className="h-6 px-2 text-[11px]"
                >
                  <Plus className="h-3 w-3" />
                  {t("groups.newGroup")}
                </Button>
                {hasVisibleCollapsedToggle && (
                  <Button
                    size="icon"
                    variant="ghost"
                    aria-expanded={allSectionsExpanded}
                    title={allSectionsExpanded ? t("groups.collapseAll") : t("groups.expandAll")}
                    aria-label={allSectionsExpanded ? t("groups.collapseAll") : t("groups.expandAll")}
                    onClick={handleToggleAllSections}
                    className="h-6 w-6"
                  >
                    {allSectionsExpanded ? (
                      <ChevronsDownUp className="h-3.5 w-3.5" />
                    ) : (
                      <ChevronsUpDown className="h-3.5 w-3.5" />
                    )}
                  </Button>
                )}
              </div>
            </div>
          )}

          <div className="min-h-0 flex-1 overflow-y-auto px-3 py-2.5 pb-16">
            {filteredMods.length === 0 && (layoutMode === "flat" || groupedSections.length === 0) ? (
              <EmptyState
                icon={<Layers className="h-5 w-5" />}
                title={t("library.emptyTitle")}
                description={t("library.emptyDesc")}
              />
            ) : layoutMode === "grouped" ? (
              <div className="space-y-3">
                {groupedSections.map((section) => {
                  const groupMods = section.allMods;
                  const enabledInGroup = groupMods.filter((m) => m.enabled).length;
                  const totalInGroup = groupMods.length;
                  const groupBytes = groupMods.reduce((sum, m) => sum + (m.total_bytes || 0), 0);
                  const checkedInGroup = groupMods.filter((m) => selectedIds.has(m.id)).length;
                  const groupCheckState: boolean | "indeterminate" =
                    totalInGroup > 0 && checkedInGroup === totalInGroup
                      ? true
                      : checkedInGroup > 0
                        ? "indeterminate"
                        : false;
                  const isDropTarget = dropTargetGroupId === section.id;
                  const grp = section.group;
                  const grpIdx = grp ? groups.findIndex((g) => g.id === grp.id) : -1;
                  const isBeingReordered = grp !== null && groupReorderDrag?.groupId === grp.id;
                  const insertBefore =
                    grp !== null &&
                    groupReorderTarget?.groupId === grp.id &&
                    groupReorderTarget.position === "before";
                  const insertAfter =
                    grp !== null &&
                    groupReorderTarget?.groupId === grp.id &&
                    groupReorderTarget.position === "after";

                  return (
                    <section
                      key={section.id}
                      data-drop-group={section.id}
                      data-reorder-group-id={grp ? grp.id : undefined}
                      className={cn(
                        "hd2-group-section relative overflow-hidden rounded-2xl border transition-[border-color,background-color,box-shadow,opacity,transform] duration-150",
                        isBeingReordered && "opacity-45 scale-[0.99]",
                        isDropTarget
                          ? "border-[var(--accent)] bg-[var(--accent-soft)]/30 ring-2 ring-[var(--accent)]/40"
                          : "border-[var(--border-hairline)] bg-[var(--surface-card)]/55"
                      )}
                    >
                      {insertBefore && (
                        <div className="pointer-events-none absolute inset-x-3 top-0 z-20 h-[2.5px] rounded-full bg-[var(--accent)] shadow-[0_0_8px_var(--accent)]" />
                      )}
                      {insertAfter && (
                        <div className="pointer-events-none absolute inset-x-3 bottom-0 z-20 h-[2.5px] rounded-full bg-[var(--accent)] shadow-[0_0_8px_var(--accent)]" />
                      )}

                      {/* Clean, serene Group Header — keep `border-b` always mounted and transition
                          `border-transparent <-> border-[var(--border-hairline)]` so dark-mode
                          `currentColor` white never flashes during group expand. */}
                      <div
                        onContextMenu={() => openGroupContextMenu(section)}
                        className={cn(
                          "group/hdr flex items-center justify-between gap-3 border-b px-3 py-2 bg-[var(--surface-rail)]/45 transition-colors",
                          section.collapsed
                            ? "border-transparent"
                            : "border-[var(--border-hairline)]"
                        )}
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-2">
                          {/* Direct Pointer Drag Handle to Reorder Groups */}
                          {grp && groups.length >= 2 && (
                            <div
                              onPointerDown={(e) => handlePointerGroupReorderStart(e, grp)}
                              onClick={(e) => e.stopPropagation()}
                              title={t("groups.dragGroupHint")}
                              className="flex h-6 w-4 shrink-0 items-center justify-center rounded text-[var(--text-muted)] opacity-35 transition-opacity group-hover/hdr:opacity-90 cursor-grab active:cursor-grabbing touch-none"
                            >
                              <GripVertical className="h-3.5 w-3.5" />
                            </div>
                          )}

                          {batchMode && (
                            <label
                              onClick={(e) => e.stopPropagation()}
                              className="flex h-7 w-7 shrink-0 items-center justify-center rounded-lg hover:bg-[var(--surface-subtle)] cursor-pointer"
                            >
                              <Checkbox
                                aria-label={section.name}
                                disabled={totalInGroup === 0}
                                checked={groupCheckState}
                                onCheckedChange={(v) => toggleSelectGroup(groupMods, v === true)}
                              />
                            </label>
                          )}

                          <button
                            type="button"
                            aria-expanded={!section.collapsed}
                            onClick={() => {
                              if (hasActiveTextOrStatusFilter) {
                                setFilterCollapsedIds((prev) => {
                                  const next = new Set(prev);
                                  if (next.has(section.id)) next.delete(section.id);
                                  else next.add(section.id);
                                  return next;
                                });
                              } else if (grp) {
                                onToggleGroupCollapsed(grp.id, !section.collapsed);
                              } else {
                                toggleDefaultCollapsed();
                              }
                            }}
                            className="flex min-w-0 flex-1 items-center gap-2 text-left cursor-pointer"
                          >
                            <ChevronDown
                              className={cn(
                                "h-3.5 w-3.5 shrink-0 text-[var(--text-muted)] transition-transform duration-200 ease-[cubic-bezier(0.22,1,0.36,1)] motion-reduce:transition-none",
                                section.collapsed && "-rotate-90"
                              )}
                            />
                            <span
                              className="h-2.5 w-2.5 shrink-0 rounded-full"
                              style={{ backgroundColor: section.color }}
                            />
                            <span className="truncate text-[13px] font-semibold tracking-[-0.01em] text-[var(--text-primary)]">
                              {section.name}
                            </span>
                            <span className="shrink-0 rounded-full bg-[var(--surface-subtle)] px-2 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)] tabular-nums">
                              {enabledInGroup}/{totalInGroup}
                            </span>
                            {groupBytes > 0 && (
                              <span className="hidden shrink-0 text-[11px] text-[var(--text-muted)] tabular-nums sm:inline">
                                {formatBytes(groupBytes)}
                              </span>
                            )}
                            {isDropTarget && (
                              <Badge tone="accent" className="ml-1">
                                {t("groups.dropHint")}
                              </Badge>
                            )}
                          </button>
                        </div>

                        <div className="flex shrink-0 items-center gap-2">
                          {/* Group Master Switch */}
                          {totalInGroup > 0 && (
                            <div
                              onClick={(e) => e.stopPropagation()}
                              title={
                                enabledInGroup === totalInGroup
                                  ? t("groups.disableGroup")
                                  : t("groups.enableGroup")
                              }
                              className="flex items-center"
                            >
                              <Switch
                                checked={enabledInGroup > 0 && enabledInGroup === totalInGroup}
                                onCheckedChange={(v) =>
                                  onBatchToggle(
                                    groupMods.map((m) => m.id),
                                    v
                                  )
                                }
                              />
                            </div>
                          )}

                          {/* Group Batch Actions Dropdown */}
                          <DropdownMenu>
                            <DropdownMenuTrigger asChild>
                              <Button
                                size="icon"
                                variant="ghost"
                                className="h-7 w-7"
                                aria-label={`${section.name} · ${t("groups.batchProfileBtn")}`}
                              >
                                <MoreHorizontal className="h-3.5 w-3.5" />
                              </Button>
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end">
                              <DropdownMenuLabel>{section.name}</DropdownMenuLabel>
                              <DropdownMenuItem
                                disabled={totalInGroup === 0}
                                onSelect={() => toggleSelectGroup(groupMods, true)}
                              >
                                <CheckSquare className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                {t("groups.selectGroup")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                disabled={totalInGroup === 0}
                                onSelect={() =>
                                  onBatchToggle(
                                    groupMods.map((m) => m.id),
                                    true
                                  )
                                }
                              >
                                <Power className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                {t("groups.enableGroup")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                disabled={totalInGroup === 0}
                                onSelect={() =>
                                  onBatchToggle(
                                    groupMods.map((m) => m.id),
                                    false
                                  )
                                }
                              >
                                <Power className="h-3.5 w-3.5 text-[var(--text-muted)]" />
                                {t("groups.disableGroup")}
                              </DropdownMenuItem>
                              <DropdownMenuSeparator />
                              <DropdownMenuItem
                                disabled={totalInGroup < 2}
                                onSelect={() => onLockMods(groupMods.map((m) => m.id))}
                              >
                                <Lock className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                {t("groups.lockGroup")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                disabled={totalInGroup === 0}
                                onSelect={() => onUnlockMods(groupMods.map((m) => m.id))}
                              >
                                <Unlock className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                {t("groups.unlockGroup")}
                              </DropdownMenuItem>
                              <DropdownMenuItem
                                disabled={totalInGroup === 0}
                                onSelect={() => onExportMods(groupMods)}
                              >
                                <Upload className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                {t("groups.exportGroup")}
                              </DropdownMenuItem>

                              {grp && (
                                <>
                                  <DropdownMenuSeparator />
                                  <DropdownMenuItem
                                    disabled={grpIdx <= 0}
                                    onSelect={() => handleMoveGroupStep(grp.id, -1)}
                                  >
                                    <ArrowUp className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                    {t("groups.moveGroupUp")}
                                  </DropdownMenuItem>
                                  <DropdownMenuItem
                                    disabled={grpIdx === -1 || grpIdx >= groups.length - 1}
                                    onSelect={() => handleMoveGroupStep(grp.id, 1)}
                                  >
                                    <ArrowDown className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                    {t("groups.moveGroupDown")}
                                  </DropdownMenuItem>
                                  <DropdownMenuItem
                                    onSelect={() => {
                                      setEditingGroup(grp);
                                      setGroupModalOpen(true);
                                    }}
                                  >
                                    <Pencil className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                    {t("groups.editGroup")}
                                  </DropdownMenuItem>
                                  <DropdownMenuItem onSelect={() => onDeleteGroup(grp)}>
                                    <FolderKanban className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                                    {t("groups.deleteGroup")}
                                  </DropdownMenuItem>
                                </>
                              )}

                              <DropdownMenuSeparator />
                              <DropdownMenuItem
                                danger
                                disabled={totalInGroup === 0}
                                onSelect={() => onBatchDeleteMods(groupMods)}
                              >
                                <Trash2 className="h-3.5 w-3.5 text-rose-500" />
                                {t("groups.deleteGroupMods")}
                              </DropdownMenuItem>
                            </DropdownMenuContent>
                          </DropdownMenu>
                        </div>
                      </div>

                      {/* Smooth Intrinsic-Size Collapsible Group Body */}
                      <div
                        className="hd2-collapsible"
                        data-open={section.collapsed ? "false" : "true"}
                        aria-hidden={section.collapsed || undefined}
                        inert={section.collapsed}
                      >
                        <div className="p-1.5">
                          {section.mods.length === 0 ? (
                            <div className="py-5 text-center text-[11.5px] text-[var(--text-muted)]">
                              {t("groups.emptyGroup")}
                            </div>
                          ) : viewMode === "grid" ? (
                            <div className="grid grid-cols-1 gap-3 p-1.5 sm:grid-cols-2 xl:grid-cols-3">
                              {section.mods.map((mod) => (
                                <ModGridCard
                                  key={mod.id}
                                  mod={mod}
                                  batchMode={batchMode}
                                  isActive={mod.id === activeModId}
                                  isChecked={selectedIds.has(mod.id)}
                                  canPointerDragToGroup={true}
                                  onSelect={handleRowClick}
                                  onContextMenu={handleModContextMenuStable}
                                  onToggleEnabled={handleToggleModStable}
                                  onToggleChecked={toggleSelectOne}
                                  onPointerGroupDragStart={handlePointerGroupDragStable}
                                  onSyncLocalSource={handleSyncLocalSourceStable}
                                />
                              ))}
                            </div>
                          ) : (
                            <div className="divide-y divide-[var(--border-hairline)]/60">
                              {section.mods.map((mod) => (
                                <ModListRow
                                  key={mod.id}
                                  mod={mod}
                                  batchMode={batchMode}
                                  canDragReorder={false}
                                  canPointerDragToGroup={true}
                                  isActive={mod.id === activeModId}
                                  isChecked={selectedIds.has(mod.id)}
                                  groupColor={section.color}
                                  onSelect={handleRowClick}
                                  onContextMenu={handleModContextMenuStable}
                                  onToggleEnabled={handleToggleModStable}
                                  onToggleChecked={toggleSelectOne}
                                  onDragEndPersist={handleDragEndPersist}
                                  onPointerGroupDragStart={handlePointerGroupDragStable}
                                  onSyncLocalSource={handleSyncLocalSourceStable}
                                />
                              ))}
                            </div>
                          )}
                        </div>
                      </div>
                    </section>
                  );
                })}
              </div>
            ) : viewMode === "grid" ? (
              <div className="grid grid-cols-1 gap-3 px-2 py-1 sm:grid-cols-2 xl:grid-cols-3">
                {filteredMods.map((mod) => (
                  <ModGridCard
                    key={mod.id}
                    mod={mod}
                    batchMode={batchMode}
                    isActive={mod.id === activeModId}
                    isChecked={selectedIds.has(mod.id)}
                    canPointerDragToGroup={false}
                    onSelect={handleRowClick}
                    onContextMenu={handleModContextMenuStable}
                    onToggleEnabled={handleToggleModStable}
                    onToggleChecked={toggleSelectOne}
                    onSyncLocalSource={handleSyncLocalSourceStable}
                  />
                ))}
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
                    batchMode={batchMode}
                    canDragReorder={true}
                    canPointerDragToGroup={false}
                    isActive={mod.id === activeModId}
                    isChecked={selectedIds.has(mod.id)}
                    groupColor={modToGroup.get(mod.id)?.color}
                    onSelect={handleRowClick}
                    onContextMenu={handleModContextMenuStable}
                    onToggleEnabled={handleToggleModStable}
                    onToggleChecked={toggleSelectOne}
                    onDragEndPersist={handleDragEndPersist}
                    onSyncLocalSource={handleSyncLocalSourceStable}
                  />
                ))}
              </Reorder.Group>
            ) : (
              <div className="divide-y divide-[var(--border-hairline)]">
                {filteredMods.map((mod) => (
                  <ModListRow
                    key={mod.id}
                    mod={mod}
                    batchMode={batchMode}
                    canDragReorder={false}
                    canPointerDragToGroup={false}
                    isActive={mod.id === activeModId}
                    isChecked={selectedIds.has(mod.id)}
                    groupColor={modToGroup.get(mod.id)?.color}
                    onSelect={handleRowClick}
                    onContextMenu={handleModContextMenuStable}
                    onToggleEnabled={handleToggleModStable}
                    onToggleChecked={toggleSelectOne}
                    onDragEndPersist={handleDragEndPersist}
                    onSyncLocalSource={handleSyncLocalSourceStable}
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
                  {dirtyBannerText}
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
          busy={busy}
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
          onReplaceFromFile={onReplaceModFromFile}
          onReplaceFromFolder={onReplaceModFromFolder}
          onOpenLocalSource={onOpenLocalSource}
          onSyncLocalSource={onSyncLocalSource}
          onClearLocalSource={onClearLocalSource}
        />

        <GroupEditModal
          open={groupModalOpen}
          editingGroup={editingGroup}
          onClose={() => setGroupModalOpen(false)}
          onSubmit={async (name, color) => {
            if (editingGroup) {
              await onUpdateGroup({ groupId: editingGroup.id, name, color });
            } else {
              await onCreateGroup(name, color);
            }
          }}
        />

        {/* Floating frosted-glass drag badge for pointer-event drag-to-group */}
        {pointerDrag && (
          <div
            style={{ left: `${pointerDrag.x + 14}px`, top: `${pointerDrag.y + 14}px` }}
            className="pointer-events-none fixed z-[80] flex max-w-[240px] items-center gap-2 rounded-xl border border-[var(--accent-border)] bg-[var(--surface-elevated)]/95 px-3 py-1.5 text-xs font-medium text-[var(--text-primary)] shadow-xl backdrop-blur-xl"
          >
            <FolderInput className="h-3.5 w-3.5 shrink-0 text-[var(--accent)]" />
            <span className="truncate">{pointerDrag.label}</span>
          </div>
        )}

        {/* Floating frosted-glass drag badge for pointer-event drag-to-reorder groups */}
        {groupReorderDrag && (
          <div
            style={{ left: `${groupReorderDrag.x + 14}px`, top: `${groupReorderDrag.y + 14}px` }}
            className="pointer-events-none fixed z-[80] flex max-w-[240px] items-center gap-2 rounded-xl border border-[var(--accent-border)] bg-[var(--surface-elevated)]/95 px-3 py-1.5 text-xs font-semibold text-[var(--text-primary)] shadow-xl backdrop-blur-xl"
          >
            <span
              className="h-2.5 w-2.5 shrink-0 rounded-full"
              style={{ backgroundColor: groupReorderDrag.color }}
            />
            <span className="truncate">{groupReorderDrag.name}</span>
          </div>
        )}
      </div>
    </PageShell>
  );
}
