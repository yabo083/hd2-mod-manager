import { useEffect, useId, useRef, useState } from "react";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  CheckCircle2,
  FileArchive,
  FolderOpen,
  RefreshCw,
  Sparkles,
  TriangleAlert,
} from "lucide-react";
import { useTranslation } from "react-i18next";
import { api, type LocalSourcePreview, type ModMeta } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { Button, Checkbox, Input, Modal, Switch } from "@/components/ui/primitives";

interface WildcardSuggestion {
  sourceFile: string;
  parentDir: string;
  pattern: string;
}

export function LocalSourceModal({
  mod,
  busy = false,
  onClose,
  onSave,
}: {
  mod: ModMeta | null;
  busy?: boolean;
  onClose: () => void;
  onSave: (params: {
    modId: string;
    path: string;
    pattern: string | null;
    autoSync: boolean;
    syncNow: boolean;
  }) => Promise<void>;
}) {
  const { t } = useTranslation();
  const pathInputId = useId();
  const patternInputId = useId();
  const [path, setPath] = useState("");
  const [pattern, setPattern] = useState("");
  const [autoSync, setAutoSync] = useState(false);
  const [syncNow, setSyncNow] = useState(false);
  const [suggestion, setSuggestion] = useState<WildcardSuggestion | null>(null);
  const [preview, setPreview] = useState<LocalSourcePreview | null>(null);
  const [previewError, setPreviewError] = useState<string | null>(null);
  const [saving, setSaving] = useState(false);
  const reqSeqRef = useRef(0);

  useEffect(() => {
    if (!mod) return;
    reqSeqRef.current += 1;
    const cfg = mod.local_source;
    setPath(cfg?.path ?? "");
    setPattern(cfg?.pattern ?? "");
    setAutoSync(cfg?.auto_sync ?? false);
    setSyncNow(false);
    setSuggestion(null);
    setPreview(null);
    setPreviewError(null);
  }, [mod]);

  useEffect(() => {
    if (!mod) return;
    // Always bump sequence BEFORE any early return so cleared inputs drop stale in-flight previews.
    const seq = ++reqSeqRef.current;
    const trimmedPath = path.trim();
    const trimmedPattern = pattern.trim();
    if (!trimmedPath) {
      setPreview(null);
      setPreviewError(null);
      setSuggestion(null);
      return;
    }

    const timer = window.setTimeout(() => {
      void api
        .previewLocalSource(trimmedPath, trimmedPattern || null)
        .then((res) => {
          if (seq !== reqSeqRef.current) return;
          setPreview(res);
          setPreviewError(null);
          if (!res.is_dir && res.suggested_pattern && res.parent_dir) {
            setSuggestion({
              sourceFile: trimmedPath,
              parentDir: res.parent_dir,
              pattern: res.suggested_pattern,
            });
          } else {
            // Keep an existing suggestion ONLY while the user is actively viewing its toggled
            // parentDir + pattern pair; otherwise clear stale suggestions immediately.
            setSuggestion((prev) =>
              prev && trimmedPath === prev.parentDir && trimmedPattern === prev.pattern
                ? prev
                : null
            );
          }
        })
        .catch((err) => {
          if (seq !== reqSeqRef.current) return;
          setPreview(null);
          setPreviewError(String(err));
          setSuggestion((prev) =>
            prev && trimmedPath === prev.parentDir && trimmedPattern === prev.pattern
              ? prev
              : null
          );
        });
    }, 180);
    return () => window.clearTimeout(timer);
  }, [mod, path, pattern]);

  const handlePickArchive = async () => {
    const selected = await openDialog({
      multiple: false,
      filters: [{ name: "Mod Archive", extensions: ["zip", "7z", "rar"] }],
    });
    if (typeof selected === "string" && selected) {
      setSuggestion(null);
      setPath(selected);
      setPattern("");
    }
  };

  const handlePickFolder = async () => {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string" && selected) {
      setSuggestion(null);
      setPath(selected);
    }
  };

  const isUsingSuggestedWildcard =
    suggestion !== null &&
    path.trim() === suggestion.parentDir &&
    pattern.trim() === suggestion.pattern;

  const handleToggleWildcard = (enabled: boolean) => {
    if (!suggestion) return;
    if (enabled) {
      setPath(suggestion.parentDir);
      setPattern(suggestion.pattern);
    } else {
      setPath(suggestion.sourceFile);
      setPattern("");
    }
  };

  const missingCandidateForSyncNow =
    syncNow && (!preview || !preview.status.resolved_name);

  const handleSubmit = async () => {
    if (!mod || !path.trim() || saving || busy || missingCandidateForSyncNow) return;
    setSaving(true);
    try {
      await onSave({
        modId: mod.id,
        path: path.trim(),
        pattern: pattern.trim() || null,
        autoSync,
        syncNow,
      });
      onClose();
    } catch {
      // Error surfaced via parent toast
    } finally {
      setSaving(false);
    }
  };

  return (
    <Modal
      open={!!mod}
      onOpenChange={(open) => {
        if (!open && !saving) onClose();
      }}
      title={mod ? t("localSource.modalTitle", { name: mod.name }) : ""}
      description={t("localSource.modalDesc")}
      maxWidth="max-w-lg"
    >
      <div className="space-y-4">
        {/* Source path input + file/folder pickers */}
        <div className="space-y-1.5">
          <label
            htmlFor={pathInputId}
            className="block text-xs font-medium text-[var(--text-secondary)]"
          >
            {t("localSource.pathLabel")}
          </label>
          <Input
            id={pathInputId}
            value={path}
            onChange={(e) => setPath(e.target.value)}
            placeholder={t("localSource.pathPlaceholder")}
          />
          <div className="flex items-center gap-2 pt-0.5">
            <Button
              type="button"
              variant="secondary"
              size="sm"
              onClick={() => void handlePickArchive()}
            >
              <FileArchive className="h-3.5 w-3.5" />
              {t("localSource.pickArchive")}
            </Button>
            <Button
              type="button"
              variant="secondary"
              size="sm"
              onClick={() => void handlePickFolder()}
            >
              <FolderOpen className="h-3.5 w-3.5" />
              {t("localSource.pickFolder")}
            </Button>
          </div>
        </div>

        {/* Smart version-wildcard suggestion (e.g. `IAS 2.3.1 引导包.zip` -> `IAS * 引导包.zip`) */}
        {suggestion && (
          <div className="flex items-center justify-between gap-3 rounded-xl border border-[var(--accent-border)] bg-[var(--accent-soft)]/50 px-3.5 py-2.5">
            <div className="min-w-0">
              <div className="flex items-center gap-1.5 text-xs font-semibold text-[var(--text-primary)]">
                <Sparkles className="h-3.5 w-3.5 shrink-0 text-[var(--accent)]" />
                <span>{t("localSource.wildcardToggle")}</span>
              </div>
              <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
                {t("localSource.wildcardHint", { pattern: suggestion.pattern })}
              </div>
            </div>
            <Switch
              aria-label={t("localSource.wildcardToggle")}
              checked={isUsingSuggestedWildcard}
              onCheckedChange={handleToggleWildcard}
            />
          </div>
        )}

        {/* Filename glob pattern (shown when watching a folder or already configured) */}
        {(preview?.is_dir || pattern.trim().length > 0 || isUsingSuggestedWildcard) && (
          <div className="space-y-1.5">
            <label
              htmlFor={patternInputId}
              className="block text-xs font-medium text-[var(--text-secondary)]"
            >
              {t("localSource.patternLabel")}
            </label>
            <Input
              id={patternInputId}
              value={pattern}
              onChange={(e) => setPattern(e.target.value)}
              placeholder={t("localSource.patternPlaceholder")}
            />
          </div>
        )}

        {/* Live resolution preview */}
        {previewError ? (
          <div className="flex items-start gap-2 rounded-xl border border-rose-500/30 bg-rose-500/10 px-3 py-2 text-xs text-rose-700 dark:text-rose-300">
            <TriangleAlert className="mt-0.5 h-3.5 w-3.5 shrink-0" />
            <span>{previewError}</span>
          </div>
        ) : preview ? (
          preview.status.resolved_name ? (
            <div className="flex items-center gap-2 rounded-xl border border-emerald-500/30 bg-emerald-500/10 px-3 py-2 text-xs text-emerald-800 dark:text-emerald-300">
              <CheckCircle2 className="h-3.5 w-3.5 shrink-0" />
              <span className="truncate">
                {t("localSource.previewMatched", {
                  file: preview.status.resolved_name,
                  size: formatBytes(preview.status.candidate_size),
                })}
              </span>
            </div>
          ) : (
            <div className="flex items-center gap-2 rounded-xl border border-amber-500/30 bg-amber-500/10 px-3 py-2 text-xs text-amber-800 dark:text-amber-300">
              <TriangleAlert className="h-3.5 w-3.5 shrink-0" />
              <span>{t("localSource.previewMissing")}</span>
            </div>
          )
        ) : null}

        {/* Auto-sync toggle */}
        <div className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-3.5 py-2.5">
          <div className="min-w-0">
            <div className="text-xs font-medium text-[var(--text-primary)]">
              {t("localSource.autoSyncLabel")}
            </div>
            <div className="mt-0.5 text-[11px] text-[var(--text-secondary)]">
              {t("localSource.autoSyncHint")}
            </div>
          </div>
          <Switch
            aria-label={t("localSource.autoSyncLabel")}
            checked={autoSync}
            onCheckedChange={setAutoSync}
          />
        </div>

        {/* Optional immediate sync */}
        <label className="flex items-center gap-2.5 text-xs text-[var(--text-secondary)] cursor-pointer select-none">
          <Checkbox checked={syncNow} onCheckedChange={(v) => setSyncNow(v === true)} />
          <span>{t("localSource.syncNowLabel")}</span>
        </label>

        <div className="flex justify-end gap-2 pt-1">
          <Button type="button" variant="ghost" disabled={saving} onClick={onClose}>
            {t("common.cancel")}
          </Button>
          <Button
            type="button"
            variant="accent"
            disabled={saving || busy || !path.trim() || !!previewError || missingCandidateForSyncNow}
            onClick={() => void handleSubmit()}
          >
            <RefreshCw className={saving ? "h-3.5 w-3.5 animate-spin" : "h-3.5 w-3.5"} />
            {saving ? t("localSource.syncingBtn") : t("localSource.saveBtn")}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
