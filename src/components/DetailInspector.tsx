import { useEffect, useRef, useState } from "react";
import * as DialogPrimitive from "@radix-ui/react-dialog";
import {
  ArrowDownToLine,
  ArrowUpToLine,
  ExternalLink,
  FolderOpen,
  Save,
  Trash2,
  X,
} from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import type { ArchiveConflict, ModMeta, OptionGroup } from "@/lib/api";
import { formatBytes, toAssetUrl } from "@/lib/format";
import { Button, Input, SegmentedControl, Switch, Textarea } from "@/components/ui/primitives";
import { OptionTree } from "@/components/OptionTree";
import { ConflictTimeline } from "@/components/ConflictTimeline";

type InspectorTab = "options" | "info" | "conflicts";

export function DetailInspector({
  mod,
  groups,
  categories,
  conflicts,
  onClose,
  onToggleEnabled,
  onSaveMeta,
  onSaveOptions,
  onDelete,
  onOpenDir,
  onOpenLink,
  onJumpToMod,
  onMoveEdge,
}: {
  mod: ModMeta | null;
  groups: OptionGroup[];
  categories: string[];
  conflicts: ArchiveConflict[];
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
  onOpenDir: (path: string) => void;
  onOpenLink: (url: string) => void;
  onJumpToMod: (modId: string) => void;
  onMoveEdge: (modId: string, edge: "top" | "bottom") => void;
}) {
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
    <DialogPrimitive.Root open={!!mod} onOpenChange={(open) => !open && onClose()}>
      <AnimatePresence>
        {mod && (
          <DialogPrimitive.Portal forceMount>
            <DialogPrimitive.Overlay asChild>
              <motion.div
                initial={{ opacity: 0 }}
                animate={{ opacity: 1 }}
                exit={{ opacity: 0 }}
                transition={{ duration: 0.16 }}
                className="fixed inset-0 z-50 bg-black/42 backdrop-blur-[4px]"
              />
            </DialogPrimitive.Overlay>

            <DialogPrimitive.Content asChild>
              <motion.div
                initial={{ opacity: 0, scale: 0.96, y: 8 }}
                animate={{ opacity: 1, scale: 1, y: 0 }}
                exit={{ opacity: 0, scale: 0.97, y: 6 }}
                transition={{ type: "spring", stiffness: 460, damping: 34 }}
                className="fixed left-1/2 top-1/2 z-50 flex h-[min(80vh,680px)] w-[92vw] max-w-2xl -translate-x-1/2 -translate-y-1/2 flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] shadow-2xl focus:outline-none"
              >
                {/* Identity header */}
                <div className="flex items-center gap-3.5 px-5 pt-4 pb-3">
                  {previewUrl ? (
                    <img
                      src={previewUrl}
                      alt=""
                      className="h-12 w-12 shrink-0 rounded-xl border border-[var(--border-hairline)] object-cover"
                    />
                  ) : (
                    <div className="flex h-12 w-12 shrink-0 items-center justify-center rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] text-[11px] font-semibold text-[var(--text-muted)]">
                      MOD
                    </div>
                  )}
                  <div className="min-w-0 flex-1">
                    <DialogPrimitive.Title
                      title={mod.name}
                      className="truncate text-[15.5px] font-semibold tracking-[-0.015em] text-[var(--text-primary)] select-text"
                    >
                      {mod.name}
                    </DialogPrimitive.Title>
                    <DialogPrimitive.Description className="mt-0.5 text-xs text-[var(--text-secondary)] tabular-nums">
                      {formatBytes(mod.total_bytes)} · 排序 #{mod.order}
                      {mod.author.trim() ? ` · ${mod.author.trim()}` : ""}
                    </DialogPrimitive.Description>
                  </div>

                  <div className="flex shrink-0 items-center gap-3">
                    <label className="inline-flex items-center gap-2 text-xs text-[var(--text-secondary)] cursor-pointer select-none">
                      <span>{mod.enabled ? "已启用" : "未启用"}</span>
                      <Switch
                        checked={mod.enabled}
                        onCheckedChange={(v) => onToggleEnabled(mod.id, v)}
                      />
                    </label>
                    <DialogPrimitive.Close asChild>
                      <Button variant="ghost" size="icon" title="关闭 (Esc)" aria-label="关闭">
                        <X className="h-4 w-4" />
                      </Button>
                    </DialogPrimitive.Close>
                  </div>
                </div>

                {/* Motion gliding Segmented Tabs */}
                <div className="px-5 pb-3">
                  <SegmentedControl
                    value={tab}
                    onChange={setTab}
                    layoutId="inspector-tabs"
                    className="w-full"
                    options={[
                      {
                        value: "options",
                        label: mod.option_count > 1 ? `选项 (${mod.option_count})` : "选项",
                      },
                      { value: "info", label: "详情" },
                      {
                        value: "conflicts",
                        label: conflicts.length > 0 ? `叠加 (${conflicts.length})` : "叠加",
                      },
                    ]}
                  />
                </div>

                {/* Scrollable Body (overscroll-contain prevents scroll chaining to list underneath) */}
                <div className="min-h-0 flex-1 overflow-y-auto overscroll-contain px-5 pb-4">
                  {tab === "options" && (
                    <OptionTree
                      modDir={mod.mod_dir}
                      groups={groups}
                      onChange={(next) => void onSaveOptions(mod.id, next)}
                    />
                  )}

                  {tab === "info" && (
                    <div className="space-y-3">
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div>
                          <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                            名称
                          </label>
                          <Input value={name} onChange={(e) => setName(e.target.value)} />
                        </div>
                        <div>
                          <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                            作者
                          </label>
                          <Input
                            value={author}
                            onChange={(e) => setAuthor(e.target.value)}
                            placeholder="填写作者名称"
                          />
                        </div>
                      </div>
                      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                        <div>
                          <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                            来源链接
                          </label>
                          <div className="flex gap-1.5">
                            <Input
                              value={link}
                              onChange={(e) => setLink(e.target.value)}
                              placeholder="Nexus / AyakaMods / GitHub 链接"
                            />
                            <Button
                              variant="secondary"
                              size="icon"
                              disabled={!link.trim().startsWith("https://")}
                              onClick={() => onOpenLink(link.trim())}
                              title="在系统浏览器打开"
                            >
                              <ExternalLink className="h-3.5 w-3.5" />
                            </Button>
                          </div>
                        </div>
                        <div>
                          <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                            分类
                          </label>
                          <Input
                            list="hd2mm-categories"
                            value={category}
                            onChange={(e) => setCategory(e.target.value)}
                            placeholder="未分类（可输入新分类）"
                          />
                          <datalist id="hd2mm-categories">
                            {categories.map((c) => (
                              <option key={c} value={c} />
                            ))}
                          </datalist>
                        </div>
                      </div>
                      <div>
                        <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                          简介
                        </label>
                        <Textarea
                          rows={5}
                          value={description}
                          onChange={(e) => setDescription(e.target.value)}
                          placeholder="Mod 说明或注意事项..."
                        />
                      </div>
                      <div className="flex justify-end pt-1">
                        <Button variant="primary" disabled={saving} onClick={handleSave}>
                          <Save className="h-3.5 w-3.5" />
                          {saving ? "保存中..." : "保存元数据"}
                        </Button>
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
                <div className="flex items-center justify-between gap-2 border-t border-[var(--border-hairline)] bg-[var(--surface-rail)] px-5 py-3">
                  <div className="flex items-center gap-1.5">
                    <Button
                      variant="secondary"
                      size="sm"
                      title="移至加载顺序最顶（最先加载）"
                      onClick={() => onMoveEdge(mod.id, "top")}
                    >
                      <ArrowUpToLine className="h-3.5 w-3.5" />
                      置顶
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      title="移至加载顺序最底（最高覆盖优先级）"
                      onClick={() => onMoveEdge(mod.id, "bottom")}
                    >
                      <ArrowDownToLine className="h-3.5 w-3.5" />
                      置底
                    </Button>
                    <Button
                      variant="secondary"
                      size="sm"
                      onClick={() => onOpenDir(mod.mod_dir)}
                    >
                      <FolderOpen className="h-3.5 w-3.5" />
                      打开目录
                    </Button>
                  </div>

                  <Button variant="danger-ghost" size="sm" onClick={() => onDelete(mod)}>
                    <Trash2 className="h-3.5 w-3.5" />
                    删除 Mod
                  </Button>
                </div>
              </motion.div>
            </DialogPrimitive.Content>
          </DialogPrimitive.Portal>
        )}
      </AnimatePresence>
    </DialogPrimitive.Root>
  );
}
