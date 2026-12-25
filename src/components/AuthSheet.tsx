import { useEffect, useRef, useState } from "react";
import { ClipboardCheck, ExternalLink, KeyRound, Loader2, ShieldAlert } from "lucide-react";
import { toast } from "sonner";
import { api, type LibrarySnapshot } from "@/lib/api";
import { Button, Input, Modal, Textarea } from "@/components/ui/primitives";

export function AuthSheet({
  site,
  onClose,
  onSuccess,
}: {
  site: "nexus" | "ayaka" | null;
  onClose: () => void;
  onSuccess: (snap: LibrarySnapshot) => void;
}) {
  const [watching, setWatching] = useState(false);
  const [submitting, setSubmitting] = useState(false);
  const [nexusKey, setNexusKey] = useState("");
  const [ayakaCookie, setAyakaCookie] = useState("");
  const [ayakaKey, setAyakaKey] = useState("");
  const lastSeenRef = useRef<string>("");

  // Hard ceiling on clipboard polling so a forgotten "watching" session can never run forever.
  const WATCH_TIMEOUT_MS = 90_000;

  useEffect(() => {
    setWatching(false);
    setSubmitting(false);
    setNexusKey("");
    setAyakaCookie("");
    setAyakaKey("");
    lastSeenRef.current = "";
  }, [site]);

  // Auto-stop clipboard polling after 90s of no credentials detected.
  useEffect(() => {
    if (!site || !watching) return;
    const timer = window.setTimeout(() => {
      setWatching(false);
      toast.info("已停止监听剪贴板：90 秒内未检测到登录凭据，可手动粘贴后点击「验证并登录」");
    }, WATCH_TIMEOUT_MS);
    return () => window.clearTimeout(timer);
  }, [site, watching]);

  // Clipboard polling ONLY while the user explicitly started system-browser login.
  // SECURITY: a detected credential is NEVER auto-transmitted — it is only pre-filled into the
  // input so the user has to explicitly confirm with「验证并登录」before it leaves the machine.
  useEffect(() => {
    if (!site || !watching || submitting) return;
    const timer = window.setInterval(async () => {
      try {
        const detected = await api.checkClipboardForAuth(site);
        if (!detected || detected === lastSeenRef.current) return;
        lastSeenRef.current = detected;
        setWatching(false);
        if (site === "nexus") {
          setNexusKey(detected);
        } else {
          setAyakaCookie(detected);
        }
        toast.info("已从剪贴板识别到凭据并自动填入，请确认后点击「验证并登录」");
      } catch {
        // Ignore clipboard transient errors
      }
    }, 1000);
    return () => window.clearInterval(timer);
  }, [site, watching, submitting]);

  const openSystemBrowser = async () => {
    if (!site) return;
    const url =
      site === "nexus"
        ? "https://www.nexusmods.com/users/myaccount?tab=api"
        : "https://ayakamods.com/login/";
    await api.openExternalUrl(url);
    setWatching(true);
    toast.info(
      site === "nexus"
        ? "已打开系统浏览器：登录后点击 Personal API Key 旁的复制按钮，程序会把凭据填入本窗口，需由你确认后验证"
        : "已打开系统浏览器：登录完成后复制 Cookie 或整段 Copy as cURL，程序会把凭据填入本窗口，需由你确认后验证"
    );
  };

  const submitNexus = async (keyOverride?: string) => {
    const key = (keyOverride ?? nexusKey).trim();
    if (!key) {
      toast.error("请输入或复制 Nexus Personal API Key");
      return;
    }
    setSubmitting(true);
    try {
      const snap = await api.validateNexusAuth(key);
      toast.success(
        `Nexus Mods 登录成功：${snap.auth.nexus.username}（${snap.auth.nexus.is_premium ? "Premium" : "Free"}）`
      );
      setWatching(false);
      onSuccess(snap);
      onClose();
    } catch (e) {
      // On failure always leave watching mode so polling can never keep running silently.
      setWatching(false);
      toast.error(`N 网验证失败：${String(e)}`);
    } finally {
      setSubmitting(false);
    }
  };

  const submitAyaka = async (keyOverride?: string, cookieOverride?: string) => {
    const k = (keyOverride ?? ayakaKey).trim();
    const c = (cookieOverride ?? ayakaCookie).trim();
    if (!k && !c) {
      toast.error("请复制或粘贴 AyakaMods Cookie / cURL 或 API Key");
      return;
    }
    setSubmitting(true);
    try {
      const snap = await api.validateAyakaAuth(k, c);
      toast.success(`AyakaMods 登录成功：${snap.auth.ayaka.username}`);
      setWatching(false);
      onSuccess(snap);
      onClose();
    } catch (e) {
      // On failure always leave watching mode so polling can never keep running silently.
      setWatching(false);
      toast.error(`A 网验证失败：${String(e)}`);
    } finally {
      setSubmitting(false);
    }
  };

  if (!site) return null;

  const isNexus = site === "nexus";

  const handleClose = () => {
    // Always kill clipboard polling and wipe any half-entered credential on close.
    setWatching(false);
    setSubmitting(false);
    setNexusKey("");
    setAyakaCookie("");
    setAyakaKey("");
    lastSeenRef.current = "";
    onClose();
  };

  return (
    <Modal
      open={!!site}
      onOpenChange={(open) => {
        if (!open) handleClose();
      }}
      title={isNexus ? "使用系统浏览器登录 Nexus Mods" : "使用系统浏览器登录 AyakaMods"}
      description={
        isNexus
          ? "直接在你的日常浏览器中完成登录并点击复制 Personal API Key，无需内置网页。"
          : "直接在系统浏览器登录 ayakamods.com，支持直接粘贴原始 Cookie、整段 Copy as cURL 或官方 API Key。"
      }
    >
      <div className="space-y-4">
        {/* Step 1: Launch system browser + auto clipboard watch */}
        <div className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-3.5">
          <div className="space-y-0.5">
            <div className="text-[13px] font-medium text-[var(--text-primary)]">
              第 1 步：打开系统浏览器完成授权
            </div>
            <div className="text-xs text-[var(--text-secondary)]">
              {watching ? (
                <span className="inline-flex items-center gap-1.5 text-[var(--accent)] font-medium">
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  正在监听剪贴板（最长 90 秒）：复制凭据后会自动填入下方输入框，需由你确认后验证
                </span>
              ) : isNexus ? (
                "点击右侧按钮直达 Nexus API Key 页面，滚到底部点一下 Copy 即可自动导入。"
              ) : (
                "登录后在任意请求右键 Copy as cURL 或复制 Cookie，切回本窗即可自动提取。"
              )}
            </div>
          </div>
          <div className="flex shrink-0 items-center gap-1.5">
            {watching && (
              <Button variant="ghost" size="sm" onClick={() => setWatching(false)}>
                停止监听
              </Button>
            )}
            <Button variant="primary" onClick={() => void openSystemBrowser()}>
              <ExternalLink className="h-3.5 w-3.5" />
              打开系统浏览器
            </Button>
          </div>
        </div>

        {/* Honest security transparency note for Ayaka */}
        {!isNexus && (
          <div className="flex items-start gap-2 rounded-lg border border-[var(--border-hairline)] bg-[var(--surface-card)] px-3 py-2 text-[11.5px] text-[var(--text-secondary)]">
            <ShieldAlert className="mt-0.5 h-3.5 w-3.5 shrink-0 text-amber-500" />
            <span>
              Windows 11 新版 Chrome / Edge 启用了 App-Bound Encryption v20 加密隔离，禁止外部程序静默窃取浏览器数据库；因此采用「系统浏览器登录 + 智能提取剪贴板 cURL/Cookie」最安全稳定。
            </span>
          </div>
        )}

        {/* Step 2: Direct input / auto-filled */}
        {isNexus ? (
          <div className="space-y-2">
            <label className="block text-xs font-medium text-[var(--text-secondary)]">
              Personal API Key（从剪贴板识别后会自动填入，需你确认再验证）
            </label>
            <Input
              type="password"
              autoComplete="off"
              spellCheck={false}
              value={nexusKey}
              onChange={(e) => setNexusKey(e.target.value)}
              placeholder="粘贴 Nexus Mods Personal API Key..."
            />
          </div>
        ) : (
          <div className="space-y-3">
            <div className="space-y-1.5">
              <label className="block text-xs font-medium text-[var(--text-secondary)]">
                Cookie 或整段 Copy as cURL（自动识别提取 xf_user / xf_session）
              </label>
              <Textarea
                rows={3}
                autoComplete="off"
                spellCheck={false}
                value={ayakaCookie}
                onChange={(e) => setAyakaCookie(e.target.value)}
                placeholder="直接粘贴整段 curl 'https://ayakamods.com/...' 或 xf_user=...; xf_session=..."
              />
            </div>
            <div className="space-y-1.5">
              <label className="block text-xs font-medium text-[var(--text-secondary)]">
                或官方 XF-Api-Key（可选）
              </label>
              <Input
                type="password"
                autoComplete="off"
                spellCheck={false}
                value={ayakaKey}
                onChange={(e) => setAyakaKey(e.target.value)}
                placeholder="可选：AyakaMods 开发者 API Key"
              />
            </div>
          </div>
        )}

        <div className="flex items-center justify-end gap-2 pt-1">
          <Button variant="ghost" onClick={handleClose}>
            取消
          </Button>
          <Button
            variant="primary"
            disabled={submitting}
            onClick={() => (isNexus ? void submitNexus() : void submitAyaka())}
          >
            {submitting ? (
              <Loader2 className="h-3.5 w-3.5 animate-spin" />
            ) : watching ? (
              <ClipboardCheck className="h-3.5 w-3.5" />
            ) : (
              <KeyRound className="h-3.5 w-3.5" />
            )}
            {submitting ? "验证中..." : "验证并登录"}
          </Button>
        </div>
      </div>
    </Modal>
  );
}
