import { CheckCircle2, Download, Trash2, XCircle } from "lucide-react";
import { formatBytes } from "@/lib/format";
import { EmptyState, PageHeaderTitle, PageShell } from "@/components/layout/PageShell";
import { Badge, Button } from "@/components/ui/primitives";

export interface DownloadTaskItem {
  id: string;
  title: string;
  source: string;
  current: number;
  total: number;
  message: string;
  status: "running" | "done" | "error";
}

export function DownloadsPage({
  tasks,
  nxmRegistered,
  onClearCompleted,
}: {
  tasks: DownloadTaskItem[];
  nxmRegistered: boolean;
  onClearCompleted: () => void;
}) {
  return (
    <PageShell
      headerLeft={
        <PageHeaderTitle
          title="下载与自动入库任务"
          badge={
            <Badge tone={nxmRegistered ? "ok" : "warn"}>
              {nxmRegistered ? "nxm:// 已精确绑定" : "nxm:// 未绑定"}
            </Badge>
          }
        />
      }
      headerRight={
        <Button variant="ghost" size="sm" onClick={onClearCompleted}>
          <Trash2 className="h-3.5 w-3.5" />
          清空已完成
        </Button>
      }
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {tasks.length === 0 ? (
          <EmptyState
            icon={<Download className="h-5 w-5" />}
            title="暂无下载任务"
            description="在「探索市场」选择 A 网 Mod 可直接应用内流式下载入库；N 网免费账号通过 nxm:// 授权页点 Slow Download 也会自动回到此处下载并入库。"
          />
        ) : (
          <div className="mx-auto max-w-3xl space-y-2.5">
            {tasks.map((t) => {
              const pct =
                t.status === "done"
                  ? 100
                  : t.total > 0
                    ? Math.min(100, Math.round((t.current / t.total) * 100))
                    : 0;
              return (
                <div
                  key={t.id}
                  className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] p-4"
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex min-w-0 items-center gap-2">
                      <Badge tone="accent">{t.source}</Badge>
                      <span className="truncate text-[13.5px] font-semibold text-[var(--text-primary)]">
                        {t.title}
                      </span>
                    </div>
                    {t.status === "done" ? (
                      <Badge tone="ok">
                        <CheckCircle2 className="h-3 w-3" />
                        已入库
                      </Badge>
                    ) : t.status === "error" ? (
                      <Badge tone="danger">
                        <XCircle className="h-3 w-3" />
                        失败
                      </Badge>
                    ) : (
                      <Badge tone="neutral" className="min-w-[54px] justify-center tabular-nums">
                        {t.total > 0 ? `${pct}%` : "进行中"}
                      </Badge>
                    )}
                  </div>

                  <div className="mt-2.5 h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface-subtle)]">
                    {t.status === "running" && t.total === 0 ? (
                      // Unknown content length: indeterminate bar instead of a fake 100% fill.
                      <div className="h-full w-1/3 animate-pulse rounded-full bg-[var(--accent)]" />
                    ) : (
                      <div
                        className={`h-full rounded-full transition-all duration-200 ${
                          t.status === "error"
                            ? "bg-rose-500"
                            : t.status === "done"
                              ? "bg-emerald-500"
                              : "bg-[var(--accent)]"
                        }`}
                        style={{ width: `${pct}%` }}
                      />
                    )}
                  </div>

                  <div className="mt-2 flex items-center justify-between text-xs text-[var(--text-secondary)]">
                    <span className="truncate">{t.message}</span>
                    {t.status === "running" && t.current > 0 && (
                      <span className="shrink-0 font-mono-code text-[11px] tabular-nums">
                        {t.total > 0
                          ? `${formatBytes(t.current)} / ${formatBytes(t.total)}`
                          : `已下载 ${formatBytes(t.current)}`}
                      </span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>
    </PageShell>
  );
}
