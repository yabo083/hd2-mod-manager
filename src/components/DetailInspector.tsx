import { useEffect, useRef, useState } from "react";
import { ArrowDownToLine, ArrowUpToLine, ExternalLink, FolderOpen, Save, Trash2, X } from "lucide-react";
import { motion } from "motion/react";
import type { ArchiveConflict, ModMeta, OptionGroup } from "@/lib/api";
import { formatBytes, toAssetUrl } from "@/lib/format";
import { Button, Input, SegmentedControl, Textarea } from "@/components/ui/primitives";
import { OptionTree } from "@/components/OptionTree";
import { ConflictTimeline } from "@/components/ConflictTimeline";

type InspectorTab = "options" | "info" | "conflicts";

export function DetailInspector({
  mod,
  groups,
  categories,
  conflicts,
  onClose,
  onSaveMeta,
  onSaveOptions,
  onDelete,
  onOpenDir,
  onOpenLink,
  onJumpToMod,
  onMoveEdge,
}: {
  mod: ModMeta;
  groups: OptionGroup[];
  categories: string[];
  conflicts: ArchiveConflict[];
  onClose: () => void;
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
  const [name, setName] = useState(mod.name);
  const [author, setAuthor] = useState(mod.author);
  const [link, setLink] = useState(mod.link);
  const [category, setCategory] = useState(mod.category);
  const [description, setDescription] = useState(mod.description);
  const [saving, setSaving] = useState(false);
  const loadedModIdRef = useRef(mod.id);

  /**
   * Seed the form ONLY when the selected Mod actually changes. Background snapshot refreshes
   * (snapshot_seq bumps, cover hydration, toggles elsewhere) must never wipe what the user is
   * currently typing into these fields.
   */
  useEffect(() => {
    if (loadedModIdRef.current === mod.id) return;
    loadedModIdRef.current = mod.id;
    setName(mod.name);
    setAuthor(mod.author);
    setLink(mod.link);
    setCategory(mod.category);
    setDescription(mod.description);
  }, [mod.id, mod.name, mod.author, mod.link, mod.category, mod.description]);

  const previewUrl = toAssetUrl(mod.preview_abs);

  const handleSave = async () => {
    setSaving(true);
    try {
      await onSaveMeta({ id: mod.id, name, author, link, category, description });
      // After a successful save the form now mirrors the persisted values — re-seed from the
      // fresh snapshot on the next render, but only for this Mod.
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
    <motion.aside
      initial={{ opacity: 0, x: 24 }}
      animate={{ opacity: 1, x: 0 }}
      exit={{ opacity: 0, x: 20 }}
      transition={{ type: "spring", stiffness: 420, damping: 36 }}
      className="flex h-full w-[380px] shrink-0 flex-col border-l border-[var(--border-hairline)] bg-[var(--surface-rail)]"
    >
      {/* Identity header */}
      <div className="flex items-start gap-3 px-4 pt-4 pb-3">
        {previewUrl ? (
          <img
            src={previewUrl}
            alt=""
            className="h-11 w-11 shrink-0 rounded-xl border border-[var(--border-hairline)] object-cover"
          />
        ) : (
          <div className="flex h-11 w-11 shrink-0 items-center justify-center rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] text-[11px] font-semibold text-[var(--text-muted)]">
            MOD
          </div>
        )}
        <div className="min-w-0 flex-1">
          <div
            title={mod.name}
            className="truncate text-[14px] font-semibold tracking-[-0.015em] text-[var(--text-primary)]"
          >
            {mod.name}
          </div>
          <div className="mt-0.5 text-[11.5px] text-[var(--text-secondary)] tabular-nums">
            {formatBytes(mod.total_bytes)} · 排序 #{mod.order}
          </div>
        </div>
        <Button variant="ghost" size="icon" onClick={onClose} title="收起检查器">
          <X className="h-4 w-4" />
        </Button>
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

      {/* Tab Body */}
      <div className="min-h-0 flex-1 overflow-y-auto px-4 pb-4">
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
                  disabled={!link.startsWith("http")}
                  onClick={() => onOpenLink(link)}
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
            <div>
              <label className="mb-1 block text-xs font-medium text-[var(--text-secondary)]">
                简介
              </label>
              <Textarea
                rows={4}
                value={description}
                onChange={(e) => setDescription(e.target.value)}
                placeholder="Mod 说明或注意事项..."
              />
            </div>
            <Button variant="primary" className="w-full" disabled={saving} onClick={handleSave}>
              <Save className="h-3.5 w-3.5" />
              {saving ? "保存中..." : "保存元数据"}
            </Button>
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

      {/* Refined bottom action bar */}
      <div className="flex items-center gap-1.5 border-t border-[var(--border-hairline)] px-4 py-2.5">
        <Button
          variant="secondary"
          size="icon"
          title="移至加载顺序最顶（最先加载）"
          onClick={() => onMoveEdge(mod.id, "top")}
        >
          <ArrowUpToLine className="h-3.5 w-3.5" />
        </Button>
        <Button
          variant="secondary"
          size="icon"
          title="移至加载顺序最底（最高覆盖优先级）"
          onClick={() => onMoveEdge(mod.id, "bottom")}
        >
          <ArrowDownToLine className="h-3.5 w-3.5" />
        </Button>
        <Button variant="secondary" className="flex-1" onClick={() => onOpenDir(mod.mod_dir)}>
          <FolderOpen className="h-3.5 w-3.5" />
          打开目录
        </Button>
        <Button variant="danger-ghost" onClick={() => onDelete(mod)}>
          <Trash2 className="h-3.5 w-3.5" />
          删除
        </Button>
      </div>
    </motion.aside>
  );
}
