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

type BisectPhase = "intro" | "testing" | "found";

export function CrashBisectModal({
  open,
  onOpenChange,
  mods,
  onSnapshot,
}: {
  open: boolean;
  onOpenChange: (open: boolean) => void;
  mods: ModMeta[];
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

  const deploySubset = async (ids: string[]) => {
    setBusy(true);
    try {
      const snap1 = await api.applyExactEnabledSet(ids);
      onSnapshot(snap1);
      const [, snap2] = await api.deployMods();
      onSnapshot(snap2);
    } finally {
      setBusy(false);
    }
  };

  const startBisect = async () => {
    const initial = enabledMods.map((m) => m.id);
    if (initial.length < 2) {
      toast.info("当前已启用 Mod 少于 2 个，无需二分排查");
      return;
    }
    setOriginalEnabled(initial);
    const mid = Math.ceil(initial.length / 2);
    const firstHalf = initial.slice(0, mid);
    setSuspects(initial);
    setTestingHalf(firstHalf);
    setRound(1);
    setCulpritId(null);
    try {
      await deploySubset(firstHalf);
      setPhase("testing");
      toast.success(`第 1 轮已硬链接部署前 ${firstHalf.length} 个 Mod，可点击启动游戏测试`);
    } catch (e) {
      toast.error(`部署失败：${String(e)}`);
    }
  };

  const reportResult = async (crashed: boolean) => {
    const nextSuspects = crashed
      ? testingHalf
      : suspects.filter((id) => !testingHalf.includes(id));

    if (nextSuspects.length <= 1) {
      setSuspects(nextSuspects);
      setCulpritId(nextSuspects[0] ?? null);
      setPhase("found");
      return;
    }

    const mid = Math.ceil(nextSuspects.length / 2);
    const nextHalf = nextSuspects.slice(0, mid);
    setSuspects(nextSuspects);
    setTestingHalf(nextHalf);
    setRound((r) => r + 1);
    try {
      await deploySubset(nextHalf);
      toast.success(`第 ${round + 1} 轮已部署 ${nextHalf.length} 个待测 Mod`);
    } catch (e) {
      toast.error(`部署失败：${String(e)}`);
    }
  };

  const finishDisableCulprit = async () => {
    const restored = originalEnabled.filter((id) => id !== culpritId);
    try {
      await deploySubset(restored);
      toast.success("已禁用问题 Mod 并恢复其余全部 Mod 的硬链接部署！");
      resetAndClose();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const restoreOriginal = async () => {
    if (originalEnabled.length === 0) {
      resetAndClose();
      return;
    }
    try {
      await deploySubset(originalEnabled);
      toast.info("已完整还原排查前的 Mod 启用状态");
      resetAndClose();
    } catch (e) {
      toast.error(String(e));
    }
  };

  const resetAndClose = () => {
    setPhase("intro");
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
          if (phase === "testing") {
            toast.warning("请先点击「还原并退出」恢复排查前的 Mod 状态");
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
            向导会先安全快照你当前的启用状态，随后每轮自动折半硬链接部署。排查结束或中途取消均可一键无损还原。
          </div>
          <div className="flex justify-end gap-2">
            <Button variant="ghost" onClick={resetAndClose}>
              取消
            </Button>
            <Button
              variant="accent"
              disabled={busy || enabledMods.length < 2}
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
                已定位疑似冲突 / 致崩 Mod
              </div>
              <div className="mt-1 text-sm font-bold text-rose-600 dark:text-rose-400">
                {culpritMod?.name ?? culpritId ?? "未命中单个 Mod"}
              </div>
              <div className="mt-1 text-xs text-[var(--text-secondary)]">
                经过 {round} 轮二分排查锁定该项；你可以一键禁用它并立即恢复其余所有 Mod。
              </div>
            </div>
          </div>

          <div className="flex justify-end gap-2">
            <Button variant="secondary" disabled={busy} onClick={() => void restoreOriginal()}>
              全部还原
            </Button>
            <Button variant="accent" disabled={busy} onClick={() => void finishDisableCulprit()}>
              禁用元凶并恢复其余 Mod
            </Button>
          </div>
        </div>
      )}
    </Modal>
  );
}
