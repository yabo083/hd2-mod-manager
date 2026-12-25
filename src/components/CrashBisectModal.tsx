import { useState } from "react";
import {
  AlertTriangle,
  Bug,
  CheckCircle2,
  Play,
  RotateCcw,
  ShieldAlert,
} from "lucide-react";
import { toast } from "sonner";
import { api, type LibrarySnapshot, type ModMeta } from "@/lib/api";
import { Badge, Button, Modal } from "@/components/ui/primitives";

type BisectPhase = "intro" | "testing" | "found" | "verifying";

export function CrashBisectModal({
  open,
  onOpenChange,
  mods,
  installDir,
  onSnapshot,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  mods: ModMeta[];
  installDir: string | null;
  onSnapshot: (snap: LibrarySnapshot) => void;
}) {
  const [phase, setPhase] = useState<BisectPhase>("intro");
  const [originalEnabled, setOriginalEnabled] = useState<string[]>([]);
  const [suspects, setSuspects] = useState<string[]>([]);
  const [testingHalf, setTestingHalf] = useState<string[]>([]);
  const [round, setRound] = useState(0);
  const [culpritId, setCulpritId] = useState<string | null>(null);
  const [busy, setBusy] = useState(false);

  const enabledMods = mods.filter((m) => m.enabled);
  const estRounds = enabledMods.length > 1 ? Math.ceil(Math.log2(enabledMods.length)) : 0;

  // Transactional backend deploy: validates install_dir & rolls back mod.yml automatically on failure
  const deploySubsetTransactional = async (ids: string[]) => {
    setBusy(true);
    try {
      const [, snap] = await api.bisectDeploySubset(ids);
      onSnapshot(snap);
    } finally {
      setBusy(false);
    }
  };

  const startBisect = async () => {
    if (!installDir) {
      toast.error("请先在「账号与设置」中配置 Helldivers 2 的 data 目录");
      return;
    }
    const initial = enabledMods.map((m) => m.id);
    if (initial.length < 2) {
      toast.info("当前已启用 Mod 少于 2 个，无需二分排查");
      return;
    }
    const mid = Math.ceil(initial.length / 2);
    const firstHalf = initial.slice(0, mid);
    try {
      await deploySubsetTransactional(firstHalf);
      setOriginalEnabled(initial);
      setSuspects(initial);
      setTestingHalf(firstHalf);
      setRound(1);
      setCulpritId(null);
      setPhase("testing");
      toast.success(`第 1 轮已硬链接部署前 ${firstHalf.length} 个 Mod，可点击启动游戏测试`);
    } catch (e) {
      toast.error(`部署失败（已自动回滚）：${String(e)}`);
    }
  };

  const reportResult = async (crashed: boolean) => {
    const nextSuspects = crashed
      ? testingHalf
      : suspects.filter((id) => !testingHalf.includes(id));

    // Contradictory answers (e.g. "crashed" then "didn't crash" on the complementary half) can
    // narrow the range to nothing. Warn and stay on a recoverable screen instead of a dead end.
    if (nextSuspects.length === 0) {
      toast.warning("排查结果存在矛盾，未定位到单一 Mod，请还原初始状态后重试");
      return;
    }

    if (nextSuspects.length === 1) {
      setSuspects(nextSuspects);
      setCulpritId(nextSuspects[0]);
      setPhase("found");
      return;
    }

    const mid = Math.ceil(nextSuspects.length / 2);
    const nextHalf = nextSuspects.slice(0, mid);
    try {
      // Deploy BEFORE advancing React round state so UI never diverges from disk!
      await deploySubsetTransactional(nextHalf);
      setSuspects(nextSuspects);
      setTestingHalf(nextHalf);
      setRound((r) => r + 1);
      toast.success(`第 ${round + 1} 轮已部署 ${nextHalf.length} 个待测 Mod`);
    } catch (e) {
      toast.error(`部署失败（保留当前轮次状态）：${String(e)}`);
    }
  };

  const verifyExcludingCulprit = async () => {
    if (!culpritId) return;
    const withoutCulprit = originalEnabled.filter((id) => id !== culpritId);
    try {
      await deploySubsetTransactional(withoutCulprit);
      setPhase("verifying");
      toast.info("已仅禁用疑似元凶并恢复其余全部 Mod，请启动游戏做最终验证！");
    } catch (e) {
      toast.error(`部署失败：${String(e)}`);
    }
  };

  const restoreOriginal = async () => {
    if (originalEnabled.length === 0) {
      resetAndClose();
      return;
    }
    try {
      await deploySubsetTransactional(originalEnabled);
      toast.info("已完整还原排查前的 Mod 启用状态");
      resetAndClose();
    } catch (e) {
      toast.error(`还原失败：${String(e)}`);
    }
  };

  const resetAndClose = () => {
    setPhase("intro");
    setOriginalEnabled([]);
    setSuspects([]);
    setTestingHalf([]);
    setRound(0);
    setCulpritId(null);
    onOpenChange(false);
  };

  const culpritMod = culpritId ? mods.find((m) => m.id === culpritId) : null;

  return (
    <Modal
      open={open}
      onOpenChange={(v) => {
        if (!v) {
          if (phase === "testing" || phase === "verifying") {
            toast.warning("请先点击「还原初始状态」或确认结果后再关闭向导");
            return;
          }
          resetAndClose();
        }
      }}
      title="二分法崩溃排查向导"
      description="借助毫秒级 NTFS 硬链接，每次折半测试，快速揪出导致游戏更新后崩溃的元凶 Mod。"
      maxWidth="max-w-lg"
    >
      {phase === "intro" && (
        <div className="space-y-4">
          <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-4 text-xs leading-relaxed text-[var(--text-secondary)]">
            <div className="mb-1.5 flex items-center gap-2 text-[13px] font-semibold text-[var(--text-primary)]">
              <Bug className="h-4 w-4 text-[var(--accent)]" />
              当前已启用 {enabledMods.length} 个 Mod · 预计最多 {estRounds} 轮定位
            </div>
            向导会先安全快照你当前的启用状态，随后每轮原子折半硬链接部署（失败自动回滚）。排查结束或中途取消均可一键无损还原。
          </div>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={resetAndClose}>
              取消
            </Button>
            <Button
              variant="accent"
              disabled={busy || enabledMods.length < 2 || !installDir}
              onClick={() => void startBisect()}
            >
              开始第 1 轮排查
            </Button>
          </div>
        </div>
      )}

      {phase === "testing" && (
        <div className="space-y-4">
          <div className="flex items-center justify-between rounded-xl border border-[var(--accent-border)] bg-[var(--accent-soft)] px-4 py-3">
            <div>
              <div className="text-[13px] font-semibold text-[var(--text-primary)]">
                第 {round} 轮 · 剩余嫌疑范围 {suspects.length} 个
              </div>
              <div className="mt-0.5 text-xs text-[var(--text-secondary)]">
                已将前 {testingHalf.length} 个 Mod 硬链接部署到游戏目录
              </div>
            </div>
            <Badge tone="accent">测试中</Badge>
          </div>

          <Button
            variant="secondary"
            className="w-full"
            disabled={busy}
            onClick={() => void api.launchGame()}
          >
            <Play className="h-3.5 w-3.5 fill-current" />
            启动游戏验证本轮结果
          </Button>

          <div className="grid grid-cols-2 gap-2.5">
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => void reportResult(false)}
            >
              <CheckCircle2 className="h-4 w-4 text-emerald-500" />
              运行正常（未崩溃）
            </Button>
            <Button
              variant="danger-ghost"
              disabled={busy}
              onClick={() => void reportResult(true)}
            >
              <AlertTriangle className="h-4 w-4" />
              依然崩溃（在这半里）
            </Button>
          </div>

          <div className="flex justify-end border-t border-[var(--border-hairline)] pt-3">
            <Button variant="ghost" size="sm" disabled={busy} onClick={() => void restoreOriginal()}>
              <RotateCcw className="h-3.5 w-3.5" />
              放弃排查并还原初始状态
            </Button>
          </div>
        </div>
      )}

      {phase === "found" && (
        <div className="space-y-4">
          <div className="flex items-start gap-3 rounded-xl border border-rose-500/25 bg-rose-500/8 p-4">
            <ShieldAlert className="mt-0.5 h-5 w-5 shrink-0 text-rose-500" />
            <div>
              <div className="text-[13.5px] font-semibold text-[var(--text-primary)]">
                已锁定疑似冲突 / 致崩 Mod
              </div>
              <div className="mt-1 text-sm font-bold text-rose-600 dark:text-rose-400">
                {culpritMod?.name ?? culpritId ?? "未命中单个 Mod"}
              </div>
              <div className="mt-1 text-xs text-[var(--text-secondary)]">
                经过 {round} 轮二分排查锁定该项；建议点击下方按钮仅禁用该 Mod 并恢复其余全部 Mod 做一次最终验证（以排除多 Mod 组合崩溃）。
              </div>
            </div>
          </div>

          <div className="flex justify-end gap-2">
            <Button variant="secondary" disabled={busy} onClick={() => void restoreOriginal()}>
              全部还原
            </Button>
            <Button
              variant="accent"
              disabled={busy || !culpritId}
              onClick={() => void verifyExcludingCulprit()}
            >
              仅禁用该项并验证恢复
            </Button>
          </div>
        </div>
      )}

      {phase === "verifying" && (
        <div className="space-y-4">
          <div className="rounded-xl border border-emerald-500/25 bg-emerald-500/8 p-4 text-xs leading-relaxed text-[var(--text-secondary)]">
            <div className="mb-1 text-[13.5px] font-semibold text-[var(--text-primary)]">
              最终验证：已禁用「{culpritMod?.name ?? culpritId}」，其余{" "}
              {Math.max(0, originalEnabled.length - 1)} 个 Mod 已恢复
            </div>
            请启动游戏确认是否不再崩溃。如果依然崩溃，说明存在多个 Mod 组合冲突。
          </div>

          <Button
            variant="secondary"
            className="w-full"
            disabled={busy}
            onClick={() => void api.launchGame()}
          >
            <Play className="h-3.5 w-3.5 fill-current" />
            启动游戏做最终验证
          </Button>

          <div className="grid grid-cols-2 gap-2.5">
            <Button
              variant="accent"
              disabled={busy}
              onClick={() => {
                toast.success(`排障完成！已禁用「${culpritMod?.name ?? culpritId}」并保留其余全部 Mod`);
                resetAndClose();
              }}
            >
              <CheckCircle2 className="h-4 w-4" />
              已恢复正常，完成排障
            </Button>
            <Button
              variant="secondary"
              disabled={busy}
              onClick={() => {
                toast.warning("检测到疑似多 Mod 组合冲突，正在还原初始状态");
                void restoreOriginal();
              }}
            >
              <AlertTriangle className="h-4 w-4 text-amber-500" />
              仍然崩溃（还原初始状态）
            </Button>
          </div>
        </div>
      )}
    </Modal>
  );
}
