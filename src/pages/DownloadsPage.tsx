import { CheckCircle2, Download, RotateCw, Trash2, XCircle } from "lucide-react";
import type { RemoteFile, RemoteMod } from "@/lib/api";
import { formatBytes } from "@/lib/format";
import { useTranslation } from "react-i18next";
import { EmptyState, PageHeaderTitle, PageShell } from "@/components/layout/PageShell";
import { Badge, Button } from "@/components/ui/primitives";

export type DownloadRetryPayload =
  | { kind: "remote"; modItem: RemoteMod; file: RemoteFile }
  | { kind: "nxm"; uri: string };

export interface DownloadPartialKey {
  source: string;
  modId: string;
  fileId: string;
}

export interface DownloadTaskItem {
  id: string;
  title: string;
  source: string;
  current: number;
  total: number;
  message: string;
  status: "running" | "done" | "error";
  retryPayload?: DownloadRetryPayload;
  partialKey?: DownloadPartialKey;
}

export function DownloadsPage({
  tasks,
  nxmRegistered,
  onClearCompleted,
  onRetryTask,
  onDiscardTask,
}: {
  tasks: DownloadTaskItem[];
  nxmRegistered: boolean;
  onClearCompleted: () => void;
  onRetryTask: (task: DownloadTaskItem) => void;
  onDiscardTask: (task: DownloadTaskItem) => void;
}) {
  const { t } = useTranslation();

  return (
    <PageShell
      headerLeft={
        <PageHeaderTitle
          title={t("downloads.title")}
          badge={
            <Badge tone={nxmRegistered ? "ok" : "warn"}>
              {nxmRegistered ? t("downloads.nxmBound") : t("downloads.nxmUnbound")}
            </Badge>
          }
        />
      }
      headerRight={
        <Button variant="ghost" size="sm" onClick={onClearCompleted}>
          <Trash2 className="h-3.5 w-3.5" />
          {t("downloads.clearDone")}
        </Button>
      }
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {tasks.length === 0 ? (
          <EmptyState
            icon={<Download className="h-5 w-5" />}
            title={t("downloads.emptyTitle")}
            description={t("downloads.emptyDesc")}
          />
        ) : (
          <div className="mx-auto max-w-3xl space-y-2.5">
            {tasks.map((task) => {
              const pct =
                task.status === "done"
                  ? 100
                  : task.total > 0
                    ? Math.min(100, Math.round((task.current / task.total) * 100))
                    : 0;
              return (
                <div
                  key={task.id}
                  className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] p-4"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-2">
                      <Badge tone="accent">{task.source}</Badge>
                      <span className="truncate text-[13.5px] font-semibold text-[var(--text-primary)]">
                        {task.title}
                      </span>
                    </div>
                    {task.status === "done" ? (
                      <Badge tone="ok">
                        <CheckCircle2 className="h-3 w-3" />
                        {t("downloads.statusDone")}
                      </Badge>
                    ) : task.status === "error" ? (
                      <Badge tone="danger">
                        <XCircle className="h-3 w-3" />
                        {t("downloads.statusError")}
                      </Badge>
                    ) : (
                      <Badge tone="neutral" className="min-w-[54px] justify-center tabular-nums">
                        {task.total > 0 ? `${pct}%` : t("downloads.statusRunning")}
                      </Badge>
                    )}
                  </div>

                  <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface-subtle)]">
                    {task.status === "running" && task.total === 0 ? (
                      <div className="h-full w-1/3 animate-pulse rounded-full bg-[var(--accent)]" />
                    ) : (
                      <div
                        className={`h-full rounded-full transition-all duration-200 ${
                          task.status === "error"
                            ? "bg-rose-500"
                            : task.status === "done"
                              ? "bg-emerald-500"
                              : "bg-[var(--accent)]"
                        }`}
                        style={{ width: `${pct}%` }}
                      />
                    )}
                  </div>

                  <div className="mt-2 flex items-start justify-between gap-3 text-xs text-[var(--text-secondary)]">
                    <span className="min-w-0 flex-1 break-words leading-relaxed">
                      {task.message}
                    </span>
                    {task.current > 0 && task.status !== "done" && (
                      <span className="shrink-0 font-mono-code text-[11px] tabular-nums">
                        {task.total > 0
                          ? `${formatBytes(task.current)} / ${formatBytes(task.total)}`
                          : formatBytes(task.current)}
                      </span>
                    )}
                  </div>

                  {task.status === "error" && (task.retryPayload || task.partialKey) && (
                    <div className="mt-3 flex items-center justify-end gap-2 border-t border-[var(--border-hairline)] pt-2.5">
                      <Button
                        size="sm"
                        variant="ghost"
                        onClick={() => onDiscardTask(task)}
                      >
                        <Trash2 className="h-3.5 w-3.5" />
                        {t("downloads.discard")}
                      </Button>
                      {task.retryPayload && (
                        <Button
                          size="sm"
                          variant="accent"
                          onClick={() => onRetryTask(task)}
                        >
                          <RotateCw className="h-3.5 w-3.5" />
                          {task.current > 0 ? t("downloads.resume") : t("downloads.retry")}
                        </Button>
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>
    </PageShell>
  );
}
