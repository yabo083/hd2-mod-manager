import { useEffect, useState } from "react";
import { CopyPlus, RefreshCw, ShieldCheck } from "lucide-react";
import { useTranslation } from "react-i18next";
import type { DuplicateImportAction, ImportConflictItem } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { Badge, Button, Checkbox, Modal, SegmentedControl } from "@/components/ui/primitives";

export function ImportConflictModal({
  open,
  conflicts,
  onCancel,
  onResolve,
}: {
  open: boolean;
  conflicts: ImportConflictItem[];
  onCancel: () => void;
  onResolve: (
    actions: Record<string, DuplicateImportAction>,
    rememberAsDefault: DuplicateImportAction | null
  ) => void;
}) {
  const { t } = useTranslation();
  const [decisions, setDecisions] = useState<Record<string, DuplicateImportAction>>({});
  const [remember, setRemember] = useState(false);

  useEffect(() => {
    if (!open) return;
    const initial: Record<string, DuplicateImportAction> = {};
    for (const c of conflicts) {
      initial[c.source_path] = "overwrite";
    }
    setDecisions(initial);
    setRemember(false);
  }, [open, conflicts]);

  const isSingle = conflicts.length === 1;

  const setAll = (action: DuplicateImportAction) => {
    const next: Record<string, DuplicateImportAction> = {};
    for (const c of conflicts) {
      next[c.source_path] = action;
    }
    setDecisions(next);
  };

  const handleSingleChoice = (action: DuplicateImportAction) => {
    if (!conflicts[0]) return;
    onResolve(
      { [conflicts[0].source_path]: action },
      remember ? action : null
    );
  };

  const handleBatchConfirm = () => {
    const values = Object.values(decisions);
    const uniform: DuplicateImportAction | null =
      values.length > 0 && values.every((v) => v === values[0]) ? values[0] : null;
    onResolve(decisions, remember ? uniform : null);
  };

  return (
    <Modal
      open={open}
      onOpenChange={(v) => {
        if (!v) onCancel();
      }}
      title={
        isSingle
          ? t("importConflict.singleTitle")
          : t("importConflict.batchTitle", { count: conflicts.length })
      }
      description={t("importConflict.subtitle")}
      maxWidth="max-w-lg"
    >
      <div className="space-y-4">
        {/* Safe overwrite assurance banner */}
        <div className="flex items-start gap-2.5 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-3.5 py-2.5 text-xs leading-relaxed text-[var(--text-secondary)]">
          <ShieldCheck className="mt-0.5 h-4 w-4 shrink-0 text-emerald-500" />
          <span>{t("importConflict.safetyNote")}</span>
        </div>

        {/* Batch quick-apply pills when multiple conflicts */}
        {!isSingle && (
          <div className="flex items-center justify-between gap-2 text-xs">
            <span className="text-[var(--text-muted)]">
              {t("importConflict.listLabel", { count: conflicts.length })}
            </span>
            <div className="flex items-center gap-1.5">
              <Button size="sm" variant="ghost" onClick={() => setAll("overwrite")}>
                <RefreshCw className="h-3 w-3" />
                {t("importConflict.allOverwrite")}
              </Button>
              <Button size="sm" variant="ghost" onClick={() => setAll("keep_both")}>
                <CopyPlus className="h-3 w-3" />
                {t("importConflict.allKeepBoth")}
              </Button>
            </div>
          </div>
        )}

        {/* Conflicting mod cards */}
        <div className="max-h-60 space-y-2 overflow-y-auto pr-1">
          {conflicts.map((item) => {
            const action = decisions[item.source_path] ?? "overwrite";
            return (
              <div
                key={item.source_path}
                className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-3.5 py-2.5"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex items-center gap-2">
                    <span className="truncate text-[13px] font-semibold text-[var(--text-primary)]">
                      {item.existing_mod_name}
                    </span>
                    {item.existing_category && <Badge>{item.existing_category}</Badge>}
                  </div>
                  <div className="mt-0.5 text-[11px] text-[var(--text-muted)] tabular-nums">
                    {t("importConflict.existingMeta", {
                      size: formatBytes(item.existing_bytes),
                    })}
                  </div>
                </div>
                {!isSingle && (
                  <SegmentedControl<DuplicateImportAction>
                    layoutId={`dup-${item.existing_mod_id}`}
                    value={action}
                    onChange={(v) =>
                      setDecisions((prev) => ({ ...prev, [item.source_path]: v }))
                    }
                    options={[
                      { value: "overwrite", label: t("importConflict.overwriteShort") },
                      { value: "keep_both", label: t("importConflict.keepBothShort") },
                    ]}
                  />
                )}
              </div>
            );
          })}
        </div>

        {/* Remember as default setting */}
        <label className="inline-flex items-center gap-2 text-xs text-[var(--text-secondary)] cursor-pointer select-none">
          <Checkbox
            aria-label={t("importConflict.rememberDefault")}
            checked={remember}
            onCheckedChange={(v) => setRemember(v === true)}
          />
          <span>{t("importConflict.rememberDefault")}</span>
        </label>

        {/* Actions */}
        <div className="flex items-center justify-end gap-2 pt-1">
          <Button variant="ghost" onClick={onCancel}>
            {t("common.cancel")}
          </Button>
          {isSingle ? (
            <>
              <Button variant="secondary" onClick={() => handleSingleChoice("keep_both")}>
                <CopyPlus className="h-3.5 w-3.5" />
                {t("importConflict.keepBothBtn")}
              </Button>
              <Button variant="accent" onClick={() => handleSingleChoice("overwrite")}>
                <RefreshCw className="h-3.5 w-3.5" />
                {t("importConflict.overwriteBtn")}
              </Button>
            </>
          ) : (
            <Button variant="accent" onClick={handleBatchConfirm}>
              <RefreshCw className="h-3.5 w-3.5" />
              {t("importConflict.confirmBatchBtn")}
            </Button>
          )}
        </div>
      </div>
    </Modal>
  );
}
