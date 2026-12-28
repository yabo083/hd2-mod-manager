import { useMemo, useState } from "react";
import {
  BookmarkPlus,
  Check,
  Copy,
  Download,
  Lock,
  MoreHorizontal,
  Power,
  RefreshCw,
  Trash2,
  Unlock,
  Upload,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import { api, type LibrarySnapshot, type ModMeta, type ModProfile } from "@/lib/api";
import {
  Badge,
  Button,
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
  Input,
  Modal,
  Textarea,
} from "@/components/ui/primitives";

export function ProfilesModal({
  open,
  onOpenChange,
  profiles,
  localMods,
  onSnapshot,
  onDeployAfterSwitch,
  onBatchToggle,
  onLockMods,
  onUnlockMods,
  onExportMods,
  onBatchDeleteMods,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  profiles: ModProfile[];
  localMods: ModMeta[];
  onSnapshot: (snap: LibrarySnapshot) => void;
  /** Deploy the freshly switched loadout; resolves `false` when the sync failed. */
  onDeployAfterSwitch: () => Promise<boolean>;
  onBatchToggle: (modIds: string[], enabled: boolean) => void;
  onLockMods: (modIds: string[]) => void;
  onUnlockMods: (modIds: string[]) => void;
  onExportMods: (mods: ModMeta[]) => void;
  onBatchDeleteMods: (mods: ModMeta[]) => void;
}) {
  const { t } = useTranslation();
  const [newName, setNewName] = useState("");
  const [importText, setImportText] = useState("");
  const [showImport, setShowImport] = useState(false);
  const [busy, setBusy] = useState(false);

  const localModMap = useMemo(
    () => new Map(localMods.map((m) => [m.id, m])),
    [localMods]
  );

  const resolveProfileMods = (prof: ModProfile): ModMeta[] =>
    prof.mods
      .filter((s) => s.enabled)
      .map((s) => localModMap.get(s.id))
      .filter((m): m is ModMeta => Boolean(m));

  const handleSave = async () => {
    const trimmed = newName.trim();
    if (!trimmed) {
      toast.error("请输入配装方案名称");
      return;
    }
    // Re-use an identically named profile instead of piling up duplicate rows.
    const key = trimmed.toLowerCase();
    const existing = profiles.find((p) => p.name.trim().toLowerCase() === key);
    setBusy(true);
    try {
      const [prof, snap] = await api.saveProfile(trimmed, existing?.id ?? null);
      onSnapshot(snap);
      setNewName("");
      if (existing) {
        toast.success(`已更新配装方案「${prof.name}」（含 ${prof.enabled_count} 个已启用 Mod）`);
      } else {
        toast.success(`已保存配装方案「${prof.name}」（含 ${prof.enabled_count} 个已启用 Mod）`);
      }
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSwitch = async (prof: ModProfile, autoDeploy: boolean) => {
    setBusy(true);
    try {
      const [, snap] = await api.switchProfile(prof.id);
      onSnapshot(snap);
      if (autoDeploy) {
        const ok = await onDeployAfterSwitch();
        // Only dismiss on success — on failure the user stays here to retry / diagnose.
        if (!ok) return;
      } else {
        toast.success(`已切换至「${prof.name}」（待同步到游戏）`);
      }
      onOpenChange(false);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleDelete = async (prof: ModProfile) => {
    setBusy(true);
    try {
      const snap = await api.deleteProfile(prof.id);
      onSnapshot(snap);
      toast.success(`已删除方案「${prof.name}」`);
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleExportCopy = async () => {
    try {
      const json = await api.exportLoadoutJson();
      await navigator.clipboard.writeText(json);
      toast.success("已复制声明式 loadout.json 到剪贴板（可分享给好友或交给 AI Agent）");
    } catch (e) {
      toast.error(`导出失败：${String(e)}`);
    }
  };

  const handleImportJson = async () => {
    if (!importText.trim()) return;
    setBusy(true);
    try {
      const [rep, snap] = await api.importLoadoutJson(importText);
      onSnapshot(snap);
      setImportText("");
      setShowImport(false);
      toast.success(
        `已应用配装清单：匹配 ${rep.matched_count} 个本地 Mod${rep.missing_mods.length > 0 ? `，缺失 ${rep.missing_mods.length} 个` : ""}`
      );
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  return (
    <Modal
      open={open}
      onOpenChange={onOpenChange}
      title="配装方案（Profiles）与清单分享"
      description="保存多套 Mod 启用状态、排序与差分选项；支持方案级批量启用、联动、打包导出与删除。"
      maxWidth="max-w-xl"
    >
      <div className="space-y-4">
        {/* Save current loadout */}
        <div className="flex gap-2">
          <Input
            value={newName}
            onChange={(e) => setNewName(e.target.value)}
            onKeyDown={(e) => e.key === "Enter" && void handleSave()}
            placeholder="为当前启用状态命名（如：严肃战术风 / 二次元全开）..."
          />
          <Button variant="primary" disabled={busy} onClick={() => void handleSave()}>
            <BookmarkPlus className="h-3.5 w-3.5" />
            保存当前
          </Button>
        </div>

        {/* Profiles list */}
        <div className="max-h-64 space-y-2 overflow-y-auto pr-1">
          {profiles.length === 0 ? (
            <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] py-8 text-center text-xs text-[var(--text-muted)]">
              暂无已保存的配装方案，在上方输入名称即可创建第一套方案
            </div>
          ) : (
            profiles.map((p) => {
              const profMods = resolveProfileMods(p);
              const profIds = profMods.map((m) => m.id);
              const hasMods = profMods.length > 0;
              return (
                <div
                  key={p.id}
                  className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-3.5 py-2.5"
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-2">
                      <span className="truncate text-[13px] font-semibold text-[var(--text-primary)]">
                        {p.name}
                      </span>
                      <Badge tone="accent">已启用 {profMods.length}</Badge>
                    </div>
                    <div className="mt-0.5 text-[11px] text-[var(--text-muted)] tabular-nums">
                      更新于 {p.updated_at}
                    </div>
                  </div>
                  <div className="flex shrink-0 items-center gap-1.5">
                    <Button
                      variant="secondary"
                      size="sm"
                      disabled={busy}
                      onClick={() => void handleSwitch(p, false)}
                    >
                      <Check className="h-3 w-3" />
                      载入
                    </Button>
                    <Button
                      variant="accent"
                      size="sm"
                      disabled={busy}
                      onClick={() => void handleSwitch(p, true)}
                    >
                      <RefreshCw className="h-3 w-3" />
                      秒切并同步
                    </Button>

                    {/* Profile-level Batch Management Dropdown */}
                    <DropdownMenu>
                      <DropdownMenuTrigger asChild>
                        <Button
                          variant="ghost"
                          size="icon"
                          disabled={busy}
                          title={t("groups.batchProfileBtn")}
                          aria-label={t("groups.batchProfileBtn")}
                        >
                          <MoreHorizontal className="h-3.5 w-3.5" />
                        </Button>
                      </DropdownMenuTrigger>
                      <DropdownMenuContent align="end">
                        <DropdownMenuLabel>{p.name}</DropdownMenuLabel>
                        <DropdownMenuItem
                          disabled={!hasMods}
                          onSelect={() => onBatchToggle(profIds, true)}
                        >
                          <Power className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                          {t("groups.profileEnableAll")}
                        </DropdownMenuItem>
                        <DropdownMenuItem
                          disabled={!hasMods}
                          onSelect={() => onBatchToggle(profIds, false)}
                        >
                          <Power className="h-3.5 w-3.5 text-[var(--text-muted)]" />
                          {t("groups.profileDisableAll")}
                        </DropdownMenuItem>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem
                          disabled={profIds.length < 2}
                          onSelect={() => onLockMods(profIds)}
                        >
                          <Lock className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                          {t("groups.profileLockAll")}
                        </DropdownMenuItem>
                        <DropdownMenuItem
                          disabled={!hasMods}
                          onSelect={() => onUnlockMods(profIds)}
                        >
                          <Unlock className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                          {t("groups.profileUnlockAll")}
                        </DropdownMenuItem>
                        <DropdownMenuItem
                          disabled={!hasMods}
                          onSelect={() => {
                            onOpenChange(false);
                            onExportMods(profMods);
                          }}
                        >
                          <Upload className="h-3.5 w-3.5 text-[var(--text-secondary)]" />
                          {t("groups.profileExportAll")}
                        </DropdownMenuItem>
                        <DropdownMenuSeparator />
                        <DropdownMenuItem
                          danger
                          disabled={!hasMods}
                          onSelect={() => {
                            onOpenChange(false);
                            onBatchDeleteMods(profMods);
                          }}
                        >
                          <Trash2 className="h-3.5 w-3.5 text-rose-500" />
                          {t("groups.profileDeleteAll")}
                        </DropdownMenuItem>
                        <DropdownMenuItem danger onSelect={() => void handleDelete(p)}>
                          <Trash2 className="h-3.5 w-3.5 text-rose-500" />
                          删除此配装方案
                        </DropdownMenuItem>
                      </DropdownMenuContent>
                    </DropdownMenu>
                  </div>
                </div>
              );
            })
          )}
        </div>

        {/* Declarative Loadout JSON Share */}
        <div className="border-t border-[var(--border-hairline)] pt-3.5">
          <div className="flex items-center justify-between gap-2">
            <span className="text-xs font-medium text-[var(--text-secondary)]">
              声明式配装清单（loadout.json）
            </span>
            <div className="flex items-center gap-2">
              <Button variant="secondary" size="sm" onClick={() => void handleExportCopy()}>
                <Copy className="h-3 w-3" />
                复制导出 JSON
              </Button>
              <Button
                variant="secondary"
                size="sm"
                className="min-w-[120px]"
                onClick={() => setShowImport((v) => !v)}
              >
                <Upload className="h-3 w-3" />
                {showImport ? "收起导入" : "粘贴导入 JSON"}
              </Button>
            </div>
          </div>

          {showImport && (
            <div className="mt-3 space-y-2">
              <Textarea
                rows={4}
                value={importText}
                onChange={(e) => setImportText(e.target.value)}
                placeholder="粘贴导出的 loadout.json 内容..."
                className="font-mono-code text-xs"
              />
              <div className="flex justify-end">
                <Button
                  variant="primary"
                  size="sm"
                  disabled={busy}
                  onClick={() => void handleImportJson()}
                >
                  <Download className="h-3 w-3" />
                  应用导入清单
                </Button>
              </div>
            </div>
          )}
        </div>
      </div>
    </Modal>
  );
}
