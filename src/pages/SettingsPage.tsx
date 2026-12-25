import { useState } from "react";
import {
  ArrowUpCircle,
  Bot,
  Check,
  Copy,
  ExternalLink,
  FolderOpen,
  HardDrive,
  Image as ImageIcon,
  Layers,
  Link2,
  LogOut,
  Palette,
  Pipette,
  SlidersHorizontal,
  Sparkles,
  Terminal,
  Trash2,
  UserCheck,
} from "lucide-react";
import type { AppSettings, AuthBundle, CacheStats, UpdateCheckResult } from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes } from "@/lib/format";
import { ACCENT_PRESETS, DEFAULT_ACCENT_HEX, normalizeHexColor } from "@/lib/theme";
import { PageHeaderTitle, PageShell, SectionGroup } from "@/components/layout/PageShell";
import { Badge, Button, SegmentedControl, Select, Slider } from "@/components/ui/primitives";

function SettingRow({
  icon,
  title,
  description,
  right,
}: {
  icon: React.ReactNode;
  title: string;
  description: string;
  right: React.ReactNode;
}) {
  return (
    <div className="flex items-center justify-between gap-4 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-4 py-3.5">
      <div className="flex min-w-0 items-center gap-3.5">
        <div className="flex h-8.5 w-8.5 shrink-0 items-center justify-center rounded-lg bg-[var(--surface-subtle)] text-[var(--text-secondary)]">
          {icon}
        </div>
        <div className="min-w-0">
          <div className="text-[13.5px] font-medium text-[var(--text-primary)]">{title}</div>
          {/* Global `user-select: none` blocks copying paths — re-enable selection here. */}
          <div
            title={description}
            className="mt-0.5 truncate text-xs text-[var(--text-secondary)] select-text cursor-text"
          >
            {description}
          </div>
        </div>
      </div>
      <div className="flex shrink-0 items-center gap-2">{right}</div>
    </div>
  );
}

