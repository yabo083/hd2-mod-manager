import { useEffect, useMemo, useRef, useState } from "react";
import {
  FolderPlus,
  GripVertical,
  HardDrive,
  Layers,
  Lock,
  RefreshCw,
  Search,
  Sparkles,
  Trash2,
  Unlock,
} from "lucide-react";
import { AnimatePresence, Reorder, motion, useDragControls } from "motion/react";
import type { ArchiveConflict, DeployStatusSummary, ModMeta, OptionGroup } from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes, formatDateShort, toAssetUrl } from "@/lib/format";
import { EmptyState, PageShell } from "@/components/layout/PageShell";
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
  onToggleEnabled,
  onToggleChecked,
  onDragEndPersist,
}: {
  mod: ModMeta;
  canDrag: boolean;
  isActive: boolean;
  isChecked: boolean;
  onSelect: () => void;
  onToggleEnabled: (enabled: boolean) => void;
  onToggleChecked: (checked: boolean) => void;
  onDragEndPersist: () => void;
}) {
  const dragControls = useDragControls();
  const thumb = toAssetUrl(mod.preview_abs);

  const inner = (
    <div
      data-mod-row={mod.id}
      onClick={onSelect}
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

      <div onClick={(e) => e.stopPropagation()}>
        <Checkbox
          checked={isChecked}
          onCheckedChange={(v) => onToggleChecked(v === true)}
        />
      </div>

      <div onClick={(e) => e.stopPropagation()}>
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
              联动
            </Badge>
          )}
          {mod.conflict_count > 0 && (
            <Badge tone="warn">
              <Layers className="h-2.5 w-2.5" />
              叠加 ×{mod.conflict_count}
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
  activeModId,
  activeGroups,
  busy,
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
  onOpenDir,
  onOpenLink,
}: {
  mods: ModMeta[];
  status: DeployStatusSummary;
  activeModId: string | null;
  activeGroups: OptionGroup[];
  busy: boolean;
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
  onOpenDir: (path: string) => void;
  onOpenLink: (url: string) => void;
}) {
  const [search, setSearch] = useState("");
  const [filterMode, setFilterMode] = useState<FilterMode>("all");
  const [categoryFilter, setCategoryFilter] = useState("__ALL__");
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set());
  const [importMenuOpen, setImportMenuOpen] = useState(false);

  const [orderedMods, setOrderedMods] = useState<ModMeta[]>(mods);
  const dirtyOrderRef = useRef(false);
  const searchInputRef = useRef<HTMLInputElement>(null);

  useEffect(() => {
    setOrderedMods(mods);
    dirtyOrderRef.current = false;
  }, [mods]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        e.preventDefault();
        searchInputRef.current?.focus();
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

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
  const allVisibleSelected =
    visibleIds.length > 0 && visibleIds.every((id) => selectedIds.has(id));

  const toggleSelectAll = (checked: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) visibleIds.forEach((id) => next.add(id));
      else visibleIds.forEach((id) => next.delete(id));
      return next;
    });
  };

  const toggleSelectOne = (id: string, checked: boolean) => {
    setSelectedIds((prev) => {
      const next = new Set(prev);
      if (checked) next.add(id);
      else next.delete(id);
      return next;
    });
  };

  const handleReorderLive = (nextOrder: ModMeta[]) => {
    setOrderedMods(nextOrder);
    dirtyOrderRef.current = true;
  };

  const handleDragEndPersist = () => {
    if (!dirtyOrderRef.current) return;
    dirtyOrderRef.current = false;
    onReorderMods(orderedMods.map((m) => m.id));
  };

  const handleMoveEdge = (modId: string, edge: "top" | "bottom") => {
    const ids = orderedMods.map((m) => m.id).filter((id) => id !== modId);
    const next = edge === "top" ? [modId, ...ids] : [...ids, modId];
    onReorderMods(next);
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
      { value: "__ALL__", label: "全部分类" },
      { value: "__UNCATEGORIZED__", label: "未分类" },
      ...categories.map((c) => ({ value: c, label: c })),
    ],
    [categories]
  );

  return (
    <PageShell
      header={
        <>
          <div className="relative flex-1 max-w-sm">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
            <Input
              ref={searchInputRef}
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder={`搜索 ${mods.length} 个 Mod...`}
              className="pl-8 pr-12"
            />
            <kbd className="pointer-events-none absolute right-2 top-1/2 -translate-y-1/2 rounded border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-1.5 py-0.5 font-mono-code text-[10px] text-[var(--text-muted)]">
              Ctrl K
            </kbd>
          </div>

          <SegmentedControl
            value={filterMode}
            onChange={setFilterMode}
            layoutId="library-filter-seg"
            options={[
              { value: "all", label: "全部" },
              { value: "enabled", label: "已启用" },
              { value: "conflict", label: "叠加" },
            ]}
          />

          <Select
            value={categoryFilter}
            onValueChange={setCategoryFilter}
            options={categoryOptions}
            className="w-28"
          />

          <div className="flex-1" />

          <div className="relative">
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => setImportMenuOpen((v) => !v)}
            >
              <FolderPlus className="h-3.5 w-3.5" />
              导入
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
                    className="absolute right-0 top-9.5 z-40 w-48 rounded-xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] p-1 shadow-xl backdrop-blur-xl"
                  >
                    <button
                      type="button"
                      onClick={() => {
                        setImportMenuOpen(false);
                        onImportFiles();
                      }}
                      className="flex w-full items-center rounded-lg px-3 py-2 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-subtle)] cursor-pointer"
                    >
                      导入压缩包 (.zip / .7z / .rar)
                    </button>
                    <button
                      type="button"
                      onClick={() => {
                        setImportMenuOpen(false);
                        onImportFolder();
                      }}
                      className="flex w-full items-center rounded-lg px-3 py-2 text-left text-xs text-[var(--text-primary)] hover:bg-[var(--surface-subtle)] cursor-pointer"
                    >
                      导入 Mod 文件夹
                    </button>
                  </motion.div>
                </>
              )}
            </AnimatePresence>
          </div>

          <Button variant="ghost" disabled={busy} onClick={onPurge} title="清除游戏目录内全部 patch">
            <Trash2 className="h-3.5 w-3.5" />
            清除
          </Button>

          <Button
            variant={status.is_dirty ? "accent" : "primary"}
            disabled={busy}
            onClick={onDeploy}
          >
            <RefreshCw className={cn("h-3.5 w-3.5", busy && "animate-spin")} />
            {status.is_dirty ? "应用变更" : "应用到游戏"}
          </Button>
        </>
      }
      subbar={
        <div className="flex w-full items-center gap-3 text-xs">
          <label className="inline-flex items-center gap-2 cursor-pointer text-[var(--text-secondary)]">
            <Checkbox
              checked={allVisibleSelected}
              onCheckedChange={(v) => toggleSelectAll(v === true)}
            />
            <span>全选</span>
          </label>

          {selectedArray.length > 0 ? (
            <div className="flex items-center gap-1.5">
              <Badge tone="accent">已选 {selectedArray.length}</Badge>
              <Button size="sm" variant="ghost" onClick={() => onBatchToggle(selectedArray, true)}>
                启用
              </Button>
              <Button size="sm" variant="ghost" onClick={() => onBatchToggle(selectedArray, false)}>
                禁用
              </Button>
              <Button
                size="sm"
                variant="ghost"
                disabled={selectedArray.length < 2}
                onClick={() => onLockMods(selectedArray)}
              >
                <Lock className="h-3 w-3" />
                锁定联动
              </Button>
              <Button size="sm" variant="ghost" onClick={() => onUnlockMods(selectedArray)}>
                <Unlock className="h-3 w-3" />
                解锁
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
                  ? "未配置目录"
                  : status.can_hardlink
                    ? "NTFS 硬链接"
                    : "跨盘复制"}
              </Badge>
              <span className="truncate text-[var(--text-muted)] tabular-nums">
                {status.total_patch_files} 个 patch · {formatBytes(status.total_bytes)}
                {status.conflicts.length > 0 && ` · ${status.conflicts.length} 处档案叠加`}
              </span>
            </>
          )}
        </div>
      }
    >
      <div className="relative flex min-h-0 flex-1">
        <div className="relative flex min-w-0 flex-1 flex-col">
          <div className="min-h-0 flex-1 overflow-y-auto px-3 py-2.5 pb-16">
            {filteredMods.length === 0 ? (
              <EmptyState
                icon={<Layers className="h-5 w-5" />}
                title="没有匹配的 Mod"
                description="可直接拖入 .zip / .7z / 文件夹导入，或前往「探索市场」一键发现与下载。"
              />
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
                    onToggleEnabled={(v) => onToggleMod(mod.id, v)}
                    onToggleChecked={(v) => toggleSelectOne(mod.id, v)}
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
                    onToggleEnabled={(v) => onToggleMod(mod.id, v)}
                    onToggleChecked={(v) => toggleSelectOne(mod.id, v)}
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
                  配置已变动，待同步到游戏目录
                </span>
                <Button
                  variant="accent"
                  size="sm"
                  disabled={busy}
                  onClick={onDeploy}
                  className="rounded-full px-3.5"
                >
                  <RefreshCw className={cn("h-3 w-3", busy && "animate-spin")} />
                  立即硬链接同步
                </Button>
              </motion.div>
            )}
          </AnimatePresence>
        </div>

        <AnimatePresence>
          {activeMod && (
            <DetailInspector
              key="detail-inspector"
              mod={activeMod}
              groups={activeGroups}
              categories={categories}
              conflicts={activeConflicts}
              onClose={onCloseDetail}
              onSaveMeta={onSaveModMeta}
              onSaveOptions={onSaveModOptions}
              onDelete={onDeleteMod}
              onOpenDir={onOpenDir}
              onOpenLink={onOpenLink}
              onJumpToMod={handleJumpToMod}
              onMoveEdge={handleMoveEdge}
            />
          )}
        </AnimatePresence>
      </div>
    </PageShell>
  );
}
