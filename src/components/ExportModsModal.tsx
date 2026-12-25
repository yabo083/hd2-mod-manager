import { useEffect, useMemo, useState } from "react";
import { open as openDialog, save as saveDialog } from "@tauri-apps/plugin-dialog";
import { listen } from "@tauri-apps/api/event";
import { Archive, FolderOutput, Package, PackagePlus, Upload } from "lucide-react";
import { useTranslation } from "react-i18next";
import { toast } from "sonner";
import {
  api,
  type ExportOutputMode,
  type ExportPayloadMode,
  type ExportProgressEvent,
  type ModMeta,
} from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes } from "@/lib/format";
import { Button, Modal, SegmentedControl } from "@/components/ui/primitives";

function sanitizeDefaultFilename(raw: string): string {
  const cleaned = raw
    .replace(/[<>:"/\\|?*\x00-\x1f]+/g, "_")
    .replace(/\.+$/, "")
    .trim();
  return cleaned.slice(0, 80) || "hd2-mod";
}

export function ExportModsModal({
  mods,
  onClose,
}: {
  mods: ModMeta[] | null;
  onClose: () => void;
}) {
  const { t } = useTranslation();
  const isOpen = Boolean(mods && mods.length > 0);
  const isBatch = (mods?.length ?? 0) > 1;

  const [outputMode, setOutputMode] = useState<ExportOutputMode>("zip");
  const [payloadMode, setPayloadMode] = useState<ExportPayloadMode>("full");
  const [picking, setPicking] = useState(false);
  const [exporting, setExporting] = useState(false);
  const [progress, setProgress] = useState<ExportProgressEvent | null>(null);
  const busy = picking || exporting;

  useEffect(() => {
    if (!isOpen) {
      setProgress(null);
      return;
    }
    setOutputMode(isBatch ? "separate_zips" : "zip");
    setPayloadMode("full");
    setProgress(null);
  }, [isOpen, isBatch]);

  useEffect(() => {
    if (!isOpen) return;
    const unlisten = listen<ExportProgressEvent>("export-progress", (ev) => {
      setProgress(ev.payload);
    });
    return () => {
      void unlisten.then((f) => f()).catch(() => {});
    };
  }, [isOpen]);

  const totalBytes = useMemo(
    () => (mods ?? []).reduce((acc, m) => acc + (m.total_bytes || 0), 0),
    [mods]
  );

  const outputOptions: Array<{
    value: ExportOutputMode;
    title: string;
    desc: string;
    icon: React.ReactNode;
  }> = isBatch
    ? [
        {
          value: "separate_zips",
          title: t("export.modeSeparateTitle", { count: mods?.length ?? 0 }),
          desc: t("export.modeSeparateDesc"),
          icon: <PackagePlus className="h-4 w-4" />,
        },
        {
          value: "bundle_zip",
          title: t("export.modeBundleTitle"),
          desc: t("export.modeBundleDesc"),
          icon: <Archive className="h-4 w-4" />,
        },
      ]
    : [
        {
          value: "zip",
          title: t("export.modeZipTitle"),
          desc: t("export.modeZipDesc"),
          icon: <Package className="h-4 w-4" />,
        },
        {
          value: "folder",
          title: t("export.modeFolderTitle"),
          desc: t("export.modeFolderDesc"),
          icon: <FolderOutput className="h-4 w-4" />,
        },
      ];

  const handleExport = async () => {
    if (!mods || mods.length === 0 || busy) return;

    const needsFileDialog = outputMode === "zip" || outputMode === "bundle_zip";
    let destPath: string | null = null;

    setPicking(true);
    try {
      if (needsFileDialog) {
        const defaultName =
          outputMode === "zip"
            ? `${sanitizeDefaultFilename(mods[0].name)}.zip`
            : `hd2mm-pack-${mods.length}-mods.zip`;
        const picked = await saveDialog({
          defaultPath: defaultName,
          filters: [{ name: "ZIP Archive", extensions: ["zip"] }],
        });
        destPath = typeof picked === "string" && picked.trim() ? picked.trim() : null;
      } else {
        const picked = await openDialog({ directory: true, multiple: false });
        destPath = typeof picked === "string" && picked.trim() ? picked.trim() : null;
      }
    } catch (e) {
      toast.error(String(e));
      return;
    } finally {
      setPicking(false);
    }

    if (!destPath) return;

    setExporting(true);
    setProgress({
      current: 0,
      total: mods.length,
      mod_name: mods[0].name,
      message: t("export.exporting"),
    });

    try {
      const res = await api.exportMods({
        modIds: mods.map((m) => m.id),
        destPath,
        outputMode,
        payloadMode,
      });

      const title =
        res.exported_count === 1
          ? t("export.successSingle", { name: mods[0].name })
          : t("export.successBatch", {
              count: res.exported_count,
              files: res.total_files,
              size: formatBytes(res.total_bytes),
            });

      toast.success(title, {
        description: res.primary_output,
        action: {
          label: t("export.copyPath"),
          onClick: () => {
            void navigator.clipboard
              .writeText(res.primary_output)
              .then(() => toast.success(t("export.pathCopied")))
              .catch(() => {});
          },
        },
      });
      onClose();
    } catch (e) {
      toast.error(String(e));
    } finally {
      setExporting(false);
    }
  };

  return (
    <Modal
      open={isOpen}
      onOpenChange={(v) => {
        if (!v && !busy) onClose();
      }}
      title={
        isBatch
          ? t("export.batchTitle", { count: mods?.length ?? 0 })
          : t("export.singleTitle")
      }
      description={t("export.subtitle")}
      maxWidth="max-w-lg"
    >
      {mods && mods.length > 0 && (
        <div className="space-y-4">
          {/* Selected Mod Summary */}
          <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-3.5 py-2.5">
            <div className="flex items-center justify-between gap-2 text-xs">
              <span className="truncate font-medium text-[var(--text-primary)]">
                {isBatch
                  ? t("export.summary", {
                      count: mods.length,
                      size: formatBytes(totalBytes),
                    })
                  : mods[0].name}
              </span>
              {!isBatch && (
                <span className="shrink-0 text-[11px] text-[var(--text-muted)] tabular-nums">
                  {formatBytes(mods[0].total_bytes)}
                </span>
              )}
            </div>
            {isBatch && (
              <div className="mt-1.5 flex flex-wrap gap-1.5 max-h-20 overflow-y-auto">
                {mods.slice(0, 12).map((m) => (
                  <span
                    key={m.id}
                    className="max-w-[180px] truncate rounded-md border border-[var(--border-hairline)] bg-[var(--surface-card)] px-2 py-0.5 text-[11px] text-[var(--text-secondary)]"
                  >
                    {m.name}
                  </span>
                ))}
                {mods.length > 12 && (
                  <span className="rounded-md px-1.5 py-0.5 text-[11px] text-[var(--text-muted)]">
                    +{mods.length - 12}
                  </span>
                )}
              </div>
            )}
          </div>

          {/* Output Format Cards */}
          <div className="space-y-2">
            <div className="text-[11px] font-medium text-[var(--text-secondary)]">
              {t("export.outputModeLabel")}
            </div>
            <div className="grid grid-cols-1 gap-2">
              {outputOptions.map((opt) => {
                const active = outputMode === opt.value;
                return (
                  <button
                    key={opt.value}
                    type="button"
                    disabled={busy}
                    onClick={() => setOutputMode(opt.value)}
                    className={cn(
                      "flex items-start gap-3 rounded-xl border px-3.5 py-3 text-left transition-colors cursor-pointer disabled:opacity-50",
                      active
                        ? "border-[var(--accent)] bg-[var(--surface-selected)]"
                        : "border-[var(--border-hairline)] bg-[var(--surface-card)] hover:border-[var(--border-strong)]"
                    )}
                  >
                    <div
                      className={cn(
                        "mt-0.5 flex h-8 w-8 shrink-0 items-center justify-center rounded-lg",
                        active
                          ? "bg-[var(--accent-soft)] text-[var(--accent)]"
                          : "bg-[var(--surface-subtle)] text-[var(--text-secondary)]"
                      )}
                    >
                      {opt.icon}
                    </div>
                    <div className="min-w-0 flex-1">
                      <div className="text-[12.5px] font-semibold text-[var(--text-primary)]">
                        {opt.title}
                      </div>
                      <div className="mt-0.5 text-[11.5px] leading-relaxed text-[var(--text-muted)]">
                        {opt.desc}
                      </div>
                    </div>
                  </button>
                );
              })}
            </div>
          </div>

          {/* Payload Mode */}
          <div className="space-y-2">
            <div className="text-[11px] font-medium text-[var(--text-secondary)]">
              {t("export.payloadModeLabel")}
            </div>
            <SegmentedControl<ExportPayloadMode>
              layoutId="export-payload-mode"
              value={payloadMode}
              onChange={(v) => {
                if (!busy) setPayloadMode(v);
              }}
              className="w-full"
              options={[
                { value: "full", label: t("export.payloadFull") },
                { value: "selected", label: t("export.payloadSelected") },
              ]}
            />
          </div>

          {/* Live Progress */}
          {exporting && progress && (
            <div className="space-y-1.5 rounded-xl border border-[var(--accent-border)] bg-[var(--accent-soft)]/50 px-3.5 py-2.5">
              <div className="flex items-center justify-between gap-2 text-xs text-[var(--text-primary)]">
                <span className="truncate">{progress.message}</span>
                <span className="shrink-0 font-mono-code text-[11px] tabular-nums text-[var(--text-secondary)]">
                  {progress.current}/{progress.total}
                </span>
              </div>
              <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface-subtle)]">
                <div
                  className="h-full rounded-full bg-[var(--accent-solid)] transition-all duration-200"
                  style={{
                    width: `${
                      progress.total > 0
                        ? Math.max(8, Math.round((progress.current / progress.total) * 100))
                        : 25
                    }%`,
                  }}
                />
              </div>
            </div>
          )}

          {/* Footer Actions */}
          <div className="flex items-center justify-end gap-2 pt-1">
            <Button variant="ghost" disabled={busy} onClick={onClose}>
              {t("common.cancel")}
            </Button>
            <Button variant="accent" disabled={busy} onClick={() => void handleExport()}>
              <Upload className="h-3.5 w-3.5" />
              {exporting ? t("export.exporting") : t("export.actionStart")}
            </Button>
          </div>
        </div>
      )}
    </Modal>
  );
}