export function SettingsPage({
  auth,
  settings,
  installDir,
  baseDir,
  nxmRegistered,
  cacheStats,
  onOpenAuth,
  onLogoutNexus,
  onLogoutAyaka,
  onRegisterNxm,
  onThemeChange,
  onAccentColorChange,
  onMaterialChange,
  onOpacityChange,
  onDeployModeChange,
  onSelectGameDir,
  onOpenDataDir,
  onClearCache,
  onCopyMcpConfig,
  updateInfo,
  appVersion,
  checkingUpdate,
  onCheckUpdate,
  onOpenUpdateModal,
}: {
  auth: AuthBundle;
  settings: AppSettings;
  installDir: string | null;
  baseDir: string;
  nxmRegistered: boolean;
  cacheStats: CacheStats;
  onOpenAuth: (site: "nexus" | "ayaka") => void;
  onLogoutNexus: () => void;
  onLogoutAyaka: () => void;
  onRegisterNxm: () => void;
  onThemeChange: (theme: "system" | "dark" | "light") => void;
  onAccentColorChange: (hex: string) => void;
  onMaterialChange: (material: "mica" | "mica_alt" | "acrylic" | "solid") => void;
  onOpacityChange: (opacity: number) => void;
  onDeployModeChange: (mode: "auto" | "hardlink" | "copy") => void;
  onSelectGameDir: () => void;
  onOpenDataDir: () => void;
  onClearCache: () => void;
  onCopyMcpConfig: () => void;
  updateInfo: UpdateCheckResult | null;
  appVersion: string;
  checkingUpdate: boolean;
  onCheckUpdate: () => void;
  onOpenUpdateModal: () => void;
}) {
  const nexusLogged = auth.nexus.logged_in;
  const ayakaLogged = auth.ayaka.logged_in;
  const activeAccent = normalizeHexColor(settings.accent_color) ?? DEFAULT_ACCENT_HEX;
  const activePreset = ACCENT_PRESETS.find((p) => p.hex === activeAccent);
  const [hexDraft, setHexDraft] = useState<string | null>(null);

  const commitHexDraft = (raw: string) => {
    const normalized = normalizeHexColor(raw.startsWith("#") ? raw : `#${raw}`);
    if (normalized) {
      onAccentColorChange(normalized);
    }
    setHexDraft(null);
  };

  return (
    <PageShell headerLeft={<PageHeaderTitle title="账号授权与设置" />}>
      <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
        <div className="mx-auto max-w-3xl space-y-6">
          <SectionGroup title="Nexus Mods（N 网）">
            <SettingRow
              icon={<UserCheck className="h-4 w-4" />}
              title="Nexus Mods 账号"
              description={
                nexusLogged
                  ? `已登录：${auth.nexus.username}（${auth.nexus.is_premium ? "Premium 应用内一键直下" : "Free · 通过 nxm:// 自动接管应用内下载"}）`
                  : "打开系统浏览器授权并自动识别 API Key，零内置卡顿网页"
              }
              right={
                <>
                  {nexusLogged && <Badge tone="ok">{auth.nexus.username}</Badge>}
                  <Button variant="primary" onClick={() => onOpenAuth("nexus")}>
                    <ExternalLink className="h-3.5 w-3.5" />
                    {nexusLogged ? "切换账号" : "系统浏览器登录"}
                  </Button>
                  {nexusLogged && (
                    <Button variant="ghost" size="icon" onClick={onLogoutNexus} title="退出登录">
                      <LogOut className="h-4 w-4" />
                    </Button>
                  )}
                </>
              }
            />
            <SettingRow
              icon={<Link2 className="h-4 w-4" />}
              title="nxm:// 协议接管"
              description={
                nxmRegistered
                  ? "已精确绑定当前 hd2mm.exe：点 Slow Download 直接回传应用内下载，不被第三方下载器拦截"
                  : "绑定后，N 网免费账号可由本应用直接接管下载并自动入库"
              }
              right={
                <>
                  {nxmRegistered && <Badge tone="ok">已精确绑定</Badge>}
                  <Button variant="secondary" onClick={onRegisterNxm}>
                    {nxmRegistered ? "重新绑定" : "一键绑定协议"}
                  </Button>
                </>
              }
            />
          </SectionGroup>

          <SectionGroup title="AyakaMods（A 网）">
            <SettingRow
              icon={<UserCheck className="h-4 w-4" />}
              title="AyakaMods 账号"
              description={
                ayakaLogged
                  ? `已登录：${auth.ayaka.username}（支持应用内一键直下并自动入库，完全不经浏览器）`
                  : "使用系统浏览器登录，支持从剪贴板提取 Cookie / Copy as cURL 并自动填入（需确认后验证）"
              }
              right={
                <>
                  {ayakaLogged && <Badge tone="ok">{auth.ayaka.username}</Badge>}
                  <Button variant="primary" onClick={() => onOpenAuth("ayaka")}>
                    <ExternalLink className="h-3.5 w-3.5" />
                    {ayakaLogged ? "切换账号" : "系统浏览器登录"}
                  </Button>
                  {ayakaLogged && (
                    <Button variant="ghost" size="icon" onClick={onLogoutAyaka} title="退出登录">
                      <LogOut className="h-4 w-4" />
                    </Button>
                  )}
                </>
              }
            />
          </SectionGroup>

          <SectionGroup title="外观与部署">
            <SettingRow
              icon={<Palette className="h-4 w-4" />}
              title="界面主题"
              description="曜石黑 / 象牙白单色极简基底，同步 Win11 Mica 材质与深浅色自适应"
              right={
                <SegmentedControl
                  value={settings.theme}
                  onChange={onThemeChange}
                  layoutId="settings-theme-seg"
                  options={[
                    { value: "system", label: "跟随系统" },
                    { value: "light", label: "浅色" },
                    { value: "dark", label: "深色" },
                  ]}
                />
              }
            />
            <SettingRow
              icon={<Sparkles className="h-4 w-4" />}
              title="主题强调色"
              description={
                activePreset
                  ? `当前预设：${activePreset.name}（${activeAccent.toUpperCase()}）· 自动计算按钮高对比度前景色`
                  : `自定义强调色：${activeAccent.toUpperCase()} · 自动适配浅色与深色可读性`
              }
              right={
                <div className="flex items-center gap-2">
                  <div className="flex items-center gap-1.5" role="radiogroup" aria-label="预设主题色">
                    {ACCENT_PRESETS.map((preset) => {
                      const selected = activeAccent === preset.hex;
                      return (
                        <button
                          key={preset.id}
                          type="button"
                          role="radio"
                          aria-checked={selected}
                          title={`${preset.name} (${preset.hex.toUpperCase()})`}
                          onClick={() => onAccentColorChange(preset.hex)}
                          className={cn(
                            "relative flex h-6 w-6 items-center justify-center rounded-full transition-transform duration-150 hover:scale-110 cursor-pointer focus-visible:outline-none focus-visible:ring-2 focus-visible:ring-[var(--accent)] focus-visible:ring-offset-2 focus-visible:ring-offset-[var(--surface-card)]",
                            selected && "ring-2 ring-[var(--text-primary)] ring-offset-2 ring-offset-[var(--surface-card)] scale-105"
                          )}
                          style={{ backgroundColor: preset.hex }}
                        >
                          {selected && (
                            <Check className="h-3 w-3 stroke-[3] accent-contrast-fg" />
                          )}
                        </button>
                      );
                    })}
                  </div>

                  <span className="h-4 w-px bg-[var(--border-strong)]" />

                  <div className="inline-flex h-7 items-center gap-1.5 rounded-lg border border-[var(--border-strong)] bg-[var(--surface-subtle)] px-2 text-[11px] font-medium text-[var(--text-secondary)] transition-colors hover:border-[var(--accent)]">
                    <label
                      title="点击打开自定义取色器"
                      className="inline-flex items-center cursor-pointer text-[var(--accent)] hover:opacity-80"
                    >
                      <Pipette className="h-3.5 w-3.5" />
                      <input
                        type="color"
                        aria-label="自定义主题色取色器"
                        value={activeAccent}
                        onChange={(e) => onAccentColorChange(e.target.value)}
                        className="sr-only"
                      />
                    </label>
                    <input
                      type="text"
                      aria-label="自定义十六进制色值"
                      value={hexDraft ?? activeAccent.toUpperCase()}
                      onFocus={() => setHexDraft(activeAccent.toUpperCase())}
                      onChange={(e) => {
                        const val = e.target.value;
                        setHexDraft(val);
                        const valid = normalizeHexColor(val.startsWith("#") ? val : `#${val}`);
                        if (valid) onAccentColorChange(valid);
                      }}
                      onBlur={(e) => commitHexDraft(e.target.value)}
                      onKeyDown={(e) => {
                        if (e.key === "Enter") {
                          commitHexDraft((e.target as HTMLInputElement).value);
                          (e.target as HTMLInputElement).blur();
                        } else if (e.key === "Escape") {
                          setHexDraft(null);
                          (e.target as HTMLInputElement).blur();
                        }
                      }}
                      maxLength={7}
                      spellCheck={false}
                      className="w-[62px] bg-transparent font-mono-code text-[11px] text-[var(--text-primary)] outline-none uppercase"
                    />
                  </div>
                </div>
              }
            />
            <SettingRow
              icon={<Layers className="h-4 w-4" />}
              title="Windows 11 窗口材质"
              description="实时切换原生 Mica / Mica Alt / Acrylic 磨砂半透明或纯净实色底"
              right={
                <SegmentedControl
                  value={settings.window_material}
                  onChange={onMaterialChange}
                  layoutId="settings-material-seg"
                  options={[
                    { value: "mica", label: "Mica" },
                    { value: "mica_alt", label: "Mica Alt" },
                    { value: "acrylic", label: "Acrylic" },
                    { value: "solid", label: "纯色" },
                  ]}
                />
              }
            />
            <SettingRow
              icon={<SlidersHorizontal className="h-4 w-4" />}
              title="界面表面不透明度"
              description={`当前 ${settings.window_material === "solid" ? "100%（纯色模式）" : `${settings.surface_opacity}%`} · 调低可增强桌面壁纸与毛玻璃透光感`}
              right={
                <div className="flex items-center gap-3">
                  <div className="w-36 flex items-center">
                    <Slider
                      min={55}
                      max={100}
                      step={1}
                      disabled={settings.window_material === "solid"}
                      value={settings.window_material === "solid" ? 100 : settings.surface_opacity}
                      onChange={onOpacityChange}
                      aria-label="界面表面不透明度"
                      valueText={
                        settings.window_material === "solid"
                          ? "100%"
                          : `${settings.surface_opacity}%`
                      }
                    />
                  </div>
                  <span className="w-10 text-right font-mono-code text-xs text-[var(--text-secondary)] tabular-nums">
                    {settings.window_material === "solid" ? "100%" : `${settings.surface_opacity}%`}
                  </span>
                </div>
              }
            />
            <SettingRow
              icon={<HardDrive className="h-4 w-4" />}
              title="Mod 部署方式"
              description="同盘自动使用 NTFS 硬链接（0 写入、0 额外空间），跨盘自动回退复制"
              right={
                <Select
                  value={settings.deploy_mode}
                  onValueChange={(v) => onDeployModeChange(v as "auto" | "hardlink" | "copy")}
                  options={[
                    { value: "auto", label: "自动（同盘 NTFS 硬链接）" },
                    { value: "hardlink", label: "强制硬链接" },
                    { value: "copy", label: "强制物理复制" },
                  ]}
                  className="w-52"
                />
              }
            />
            <SettingRow
              icon={<FolderOpen className="h-4 w-4" />}
              title="游戏 data 目录"
              description={installDir || "未配置 Helldivers 2 data 目录"}
              right={
                <Button variant="secondary" onClick={onSelectGameDir}>
                  更改目录
                </Button>
              }
            />
            <SettingRow
              icon={<FolderOpen className="h-4 w-4" />}
              title="本地 Mod 库目录"
              description={baseDir}
              right={
                <Button variant="secondary" onClick={onOpenDataDir}>
                  打开目录
                </Button>
              }
            />
          </SectionGroup>

          <SectionGroup title="Agent-Native 接入（MCP / CLI）">
            <SettingRow
              icon={<Bot className="h-4 w-4" />}
              title="内置 Stdio MCP Server（hd2mm --mcp）"
              description="让 Claude / Gemini / OMP / Cursor 直接查询冲突、开关排序 Mod 并执行硬链接同步"
              right={
                <Button variant="primary" onClick={onCopyMcpConfig}>
                  <Copy className="h-3.5 w-3.5" />
                  复制 MCP 配置 JSON
                </Button>
              }
            />
            <SettingRow
              icon={<Terminal className="h-4 w-4" />}
              title="无头 JSON 命令行（hd2mm --cli）"
              description="支持 status / list / conflicts / toggle / deploy / purge / profile / loadout 子命令"
              right={<Badge tone="accent">JSON stdout</Badge>}
            />
          </SectionGroup>

          <SectionGroup title="本地封面缓存与版本更新">
            <SettingRow
              icon={<ImageIcon className="h-4 w-4" />}
              title="市场封面缩略图缓存"
              description={`已缓存 ${cacheStats.file_count} 张缩略图 · ${formatBytes(cacheStats.total_bytes)} / 上限 ${formatBytes(cacheStats.max_bytes)} · 自动淘汰 ${cacheStats.ttl_days} 天过期文件`}
              right={
                <Button variant="secondary" onClick={onClearCache}>
                  <Trash2 className="h-3.5 w-3.5" />
                  清空缓存
                </Button>
              }
            />
            <SettingRow
              icon={<ArrowUpCircle className="h-4 w-4" />}
              title="GitHub Releases 自动更新"
              description={
                updateInfo?.has_update
                  ? `发现新版本 v${updateInfo.latest_version}（当前 v${updateInfo.current_version}）`
                  : `当前版本 v${updateInfo?.current_version ?? appVersion} · 直连官方 GitHub Releases 零遥测`
              }
              right={
                <>
                  {updateInfo?.has_update && (
                    <Button variant="accent" onClick={onOpenUpdateModal}>
                      查看更新 v{updateInfo.latest_version}
                    </Button>
                  )}
                  <Button
                    variant="secondary"
                    disabled={checkingUpdate}
                    onClick={onCheckUpdate}
                    className="min-w-[86px]"
                  >
                    {checkingUpdate ? "检查中..." : "检查更新"}
                  </Button>
                </>
              }
            />
          </SectionGroup>
        </div>
      </div>
    </PageShell>
  );
}
