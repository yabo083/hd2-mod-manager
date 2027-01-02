import { useEffect, useRef, useState } from "react";
import {
  ArrowDownToLine,
  ArrowUpToLine,
  ExternalLink,
  FileArchive,
  FolderOpen,
  FolderSync,
  Link2,
  RefreshCw,
  Save,
  Trash2,
  Unlink,
  Upload,
  X,
} from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import type { ArchiveConflict, ModMeta, OptionGroup } from "@/lib/api";
import { formatBytes, toAssetUrl } from "@/lib/format";
import { useTranslation } from "react-i18next";
import { Badge, Button, Input, SegmentedControl, Switch, Textarea } from "@/components/ui/primitives";
import { OptionTree } from "@/components/OptionTree";
import { ConflictTimeline } from "@/components/ConflictTimeline";

type InspectorTab = "options" | "info" | "conflicts";

/**
 * Non-modal floating right-side drawer:
 * - Positioned fixed over the right edge so opening/closing causes ZERO list reflow.
 * - No dimmed backdrop and no pointer lock: background Mod list stays 100% visible & interactive.
 * - Clicking another Mod row seamlessly switches content in place; Escape closes when no modal is above it.
 */
export function DetailInspector({
  mod,
  groups,
  categories,
  conflicts,
  busy,
  onClose,
  onToggleEnabled,
  onSaveMeta,
  onSaveOptions,
  onDelete,
  onExport,
  onOpenDir,
  onOpenLink,
  onJumpToMod,
  onMoveEdge,
  onReplaceFromFile,
  onReplaceFromFolder,
  onOpenLocalSource,
  onSyncLocalSource,
  onClearLocalSource,
}: {
  mod: ModMeta | null;
  groups: OptionGroup[];
  categories: string[];
  conflicts: ArchiveConflict[];
  busy: boolean;
  onClose: () => void;
  onToggleEnabled: (modId: string, enabled: boolean) => void;
  onSaveMeta: (payload: {
    id: string;
    name: string;
    author: string;
    link: string;
    category: string;
    description: string;
  }) => Promise<void>;
  onSaveOptions: (modId: string, nextGroups: OptionGroup[]) => Promise<void>;
  onDelete: (mod: ModMeta) => void;
  onExport: (mod: ModMeta) => void;
  onOpenDir: (path: string) => void;
  onOpenLink: (url: string) => void;
  onJumpToMod: (modId: string) => void;
  onMoveEdge: (modId: string, edge: "top" | "bottom") => void;
  onReplaceFromFile: (mod: ModMeta) => void;
  onReplaceFromFolder: (mod: ModMeta) => void;
  onOpenLocalSource: (mod: ModMeta) => void;
  onSyncLocalSource: (mod: ModMeta) => void;
  onClearLocalSource: (mod: ModMeta) => void;
}) {
  const { t } = useTranslation();
  const [tab, setTab] = useState<InspectorTab>("options");
  const [name, setName] = useState(mod?.name ?? "");
  const [author, setAuthor] = useState(mod?.author ?? "");
  const [link, setLink] = useState(mod?.link ?? "");
  const [category, setCategory] = useState(mod?.category ?? "");
  const [description, setDescription] = useState(mod?.description ?? "");
  const [saving, setSaving] = useState(false);
  const loadedModIdRef = useRef<string | null>(mod?.id ?? null);

  /**
   * Seed the form ONLY when the inspected Mod actually changes. Background snapshot refreshes
   * (snapshot_seq bumps, cover hydration, toggles elsewhere) must never wipe in-progress edits.
   */
  useEffect(() => {
    const nextId = mod?.id ?? null;
    if (loadedModIdRef.current === nextId) return;
    loadedModIdRef.current = nextId;
    if (mod) {
      setName(mod.name);
      setAuthor(mod.author);
      setLink(mod.link);
      setCategory(mod.category);
      setDescription(mod.description);
    }
  }, [mod]);

  // Dismiss on Escape ONLY when no blocking modal dialog or context menu is open above the drawer
  useEffect(() => {
    if (!mod) return;
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      if (document.querySelector('[role="dialog"], [role="alertdialog"]')) return;
      if (document.querySelector('[role="menu"][data-state="open"]')) return;
      e.preventDefault();
      onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [mod, onClose]);

  const previewUrl = mod ? toAssetUrl(mod.preview_abs) : null;

  const handleSave = async () => {
    if (!mod) return;
    setSaving(true);
    try {
      await onSaveMeta({ id: mod.id, name, author, link, category, description });
      const saved = { name, author, link, category, description };
      setName(saved.name.trim() || mod.id);
      setAuthor(saved.author.trim());
      setLink(saved.link.trim());
      setCategory(saved.category.trim());
      setDescription(saved.description.trim());
    } finally {
      setSaving(false);
    }
  };

  return (
    <AnimatePresence>
      {mod && (
        <motion.aside
          key="mod-detail-floating-drawer"
          aria-label={mod.name}
          initial={{ opacity: 0, x: 36 }}
          animate={{ opacity: 1, x: 0 }}
          exit={{ opacity: 0, x: 28 }}
          transition={{ type: "spring", stiffness: 460, damping: 36 }}
          className="fixed right-3 top-12 bottom-3 z-40 flex w-[410px] max-w-[calc(100vw-24px)] flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--surface-elevated)]/95 shadow-[0_18px_48px_rgba(0,0,0,0.28)] backdrop-blur-2xl"
        >
          {/* Identity header */}
          <div className="flex items-center gap-3 px-4 pt-4 pb-3">
            {previewUrl ? (
              <img
                src={previewUrl}
                alt=""
                className="h-11 w-11 shrink-0 rounded-xl border border-[var(--border-hairline)] object-cover"
              />
            ) : (
              <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] text-[11px] font-semibold text-[var(--text-muted)]">
                MOD
              </div>
            )}
            <div className="min-w-0 flex-1">
              <div
                title={mod.name}
                className="truncate text-[14.5px] font-semibold tracking-[-0.015em] text-[var(--text-primary)] select-text"
              >
                {mod.name}
              </div>
              <div className="mt-0.5 text-[11.5px] text-[var(--text-secondary)] tabular-nums">
                {formatBytes(mod.total_bytes)} · {t("inspector.orderPrefix", { order: mod.order })}
                {mod.author.trim() ? ` · ${mod.author.trim()}` : ""}
              </div>
            </div>

            <div className="flex shrink-0 items-center gap-2">
              <Switch
                aria-label={mod.enabled ? t("inspector.enabled") : t("inspector.disabled")}
                checked={mod.enabled}
                onCheckedChange={(v) => onToggleEnabled(mod.id, v)}
              />
              <Button
                variant="ghost"
                size="icon"
                onClick={onClose}
                title={t("inspector.closeTitle")}
                aria-label={t("titlebar.close")}
              >
                <X className="h-4 w-4" />
              </Button>
            </div>
          </div>

          {/* Motion gliding Segmented Tabs */}
          <div className="px-4 pb-3">
            <SegmentedControl
              value={tab}
              onChange={setTab}
              layoutId="inspector-tabs"
              className="w-full"
              options={[
                {
                  value: "options",
                  label:
                    mod.option_count > 1
                      ? t("inspector.tabOptionsCount", { count: mod.option_count })
                      : t("inspector.tabOptions"),
                },
                { value: "info", label: t("inspector.tabInfo") },
                {
                  value: "conflicts",
                  label:
                    conflicts.length > 0
                      ? t("inspector.tabConflictsCount", { count: conflicts.length })
                      : t("inspector.tabConflicts"),
                },
              ]}
            />
          </div>

          {/* Local Source Update Ready Quick Callout */}
          {mod.local_source_status?.state === "update_available" && (
            <div className="mx-4 mb-3 flex items-center justify-between gap-2 rounded-xl border border-[var(--accent-border)] bg-[var(--accent-soft)] px-3 py-2">
              <div className="min-w-0 flex-1">
                <div className="truncate text-xs font-semibold text-[var(--text-primary)]">
                  {t("localSource.inspectorBanner", {
                    file: mod.local_source_status.resolved_name ?? "",
                  })}
                </div>
              </div>
              <Button
                size="sm"
                variant="accent"
                disabled={busy}
                onClick={() => onSyncLocalSource(mod)}
              >
                <RefreshCw className={busy ? "h-3 w-3 animate-spin" : "h-3 w-3"} />
                {t("localSource.syncBtn")}
              </Button>
            </div>
          )}

          {/* Scrollable Body (overscroll-contain prevents scroll chaining to list underneath) */}
          <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-4 pb-4">
            {tab === "options" && (
              <OptionTree
                modDir={mod.mod_dir}
                groups={groups}
                onChange={(next) => void onSaveOptions(mod.id, next)}
              />
            )}

            {tab === "info" && (
              <div className="space-y-3">
                <div>
                  <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                    {t("inspector.fieldName")}
                  </label>
                  <Input value={name} onChange={(e) => setName(e.target.value)} />
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                    {t("inspector.fieldAuthor")}
                  </label>
                  <Input
                    value={author}
                    onChange={(e) => setAuthor(e.target.value)}
                    placeholder={t("inspector.fieldAuthorPlaceholder")}
                  />
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                    {t("inspector.fieldLink")}
                  </label>
                  <div className="flex gap-1.5">
                    <Input
                      value={link}
                      onChange={(e) => setLink(e.target.value)}
                      placeholder={t("inspector.fieldLinkPlaceholder")}
                    />
                    <Button
                      variant="secondary"
                      size="icon"
                      disabled={!link.trim().startsWith("https://")}
                      onClick={() => onOpenLink(link.trim())}
                      title={t("inspector.openInBrowser")}
                    >
                      <ExternalLink className="h-3.5 w-3.5" />
                    </Button>
                  </div>
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                    {t("inspector.fieldCategory")}
                  </label>
                  <Input
                    list="hd2mm-categories"
                    value={category}
                    onChange={(e) => setCategory(e.target.value)}
                    placeholder={t("inspector.fieldCategoryPlaceholder")}
                  />
                  <datalist id="hd2mm-categories">
                    {categories.map((c) => (
                      <option key={c} value={c} />
                    ))}
                  </datalist>
                </div>
                <div>
                  <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                    {t("inspector.fieldDesc")}
                  </label>
                  <Textarea
                    rows={4}
                    value={description}
                    onChange={(e) => setDescription(e.target.value)}
                    placeholder={t("inspector.fieldDescPlaceholder")}
                  />
                </div>
                <Button variant="primary" className="w-full" disabled={saving} onClick={handleSave}>
                  <Save className="h-3.5 w-3.5" />
                  {saving ? t("inspector.saving") : t("inspector.saveMeta")}
                </Button>

                {/* Local Update Source & Manual In-Place Replace Card */}
                <div className="space-y-2.5 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] p-3">
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                      <FolderSync className="h-3.5 w-3.5 text-[var(--accent)]" />
                      <span>{t("localSource.sectionTitle")}</span>
                    </div>
                    {mod.local_source && mod.local_source_status && (
                      <Badge
                        tone={
                          mod.local_source_status.state === "update_available"
                            ? "accent"
                            : mod.local_source_status.state === "missing"
                              ? "danger"
                              : "ok"
                        }
                      >
                        {mod.local_source_status.state === "update_available"
                          ? t("localSource.statusUpdateReady")
                          : mod.local_source_status.state === "missing"
                            ? t("localSource.statusMissing")
                            : t("localSource.statusUpToDate")}
                      </Badge>
                    )}
                  </div>

                  {mod.local_source ? (
                    <>
                      <div className="space-y-1 rounded-lg bg-[var(--surface-subtle)] px-2.5 py-2 text-[11px]">
                        <div
                          title={mod.local_source.path}
                          className="truncate font-mono-code text-[var(--text-primary)] select-text"
                        >
                          {mod.local_source.path}
                        </div>
                        <div className="flex flex-wrap items-center gap-1.5 text-[var(--text-secondary)]">
                          {mod.local_source.pattern && (
                            <span className="rounded bg-[var(--surface-elevated)] px-1.5 py-0.5 font-mono-code text-[10.5px]">
                              {mod.local_source.pattern}
                            </span>
                          )}
                          {mod.local_source.auto_sync && (
                            <Badge tone="accent">{t("localSource.autoSyncTag")}</Badge>
                          )}
                          {mod.local_source_status?.resolved_name && (
                            <span className="truncate opacity-85">
                              → {mod.local_source_status.resolved_name}
                            </span>
                          )}
                        </div>
                      </div>
                      <div className="flex items-center gap-1.5">
                        <Button
                          size="sm"
                          variant={
                            mod.local_source_status?.state === "update_available"
                              ? "accent"
                              : "secondary"
                          }
                          disabled={busy || mod.local_source_status?.state === "missing"}
                          onClick={() => onSyncLocalSource(mod)}
                          className="flex-1"
                        >
                          <RefreshCw className={busy ? "h-3 w-3 animate-spin" : "h-3 w-3"} />
                          {t("localSource.syncBtn")}
                        </Button>
                        <Button
                          size="sm"
                          variant="secondary"
                          disabled={busy}
                          onClick={() => onOpenLocalSource(mod)}
                        >
                          {t("localSource.editBtn")}
                        </Button>
                        <Button
                          size="sm"
                          variant="ghost"
                          disabled={busy}
                          title={t("localSource.clearBtn")}
                          aria-label={t("localSource.clearBtn")}
                          onClick={() => onClearLocalSource(mod)}
                        >
                          <Unlink className="h-3.5 w-3.5" />
                        </Button>
                      </div>
                    </>
                  ) : (
                    <>
                      <p className="text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                        {t("localSource.unboundHint")}
                      </p>
                      <Button
                        size="sm"
                        variant="secondary"
                        disabled={busy}
                        onClick={() => onOpenLocalSource(mod)}
                        className="w-full"
                      >
                        <Link2 className="h-3.5 w-3.5" />
                        {t("localSource.bindBtn")}
                      </Button>
                    </>
                  )}

                  <div className="flex items-center gap-1.5 border-t border-[var(--border-hairline)] pt-2">
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => onReplaceFromFile(mod)}
                      className="flex-1"
                    >
                      <FileArchive className="h-3 w-3" />
                      {t("localSource.replaceFileBtn")}
                    </Button>
                    <Button
                      size="sm"
                      variant="ghost"
                      disabled={busy}
                      onClick={() => onReplaceFromFolder(mod)}
                      className="flex-1"
                    >
                      <FolderOpen className="h-3 w-3" />
                      {t("localSource.replaceFolderBtn")}
                    </Button>
                  </div>
                </div>
              </div>
            )}

            {tab === "conflicts" && (
              <ConflictTimeline
                conflicts={conflicts}
                currentModId={mod.id}
                onSelectMod={onJumpToMod}
              />
            )}
          </div>

          {/* Bottom Action Bar */}
          <div className="flex items-center gap-1.5 border-t border-[var(--border-hairline)] bg-[var(--surface-rail)]/80 px-4 py-2.5">
            <Button
              variant="secondary"
              size="icon"
              title={t("inspector.moveTopTitle")}
              onClick={() => onMoveEdge(mod.id, "top")}
            >
              <ArrowUpToLine className="h-3.5 w-3.5" />
            </Button>
            <Button
              variant="secondary"
              size="icon"
              title={t("inspector.moveBottomTitle")}
              onClick={() => onMoveEdge(mod.id, "bottom")}
            >
              <ArrowDownToLine className="h-3.5 w-3.5" />
            </Button>
            <Button variant="secondary" className="flex-1" onClick={() => onOpenDir(mod.mod_dir)}>
              <FolderOpen className="h-3.5 w-3.5" />
              {t("inspector.openDir")}
            </Button>
            <Button variant="secondary" onClick={() => onExport(mod)}>
              <Upload className="h-3.5 w-3.5" />
              {t("inspector.exportMod")}
            </Button>
            <Button variant="danger-ghost" onClick={() => onDelete(mod)}>
              <Trash2 className="h-3.5 w-3.5" />
              {t("inspector.deleteMod")}
            </Button>
          </div>
        </motion.aside>
      )}
    </AnimatePresence>
  );
}
