import { useEffect, useState } from "react";
import {
  ArrowUpCircle,
  Bot,
  Check,
  Copy,
  ExternalLink,
  FolderOpen,
  Globe,
  HardDrive,
  Image as ImageIcon,
  Languages,
  Layers,
  Link2,
  LogOut,
  Palette,
  Pipette,
  RefreshCw,
  SlidersHorizontal,
  Sparkles,
  Star,
  Terminal,
  Trash2,
  UserCheck,
} from "lucide-react";
import type { AppSettings, AuthBundle, CacheStats, UpdateCheckResult } from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes } from "@/lib/format";
import { useTranslation } from "react-i18next";
import type { LanguageSetting } from "@/lib/i18n";
import { ACCENT_PRESETS, DEFAULT_ACCENT_HEX, normalizeHexColor } from "@/lib/theme";
import { PageHeaderTitle, PageShell, SectionGroup } from "@/components/layout/PageShell";
import { Badge, Button, Input, SegmentedControl, Select, Slider } from "@/components/ui/primitives";

const BUILTIN_MIRROR_IDS = [
  "auto",
  "gh-proxy.com",
  "ghfast.top",
  "ghproxy.net",
  "github.akams.cn",
  "direct",
] as const;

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
  onLanguageChange,
  onThemeChange,
  onAccentColorChange,
  onMaterialChange,
  onOpacityChange,
  onDeployModeChange,
  onDuplicatePolicyChange,
  onGithubMirrorChange,
  onSelectGameDir,
  onOpenDataDir,
  onClearCache,
  onCopyMcpConfig,
  updateInfo,
  appVersion,
  checkingUpdate,
  onCheckUpdate,
  onOpenUpdateModal,
  onOpenStarPrompt,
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
  onLanguageChange: (language: LanguageSetting) => void;
  onThemeChange: (theme: "system" | "dark" | "light") => void;
  onAccentColorChange: (hex: string) => void;
  onMaterialChange: (material: "mica" | "mica_alt" | "acrylic" | "solid") => void;
  onOpacityChange: (opacity: number) => void;
  onDeployModeChange: (mode: "auto" | "hardlink" | "copy") => void;
  onDuplicatePolicyChange: (policy: "ask" | "overwrite" | "keep_both") => void;
  onGithubMirrorChange: (mirror: string) => Promise<boolean>;
  onSelectGameDir: () => void;
  onOpenDataDir: () => void;
  onClearCache: () => void;
  onCopyMcpConfig: () => void;
  updateInfo: UpdateCheckResult | null;
  appVersion: string;
  checkingUpdate: boolean;
  onCheckUpdate: () => void;
  onOpenUpdateModal: () => void;
  onOpenStarPrompt: () => void;
}) {
  const { t } = useTranslation();
  const nexusLogged = auth.nexus.logged_in;
  const ayakaLogged = auth.ayaka.logged_in;
  const activeAccent = normalizeHexColor(settings.accent_color) ?? DEFAULT_ACCENT_HEX;
  const activePreset = ACCENT_PRESETS.find((p) => p.hex === activeAccent);
  const [hexDraft, setHexDraft] = useState<string | null>(null);
  const savedMirror = settings.github_mirror || "auto";
  const isSavedCustomMirror = !BUILTIN_MIRROR_IDS.includes(
    savedMirror as (typeof BUILTIN_MIRROR_IDS)[number]
  );
  const [customMirrorOpen, setCustomMirrorOpen] = useState(false);
  const [customMirrorDraft, setCustomMirrorDraft] = useState(
    isSavedCustomMirror ? savedMirror : ""
  );
  const [savingMirror, setSavingMirror] = useState(false);

  useEffect(() => {
    if (isSavedCustomMirror) {
      setCustomMirrorDraft(savedMirror);
    }
  }, [isSavedCustomMirror, savedMirror]);
  const mirrorSelectValue =
    customMirrorOpen || isSavedCustomMirror ? "custom" : savedMirror;

  const commitCustomMirror = async () => {
    const trimmed = customMirrorDraft.trim();
    if (!trimmed || savingMirror) return;
    setSavingMirror(true);
    try {
      const ok = await onGithubMirrorChange(trimmed);
      if (ok) {
        setCustomMirrorOpen(false);
      }
    } finally {
      setSavingMirror(false);
    }
  };

  const commitHexDraft = (raw: string) => {
    const normalized = normalizeHexColor(raw.startsWith("#") ? raw : `#${raw}`);
    if (normalized) {
      onAccentColorChange(normalized);
    }
    setHexDraft(null);
  };

  return (
    <PageShell headerLeft={<PageHeaderTitle title={t("settings.title")} />}>
      <div className="min-h-0 flex-1 overflow-y-auto px-6 py-5">
        <div className="mx-auto max-w-3xl space-y-6">
          <SectionGroup title={t("settings.secNexus")}>
            <SettingRow
              icon={<UserCheck className="h-4 w-4" />}
              title={t("settings.nexusAccountTitle")}
              description={
                nexusLogged
                  ? auth.nexus.is_premium
                    ? t("settings.nexusLoggedPremium", { username: auth.nexus.username })
                    : t("settings.nexusLoggedFree", { username: auth.nexus.username })
                  : t("settings.nexusUnlogged")
              }
              right={
                <>
                  {nexusLogged && <Badge tone="ok">{auth.nexus.username}</Badge>}
                  <Button variant="primary" onClick={() => onOpenAuth("nexus")}>
                    <ExternalLink className="h-3.5 w-3.5" />
                    {nexusLogged ? t("settings.switchAccount") : t("settings.signInBrowser")}
                  </Button>
                  {nexusLogged && (
                    <Button
                      variant="ghost"
                      size="icon"
                      onClick={onLogoutNexus}
                      title={t("settings.signOut")}
                    >
                      <LogOut className="h-4 w-4" />
                    </Button>
                  )}
                </>
              }
            />
            <SettingRow
              icon={<Link2 className="h-4 w-4" />}
              title={t("settings.nxmTitle")}
              description={nxmRegistered ? t("settings.nxmDescBound") : t("settings.nxmDescUnbound")}
              right={
                <>
                  {nxmRegistered && <Badge tone="ok">{t("settings.nxmBoundBadge")}</Badge>}
                  <Button variant="secondary" onClick={onRegisterNxm}>
                    {nxmRegistered ? t("settings.nxmRebind") : t("settings.nxmBind")}
                  </Button>
                </>
              }
            />
          </SectionGroup>

          <SectionGroup title={t("settings.secAyaka")}>
            <SettingRow
              icon={<UserCheck className="h-4 w-4" />}
              title={t("settings.ayakaAccountTitle")}
              description={
                ayakaLogged
                  ? t("settings.ayakaLogged", { username: auth.ayaka.username })
                  : t("settings.ayakaUnlogged")
              }
              right={
                <>
                  {ayakaLogged && <Badge tone="ok">{auth.ayaka.username}</Badge>}
                  <Button variant="primary" onClick={() => onOpenAuth("ayaka")}>
                    <ExternalLink className="h-3.5 w-3.5" />
                    {ayakaLogged ? t("settings.switchAccount") : t("settings.signInBrowser")}
                  </Button>
                  {ayakaLogged && (
                    <Button
                      variant="ghost"
                      size="icon"
                      onClick={onLogoutAyaka}
                      title={t("settings.signOut")}
                    >
                      <LogOut className="h-4 w-4" />
                    </Button>
                  )}
                </>
              }
            />
          </SectionGroup>

          <SectionGroup title={t("settings.secAppearance")}>
            <SettingRow
              icon={<Languages className="h-4 w-4" />}
              title={t("settings.languageTitle")}
              description={t("settings.languageDesc")}
              right={
                <SegmentedControl
                  value={settings.language ?? "system"}
                  onChange={onLanguageChange}
                  layoutId="settings-lang-seg"
                  options={[
                    { value: "system", label: t("settings.langSystem") },
                    { value: "zh-CN", label: t("settings.langZh") },
                    { value: "en-US", label: t("settings.langEn") },
                  ]}
                />
              }
            />
            <SettingRow
              icon={<Palette className="h-4 w-4" />}
              title={t("settings.themeTitle")}
              description={t("settings.themeDesc")}
              right={
                <SegmentedControl
                  value={settings.theme}
                  onChange={onThemeChange}
                  layoutId="settings-theme-seg"
                  options={[
                    { value: "system", label: t("settings.themeSystem") },
                    { value: "light", label: t("settings.themeLight") },
                    { value: "dark", label: t("settings.themeDark") },
                  ]}
                />
              }
            />
            <SettingRow
              icon={<Sparkles className="h-4 w-4" />}
              title={t("settings.accentTitle")}
              description={
                activePreset
                  ? t("settings.accentPresetDesc", {
                      name: activePreset.name,
                      hex: activeAccent.toUpperCase(),
                    })
                  : t("settings.accentCustomDesc", { hex: activeAccent.toUpperCase() })
              }
              right={
                <div className="flex items-center gap-2">
                  <div
                    className="flex items-center gap-1.5"
                    role="radiogroup"
                    aria-label={t("settings.accentTitle")}
                  >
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
                            selected &&
                              "ring-2 ring-[var(--text-primary)] ring-offset-2 ring-offset-[var(--surface-card)] scale-105"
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
                      title={t("settings.accentPickTitle")}
                      className="inline-flex items-center cursor-pointer text-[var(--accent)] hover:opacity-80"
                    >
                      <Pipette className="h-3.5 w-3.5" />
                      <input
                        type="color"
                        aria-label={t("settings.accentPickAria")}
                        value={activeAccent}
                        onChange={(e) => onAccentColorChange(e.target.value)}
                        className="sr-only"
                      />
                    </label>
                    <input
                      type="text"
                      aria-label={t("settings.accentHexAria")}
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
              title={t("settings.materialTitle")}
              description={t("settings.materialDesc")}
              right={
                <SegmentedControl
                  value={settings.window_material}
                  onChange={onMaterialChange}
                  layoutId="settings-material-seg"
                  options={[
                    { value: "mica", label: "Mica" },
                    { value: "mica_alt", label: "Mica Alt" },
                    { value: "acrylic", label: "Acrylic" },
                    { value: "solid", label: t("settings.materialSolid") },
                  ]}
                />
              }
            />
            <SettingRow
              icon={<SlidersHorizontal className="h-4 w-4" />}
              title={t("settings.opacityTitle")}
              description={t("settings.opacityDesc", {
                value:
                  settings.window_material === "solid"
                    ? t("settings.opacitySolid")
                    : `${settings.surface_opacity}%`,
              })}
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
                      aria-label={t("settings.opacityTitle")}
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
              title={t("settings.deployModeTitle")}
              description={t("settings.deployModeDesc")}
              right={
                <Select
                  value={settings.deploy_mode}
                  onValueChange={(v) => onDeployModeChange(v as "auto" | "hardlink" | "copy")}
                  options={[
                    { value: "auto", label: t("settings.deployAuto") },
                    { value: "hardlink", label: t("settings.deployHardlink") },
                    { value: "copy", label: t("settings.deployCopy") },
                  ]}
                  className="w-52"
                />
              }
            />
            <SettingRow
              icon={<RefreshCw className="h-4 w-4" />}
              title={t("settings.dupPolicyTitle")}
              description={t("settings.dupPolicyDesc")}
              right={
                <Select
                  value={settings.duplicate_import_policy ?? "ask"}
                  onValueChange={(v) =>
                    onDuplicatePolicyChange(v as "ask" | "overwrite" | "keep_both")
                  }
                  options={[
                    { value: "ask", label: t("settings.dupPolicyAsk") },
                    { value: "overwrite", label: t("settings.dupPolicyOverwrite") },
                    { value: "keep_both", label: t("settings.dupPolicyKeepBoth") },
                  ]}
                  className="w-52"
                />
              }
            />
            <SettingRow
              icon={<FolderOpen className="h-4 w-4" />}
              title={t("settings.gameDirTitle")}
              description={installDir || t("settings.gameDirUnset")}
              right={
                <Button variant="secondary" onClick={onSelectGameDir}>
                  {t("settings.changeDir")}
                </Button>
              }
            />
            <SettingRow
              icon={<FolderOpen className="h-4 w-4" />}
              title={t("settings.baseDirTitle")}
              description={baseDir}
              right={
                <Button variant="secondary" onClick={onOpenDataDir}>
                  {t("settings.openDir")}
                </Button>
              }
            />
          </SectionGroup>

          <SectionGroup title={t("settings.secAgent")}>
            <SettingRow
              icon={<Bot className="h-4 w-4" />}
              title={t("settings.mcpTitle")}
              description={t("settings.mcpDesc")}
              right={
                <Button variant="primary" onClick={onCopyMcpConfig}>
                  <Copy className="h-3.5 w-3.5" />
                  {t("settings.copyMcp")}
                </Button>
              }
            />
            <SettingRow
              icon={<Terminal className="h-4 w-4" />}
              title={t("settings.cliTitle")}
              description={t("settings.cliDesc")}
              right={<Badge tone="accent">JSON stdout</Badge>}
            />
          </SectionGroup>

          <SectionGroup title={t("settings.secCacheUpdate")}>
            <SettingRow
              icon={<ImageIcon className="h-4 w-4" />}
              title={t("settings.cacheTitle")}
              description={t("settings.cacheDesc", {
                count: cacheStats.file_count,
                used: formatBytes(cacheStats.total_bytes),
                max: formatBytes(cacheStats.max_bytes),
                days: cacheStats.ttl_days,
              })}
              right={
                <Button variant="secondary" onClick={onClearCache}>
                  <Trash2 className="h-3.5 w-3.5" />
                  {t("settings.clearCache")}
                </Button>
              }
            />
            <SettingRow
              icon={<ArrowUpCircle className="h-4 w-4" />}
              title={t("settings.updaterTitle")}
              description={
                updateInfo?.has_update
                  ? t("settings.updaterHasUpdate", {
                      latest: updateInfo.latest_version,
                      current: updateInfo.current_version,
                    })
                  : t("settings.updaterCurrent", {
                      current: updateInfo?.current_version ?? appVersion,
                    })
              }
              right={
                <>
                  {updateInfo?.has_update && (
                    <Button variant="accent" onClick={onOpenUpdateModal}>
                      {t("settings.viewUpdate", { version: updateInfo.latest_version })}
                    </Button>
                  )}
                  <Button
                    variant="secondary"
                    disabled={checkingUpdate}
                    onClick={onCheckUpdate}
                    className="min-w-[86px]"
                  >
                    {checkingUpdate ? t("settings.checking") : t("settings.checkUpdate")}
                  </Button>
                </>
              }
            />
            <div className="space-y-2.5 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-4 py-3.5">
              <div className="flex items-center justify-between gap-4">
                <div className="flex min-w-0 items-center gap-3.5">
                  <div className="flex h-8.5 w-8.5 shrink-0 items-center justify-center rounded-lg bg-[var(--surface-subtle)] text-[var(--text-secondary)]">
                    <Globe className="h-4 w-4" />
                  </div>
                  <div className="min-w-0">
                    <div className="text-[13.5px] font-medium text-[var(--text-primary)]">
                      {t("settings.mirrorTitle")}
                    </div>
                    <div
                      title={t("settings.mirrorDesc")}
                      className="mt-0.5 truncate text-xs text-[var(--text-secondary)]"
                    >
                      {t("settings.mirrorDesc")}
                    </div>
                  </div>
                </div>
                <div className="flex shrink-0 items-center gap-2">
                  <Select
                    value={mirrorSelectValue}
                    onValueChange={(v) => {
                      if (v === "custom") {
                        setCustomMirrorOpen(true);
                        if (isSavedCustomMirror) setCustomMirrorDraft(savedMirror);
                      } else {
                        setCustomMirrorOpen(false);
                        void onGithubMirrorChange(v);
                      }
                    }}
                    options={[
                      { value: "auto", label: t("settings.mirrorAuto") },
                      { value: "gh-proxy.com", label: t("settings.mirrorGhProxy") },
                      { value: "ghfast.top", label: t("settings.mirrorGhFast") },
                      { value: "ghproxy.net", label: t("settings.mirrorGhProxyNet") },
                      { value: "github.akams.cn", label: t("settings.mirrorAkams") },
                      { value: "direct", label: t("settings.mirrorDirect") },
                      { value: "custom", label: t("settings.mirrorCustom") },
                    ]}
                    className="w-60"
                  />
                </div>
              </div>
              {(customMirrorOpen || isSavedCustomMirror) && (
                <div className="flex items-center gap-2 pl-12">
                  <Input
                    value={customMirrorDraft}
                    onChange={(e) => setCustomMirrorDraft(e.target.value)}
                    onKeyDown={(e) => {
                      if (e.key === "Enter") void commitCustomMirror();
                    }}
                    placeholder={t("settings.mirrorCustomPlaceholder")}
                    className="font-mono-code text-xs"
                  />
                  <Button
                    variant="primary"
                    disabled={savingMirror || !customMirrorDraft.trim()}
                    onClick={() => void commitCustomMirror()}
                  >
                    {t("settings.mirrorCustomSave")}
                  </Button>
                </div>
              )}
            </div>
            <SettingRow
              icon={<Star className="h-4 w-4 text-[var(--accent)]" />}
              title={t("settings.starTitle")}
              description={t("settings.starDesc")}
              right={
                <Button variant="secondary" onClick={onOpenStarPrompt}>
                  <Star className="h-3.5 w-3.5 text-[var(--accent)]" />
                  {t("settings.starBtn")}
                </Button>
              }
            />
          </SectionGroup>
        </div>
      </div>
    </PageShell>
  );
}
