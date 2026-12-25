import { useCallback, useEffect, useRef, useState } from "react";
import { getVersion } from "@tauri-apps/api/app";
import { listen } from "@tauri-apps/api/event";
import { open as openDialog } from "@tauri-apps/plugin-dialog";
import {
  ArrowUpCircle,
  Bookmark,
  Bug,
  Compass,
  Download,
  ExternalLink,
  FolderUp,
  Globe,
  Layers,
  Moon,
  Play,
  RefreshCw,
  Settings,
  Sun,
} from "lucide-react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import { Toaster, toast } from "sonner";
import {
  api,
  type DownloadProgressEvent,
  type LibrarySnapshot,
  type ModMeta,
  type OptionGroup,
  type RemoteFile,
  type RemoteMod,
  type UpdateCheckResult,
} from "@/lib/api";
import { cn } from "@/lib/cn";
import { Button, Modal } from "@/components/ui/primitives";
import { TitleBar } from "@/components/TitleBar";
import { AuthSheet } from "@/components/AuthSheet";
import { CommandPalette } from "@/components/CommandPalette";
import { ProfilesModal } from "@/components/ProfilesModal";
import { CrashBisectModal } from "@/components/CrashBisectModal";
import { LibraryPage } from "@/pages/LibraryPage";
import {
  MarketplacePage,
  loadInitialMarketMemory,
  type MarketMemoryState,
} from "@/pages/MarketplacePage";
import { DownloadsPage, type DownloadTaskItem } from "@/pages/DownloadsPage";
import { SettingsPage } from "@/pages/SettingsPage";

type NavPage = "library" | "market" | "downloads" | "settings";

export function App() {
  const [page, setPage] = useState<NavPage>("library");
  const [snap, setSnap] = useState<LibrarySnapshot | null>(null);
  const [activeModId, setActiveModId] = useState<string | null>(null);
  const [activeGroups, setActiveGroups] = useState<OptionGroup[]>([]);
  const [busy, setBusy] = useState(false);

  const [marketMemory, setMarketMemory] = useState<MarketMemoryState>(loadInitialMarketMemory);
  const [authSite, setAuthSite] = useState<"nexus" | "ayaka" | null>(null);
  const [warOpen, setWarOpen] = useState(false);
  const [warLoading, setWarLoading] = useState(false);
  const [tasks, setTasks] = useState<DownloadTaskItem[]>([]);
  const [dragHovering, setDragHovering] = useState(false);
  const [paletteOpen, setPaletteOpen] = useState(false);
  const [profilesOpen, setProfilesOpen] = useState(false);
  const [bisectOpen, setBisectOpen] = useState(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [appVersion, setAppVersion] = useState("2.0.0");
  const [systemDark, setSystemDark] = useState(() =>
    window.matchMedia("(prefers-color-scheme: dark)").matches
  );
  const opacitySaveTimerRef = useRef<number | null>(null);
  const activeOptReqRef = useRef(0);
  const [confirmState, setConfirmState] = useState<{
    title: string;
    description: string;
    confirmLabel: string;
    variant: "primary" | "accent" | "danger";
    onConfirm: () => Promise<void> | void;
  } | null>(null);

  const applyVisualSettings = useCallback(
    (theme: "system" | "dark" | "light", material: string, opacity: number, sysDark: boolean) => {
      const isDark = theme === "dark" || (theme === "system" && sysDark);
      document.documentElement.classList.toggle("dark", isDark);
      document.documentElement.setAttribute("data-material", material);
      const alpha = material === "solid" ? 1 : Math.max(0.55, Math.min(1, opacity / 100));
      document.documentElement.style.setProperty("--surface-alpha", alpha.toFixed(2));
    },
    []
  );

  const refreshActiveGroups = useCallback(async (modId: string) => {
    const seq = ++activeOptReqRef.current;
    try {
      const groups = await api.getModOptions(modId);
      if (seq === activeOptReqRef.current) setActiveGroups(groups);
    } catch {
      if (seq === activeOptReqRef.current) setActiveGroups([]);
    }
  }, []);

  const applySnapshotAndRefresh = useCallback(
    (next: LibrarySnapshot) => {
      setSnap(next);
      if (activeModId && next.mods.some((m) => m.id === activeModId)) {
        void refreshActiveGroups(activeModId);
      }
    },
    [activeModId, refreshActiveGroups]
  );

  const loadSnapshot = useCallback(async () => {
    const s = await api.getSnapshot();
    setSnap(s);
    applyVisualSettings(
      s.settings.theme,
      s.settings.window_material,
      s.settings.surface_opacity,
      systemDark
    );
  }, [applyVisualSettings, systemDark]);

  // Global Ctrl+K Command Palette shortcut (respects IME, modifiers & open Radix modals!)
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing || e.shiftKey || e.altKey) return;
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === "k") {
        if (!paletteOpen && document.querySelector('[role="dialog"]')) return;
        e.preventDefault();
        setPaletteOpen((v) => !v);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [paletteOpen]);

  // Mount-only startup tasks (decoupled from systemDark so OS theme switches never spam GitHub API!)
  useEffect(() => {
    void loadSnapshot();
    void getVersion()
      .then((v) => setAppVersion(v))
      .catch(() => {});
    void api
      .refreshWarStatus()
      .then((text) => setSnap((prev) => (prev ? { ...prev, war_text: text } : prev)))
      .catch(() => {});
    void api
      .checkForUpdates()
      .then((res) => setUpdateInfo(res))
      .catch(() => {});
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  useEffect(() => {
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = (ev: MediaQueryListEvent) => {
      setSystemDark(ev.matches);
      if (snap?.settings.theme === "system") {
        applyVisualSettings(
          "system",
          snap.settings.window_material,
          snap.settings.surface_opacity,
          ev.matches
        );
      }
    };
    mq.addEventListener("change", listener);
    return () => mq.removeEventListener("change", listener);
  }, [snap?.settings.theme, snap?.settings.window_material, snap?.settings.surface_opacity, applyVisualSettings]);

  useEffect(() => {
    const unlistenProgress = listen<DownloadProgressEvent>("download-progress", (ev) => {
      const p = ev.payload;
      setTasks((prev) =>
        prev.map((t) =>
          t.id === p.task_id
            ? { ...t, current: p.current, total: p.total, message: p.message, status: p.status }
            : t
        )
      );
    });

    const unlistenNxm = listen<string>("nxm-link", (ev) => {
      const uri = ev.payload;
      const taskId = `nxm_${Date.now()}`;
      setTasks((prev) => [
        {
          id: taskId,
          title: uri,
          source: "Nexus nxm://",
          current: 0,
          total: 0,
          message: "正在通过 nxm:// 解析并开始应用内下载...",
          status: "running",
        },
        ...prev,
      ]);
      setPage("downloads");
      void api
        .handleNxmUri(uri, taskId)
        .then(([imp, nextSnap]) => {
          setSnap(nextSnap);
          toast.success(`已自动下载并导入：${imp.mod_name}`);
        })
        .catch((err) => {
          toast.error(`nxm:// 下载失败：${String(err)}`);
        });
    });

    const unlistenEnter = listen("tauri://drag-enter", () => setDragHovering(true));
    const unlistenLeave = listen("tauri://drag-leave", () => setDragHovering(false));
    const unlistenDrop = listen<{ paths: string[] }>("tauri://drag-drop", (ev) => {
      setDragHovering(false);
      const paths = (ev.payload?.paths ?? []).filter(
        (p) => /\.(zip|7z|rar)$/i.test(p) || !p.includes(".")
      );
      if (paths.length > 0) {
        void handleImportPaths(paths);
      }
    });

    return () => {
      void unlistenProgress.then((f) => f());
      void unlistenNxm.then((f) => f());
      void unlistenEnter.then((f) => f());
      void unlistenLeave.then((f) => f());
      void unlistenDrop.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  const handleSelectMod = async (modId: string) => {
    setActiveModId(modId);
    await refreshActiveGroups(modId);
  };

  const handleToggleMod = async (modId: string, enabled: boolean) => {
    try {
      const next = await api.toggleMods([modId], enabled);
      setSnap(next);
    } catch (e) {
      toast.error(`切换失败：${String(e)}`);
    }
  };

  const handleBatchToggle = async (modIds: string[], enabled: boolean) => {
    try {
      const next = await api.toggleMods(modIds, enabled);
      setSnap(next);
      toast.success(`已${enabled ? "启用" : "禁用"}选中的 Mod`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleLockMods = async (modIds: string[]) => {
    try {
      const next = await api.lockMods(modIds);
      setSnap(next);
      toast.success(`已锁定 ${modIds.length} 个 Mod 为联动分组`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleUnlockMods = async (modIds: string[]) => {
    try {
      const next = await api.unlockMods(modIds);
      setSnap(next);
      toast.success("已解除选中 Mod 的锁定分组");
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleReorderMods = async (orderedIds: string[]) => {
    try {
      const next = await api.reorderMods(orderedIds);
      setSnap(next);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleSaveModMeta = async (payload: {
    id: string;
    name: string;
    author: string;
    link: string;
    category: string;
    description: string;
  }) => {
    const next = await api.updateModMeta(payload);
    setSnap(next);
    toast.success(`已保存「${payload.name}」元数据`);
  };

  const handleSaveModOptions = async (modId: string, groups: OptionGroup[]) => {
    setActiveGroups(groups);
    try {
      const next = await api.saveModOptions(modId, groups);
      setSnap(next);
    } catch (e) {
      toast.error(`保存选项失败：${String(e)}`);
    }
  };

  const handleDeleteMod = (mod: ModMeta) => {
    setConfirmState({
      title: `删除「${mod.name}」？`,
      description: "将永久移除本地 Mod 库中的该文件夹，不会影响游戏本体或其他 Mod。",
      confirmLabel: "确认删除",
      variant: "danger",
      onConfirm: async () => {
        try {
          const next = await api.deleteMod(mod.id);
          setSnap(next);
          if (activeModId === mod.id) setActiveModId(null);
          toast.success(`已删除「${mod.name}」`);
        } catch (e) {
          toast.error(String(e));
        }
      },
    });
  };

  const handleDeploy = async () => {
    if (!snap?.status.install_dir) {
      toast.warning("请先在「账号与设置」中配置 Helldivers 2 的 data 目录");
      setPage("settings");
      return;
    }
    setBusy(true);
    try {
      const [res, next] = await api.deployMods();
      setSnap(next);
      const modeZh =
        res.mode_used === "hardlink"
          ? "硬链接零写入"
          : res.mode_used === "copy"
            ? "物理复制"
            : "混合模式";
      toast.success(
        `已同步 ${res.total_files} 个 patch（${modeZh} · 跳过 ${res.kept_count} · 新增 ${res.linked_count + res.copied_count} · 升级 ${res.upgraded_count} · 耗时 ${res.elapsed_ms.toFixed(0)} ms）`
      );
    } catch (e) {
      toast.error(`部署失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handlePurge = () => {
    setConfirmState({
      title: "清除游戏目录中的全部 Mod？",
      description: "将清理游戏 data 目录内所有 *.patch_* 文件并恢复纯净状态，本地 Mod 库保留不受影响。",
      confirmLabel: "确认清除",
      variant: "danger",
      onConfirm: async () => {
        setBusy(true);
        try {
          const [res, next] = await api.purgeMods();
          setSnap(next);
          toast.success(`已清除 ${res.removed_count} 个 patch 文件（${res.elapsed_ms.toFixed(0)} ms）`);
        } catch (e) {
          toast.error(`清除失败：${String(e)}`);
        } finally {
          setBusy(false);
        }
      },
    });
  };

  const handleImportPaths = async (paths: string[]) => {
    setBusy(true);
    try {
      const [results, next] = await api.importLocalMods(paths);
      setSnap(next);
      if (results.length === 1) {
        toast.success(`已复制到本地 Mod 库：${results[0].mod_name}（${results[0].option_count} 个选项）`);
      } else {
        toast.success(`已成功导入 ${results.length} 个 Mod 到本地库`);
      }
    } catch (e) {
      toast.error(`导入失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleImportFiles = async () => {
    const selected = await openDialog({
      multiple: true,
      filters: [{ name: "Mod 压缩包", extensions: ["zip", "7z", "rar"] }],
    });
    if (!selected) return;
    const paths = Array.isArray(selected) ? selected : [selected];
    if (paths.length > 0) await handleImportPaths(paths);
  };

  const handleImportFolder = async () => {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string" && selected) {
      await handleImportPaths([selected]);
    }
  };

  const handleSelectGameDir = async () => {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string" && selected) {
      const next = await api.setInstallDir(selected);
      setSnap(next);
      toast.success(`游戏目录已更新为：${next.status.install_dir}`);
    }
  };

  const handleThemeChange = async (theme: "system" | "dark" | "light") => {
    if (snap) {
      applyVisualSettings(
        theme,
        snap.settings.window_material,
        snap.settings.surface_opacity,
        systemDark
      );
    }
    try {
      const next = await api.updateSettings({ theme });
      setSnap(next);
    } catch (e) {
      toast.error(`保存主题失败：${String(e)}`);
    }
  };

  const handleMaterialChange = async (
    windowMaterial: "mica" | "mica_alt" | "acrylic" | "solid"
  ) => {
    if (snap) {
      applyVisualSettings(
        snap.settings.theme,
        windowMaterial,
        snap.settings.surface_opacity,
        systemDark
      );
    }
    try {
      const next = await api.updateSettings({ windowMaterial });
      setSnap(next);
    } catch (e) {
      toast.error(`切换窗口材质失败：${String(e)}`);
    }
  };

  const handleOpacityChange = (surfaceOpacity: number) => {
    // Immediate 60/120fps visual update; debounce YAML disk persistence (260ms)
    if (snap) {
      applyVisualSettings(snap.settings.theme, snap.settings.window_material, surfaceOpacity, systemDark);
      setSnap({ ...snap, settings: { ...snap.settings, surface_opacity: surfaceOpacity } });
    }
    if (opacitySaveTimerRef.current !== null) {
      window.clearTimeout(opacitySaveTimerRef.current);
    }
    opacitySaveTimerRef.current = window.setTimeout(() => {
      opacitySaveTimerRef.current = null;
      void api
        .updateSettings({ surfaceOpacity })
        .then((next) => setSnap(next))
        .catch(() => {});
    }, 260);
  };

  const handleLibraryViewChange = async (libraryView: "list" | "grid") => {
    if (snap) {
      setSnap({ ...snap, settings: { ...snap.settings, library_view: libraryView } });
    }
    try {
      const next = await api.updateSettings({ libraryView });
      setSnap(next);
    } catch (e) {
      toast.error(`保存视图失败：${String(e)}`);
    }
  };

  const handleDeployModeChange = async (deployMode: "auto" | "hardlink" | "copy") => {
    const next = await api.updateSettings({ deployMode });
    setSnap(next);
  };

  const handleToggleFavorite = async (mod: RemoteMod) => {
    try {
      const [added, list] = await api.toggleFavorite(mod);
      setSnap((prev) => (prev ? { ...prev, favorites: list } : prev));
      toast.success(added ? `已收藏：${mod.name}` : `已取消收藏：${mod.name}`);
    } catch (e) {
      toast.error(`收藏操作失败：${String(e)}`);
    }
  };

  const handleMarketplaceDownload = async (mod: RemoteMod, file: RemoteFile) => {
    if (!snap) return;
    if (mod.source === "nexus") {
      if (!snap.auth.nexus.logged_in) {
        setAuthSite("nexus");
        toast.info("请先登录 Nexus Mods 账号");
        return;
      }
      if (!snap.auth.nexus.is_premium) {
        if (!snap.nxm_registered) {
          try {
            const updated = await api.registerNxm();
            setSnap(updated);
          } catch {
            // ignore
          }
        }
        // Uses tauri-plugin-opener ShellExecuteW directly — preserves `&file_id=...&nmm=1`!
        await api.openExternalUrl(
          `https://www.nexusmods.com/helldivers2/mods/${mod.remote_id}?tab=files&file_id=${file.file_id}&nmm=1`
        );
        toast.info(
          "已直达 Nexus 管理器授权页（&nmm=1）：点击「Slow Download」后将通过 nxm:// 回传本应用下载并入库！"
        );
        return;
      }
    } else if (!snap.auth.ayaka.logged_in) {
      setAuthSite("ayaka");
      toast.info("请先登录 AyakaMods 账号以开启应用内直接下载");
      return;
    }

    const taskId = `dl_${Date.now()}`;
    setTasks((prev) => [
      {
        id: taskId,
        title: `${mod.name} · ${file.name}`,
        source: mod.source === "nexus" ? "Nexus Mods" : "AyakaMods",
        current: 0,
        total: file.size_bytes,
        message: "正在连接服务器...",
        status: "running",
      },
      ...prev,
    ]);
    setPage("downloads");

    try {
      const [imp, nextSnap] = await api.startRemoteDownload({
        taskId,
        modItem: mod,
        file,
      });
      setSnap(nextSnap);
      toast.success(`下载并入库完成：${imp.mod_name}`);
    } catch (e) {
      toast.error(`下载失败：${String(e)}`);
    }
  };

  const handleLaunchGame = async () => {
    if (snap?.status.is_dirty) {
      setConfirmState({
        title: "存在未同步的 Mod 变更",
        description: "检测到你的 Mod 列表或选项已修改但尚未应用到游戏目录，是否先一键硬链接同步再启动游戏？",
        confirmLabel: "同步并启动游戏",
        variant: "accent",
        onConfirm: async () => {
          await handleDeploy();
          await api.launchGame();
        },
      });
      return;
    }
    await api.launchGame();
  };

  const handleCheckUpdate = async (silent = false) => {
    setCheckingUpdate(true);
    try {
      const res = await api.checkForUpdates();
      setUpdateInfo(res);
      if (res.has_update) {
        setUpdateModalOpen(true);
      } else if (!silent) {
        toast.success(`当前已是最新版本（v${res.current_version}）`);
      }
    } catch (e) {
      if (!silent) toast.error(`检查更新失败：${String(e)}`);
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleRefreshWar = async () => {
    setWarLoading(true);
    try {
      const text = await api.refreshWarStatus();
      setSnap((prev) => (prev ? { ...prev, war_text: text } : prev));
    } catch (e) {
      toast.error(`刷新战况失败：${String(e)}`);
    } finally {
      setWarLoading(false);
    }
  };

  const handleClearImageCache = async () => {
    try {
      const cs = await api.clearImageCache();
      setSnap((prev) => (prev ? { ...prev, cache_stats: cs } : prev));
      setMarketMemory((prev) => {
        const nextPages = Object.fromEntries(
          Object.entries(prev.pageCache).map(([k, entry]) => [
            k,
            {
              ...entry,
              data: {
                ...entry.data,
                items: entry.data.items.map((item) => ({
                  ...item,
                  cached_cover_path: null,
                })),
              },
            },
          ])
        );
        return { ...prev, covers: {}, fileCache: {}, pageCache: nextPages };
      });
      toast.success("已清空全部封面缓存");
    } catch (e) {
      toast.error(`清空缓存失败：${String(e)}`);
    }
  };

  const activeDownloads = tasks.filter((t) => t.status === "running").length;
  const isCurrentlyDark =
    snap?.settings.theme === "dark" ||
    ((snap?.settings.theme ?? "system") === "system" && systemDark);

  const navItems: Array<{
    id: NavPage;
    icon: typeof Layers;
    label: string;
    badge?: string;
  }> = [
    {
      id: "library",
      icon: Layers,
      label: "Mod 库",
      badge: snap ? `${snap.status.enabled_mod_count}/${snap.status.total_mod_count}` : undefined,
    },
    { id: "market", icon: Compass, label: "探索市场" },
    {
      id: "downloads",
      icon: Download,
      label: "下载任务",
      badge: activeDownloads > 0 ? String(activeDownloads) : undefined,
    },
    { id: "settings", icon: Settings, label: "账号与设置" },
  ];

  return (
    <MotionConfig reducedMotion="user">
      <div className="relative flex h-screen w-screen flex-col overflow-hidden">
        <Toaster position="bottom-right" richColors closeButton />

        <TitleBar
          subtitle={`v${appVersion}`}
          onOpenPalette={() => setPaletteOpen(true)}
          rightSlot={
            updateInfo?.has_update ? (
              <button
                type="button"
                onClick={() => setUpdateModalOpen(true)}
                onDoubleClick={(e) => e.stopPropagation()}
                className="mr-1 inline-flex h-6 items-center gap-1 rounded-full bg-[var(--accent-soft)] px-2.5 text-[11px] font-semibold text-[var(--accent)] ring-1 ring-inset ring-[var(--accent-border)] transition-colors hover:bg-[#f5c518] hover:text-[#111215] cursor-pointer"
              >
                <ArrowUpCircle className="h-3 w-3" />
                发现新版本 v{updateInfo.latest_version}
              </button>
            ) : undefined
          }
        />

        <div className="flex min-h-0 flex-1 overflow-hidden">
          {/* Left Translucent Obsidian/Alabaster Navigation Rail */}
          <aside className="flex h-full w-[212px] shrink-0 flex-col border-r border-[var(--border-hairline)] bg-[var(--surface-rail)] px-2.5 py-3">
            <nav className="space-y-1">
              {navItems.map((item) => {
                const Icon = item.icon;
                const active = page === item.id;
                return (
                  <button
                    key={item.id}
                    type="button"
                    onClick={() => setPage(item.id)}
                    className={cn(
                      "relative flex h-9 w-full items-center gap-2.5 rounded-lg px-3 text-[13px] transition-colors cursor-pointer",
                      active
                        ? "font-semibold text-[var(--text-primary)]"
                        : "text-[var(--text-secondary)] hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]"
                    )}
                  >
                    {active && (
                      <motion.span
                        layoutId="sidebar-active-pill"
                        transition={{ type: "spring", stiffness: 460, damping: 35 }}
                        className="absolute inset-0 rounded-lg bg-[var(--surface-selected)] ring-1 ring-inset ring-[var(--border-hairline)]"
                      />
                    )}
                    {active && (
                      <span className="relative z-10 h-3.5 w-[2.5px] -ml-1 rounded-full bg-[var(--accent)]" />
                    )}
                    <Icon
                      className={cn(
                        "relative z-10 h-4 w-4 shrink-0",
                        active && "text-[var(--accent)]"
                      )}
                    />
                    <span className="relative z-10 flex-1 text-left">{item.label}</span>
                    {item.badge && (
                      <span className="relative z-10 rounded-full bg-[var(--surface-subtle)] px-1.5 py-0.5 text-[10.5px] font-medium text-[var(--text-secondary)] tabular-nums">
                        {item.badge}
                      </span>
                    )}
                  </button>
                );
              })}
            </nav>

            <div className="flex-1" />

            <div className="space-y-1.5 border-t border-[var(--border-hairline)] pt-2.5">
              <button
                type="button"
                onClick={() => setWarOpen(true)}
                className="flex w-full items-center gap-2.5 rounded-lg px-2.5 py-2 text-left text-xs text-[var(--text-secondary)] transition-colors hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)] cursor-pointer"
              >
                <Globe className="h-4 w-4 shrink-0 text-[var(--accent)]" />
                <div className="min-w-0 flex-1">
                  <div className="font-medium text-[var(--text-primary)]">超级地球战况</div>
                  <div className="truncate text-[11px] text-[var(--text-muted)]">
                    {snap?.war_text.split("\n").filter(Boolean)[1] || "点击查看重要指令"}
                  </div>
                </div>
              </button>

              <div className="flex items-center gap-1.5 pt-0.5">
                <Button
                  variant="secondary"
                  className="flex-1"
                  onClick={() => void handleLaunchGame()}
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  启动游戏
                </Button>
                <Button
                  variant="secondary"
                  size="icon"
                  title="切换深色 / 浅色模式"
                  onClick={() => void handleThemeChange(isCurrentlyDark ? "light" : "dark")}
                >
                  {isCurrentlyDark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />}
                </Button>
              </div>
            </div>
          </aside>

          {/* Main Seamless Canvas */}
          <main className="flex min-w-0 flex-1 flex-col bg-[var(--surface-canvas)]">
            {!snap ? (
              <div className="flex flex-1 items-center justify-center text-xs text-[var(--text-muted)]">
                正在加载本地 Mod 库...
              </div>
            ) : page === "library" ? (
              <LibraryPage
                mods={snap.mods}
                status={snap.status}
                viewMode={snap.settings.library_view}
                activeModId={activeModId}
                activeGroups={activeGroups}
                busy={busy}
                onViewModeChange={(v) => void handleLibraryViewChange(v)}
                onSelectMod={(id) => void handleSelectMod(id)}
                onCloseDetail={() => setActiveModId(null)}
                onToggleMod={(id, en) => void handleToggleMod(id, en)}
                onBatchToggle={(ids, en) => void handleBatchToggle(ids, en)}
                onLockMods={(ids) => void handleLockMods(ids)}
                onUnlockMods={(ids) => void handleUnlockMods(ids)}
                onReorderMods={(ids) => void handleReorderMods(ids)}
                onSaveModMeta={handleSaveModMeta}
                onSaveModOptions={handleSaveModOptions}
                onDeleteMod={(m) => void handleDeleteMod(m)}
                onDeploy={() => void handleDeploy()}
                onPurge={() => void handlePurge()}
                onImportFiles={() => void handleImportFiles()}
                onImportFolder={() => void handleImportFolder()}
                onOpenDir={(p) => void api.openLocalDir(p).catch((e) => toast.error(String(e)))}
                onOpenLink={(u) => void api.openExternalUrl(u).catch((e) => toast.error(String(e)))}
                onOpenProfiles={() => setProfilesOpen(true)}
                onOpenBisect={() => setBisectOpen(true)}
              />
            ) : page === "market" ? (
              <MarketplacePage
                auth={snap.auth}
                localMods={snap.mods}
                favorites={snap.favorites}
                memory={marketMemory}
                onUpdateMemory={setMarketMemory}
                onToggleFavorite={(m) => void handleToggleFavorite(m)}
                onDownloadFile={(m, f) => void handleMarketplaceDownload(m, f)}
                onOpenAuth={(site) => setAuthSite(site)}
                onCacheUpdated={() => void loadSnapshot()}
              />
            ) : page === "downloads" ? (
              <DownloadsPage
                tasks={tasks}
                nxmRegistered={snap.nxm_registered}
                onClearCompleted={() =>
                  setTasks((prev) => prev.filter((t) => t.status === "running"))
                }
              />
            ) : (
              <SettingsPage
                auth={snap.auth}
                settings={snap.settings}
                installDir={snap.status.install_dir}
                baseDir={snap.status.base_dir}
                nxmRegistered={snap.nxm_registered}
                cacheStats={snap.cache_stats}
                onOpenAuth={(site) => setAuthSite(site)}
                onLogoutNexus={() =>
                  void api.logoutNexus().then((s) => {
                    setSnap(s);
                    setMarketMemory((prev) => ({ ...prev, fileCache: {} }));
                    toast.success("已退出 Nexus Mods 账号");
                  })
                }
                onLogoutAyaka={() =>
                  void api.logoutAyaka().then((s) => {
                    setSnap(s);
                    setMarketMemory((prev) => ({ ...prev, fileCache: {} }));
                    toast.success("已退出 AyakaMods 账号");
                  })
                }
                onRegisterNxm={() =>
                  void api
                    .registerNxm()
                    .then((s) => {
                      setSnap(s);
                      toast.success("已精确绑定 nxm:// 协议到当前 HD2MM");
                    })
                    .catch((e) => toast.error(String(e)))
                }
                onThemeChange={(t) => void handleThemeChange(t)}
                onMaterialChange={(m) => void handleMaterialChange(m)}
                onOpacityChange={(o) => void handleOpacityChange(o)}
                onDeployModeChange={(m) => void handleDeployModeChange(m)}
                onSelectGameDir={() => void handleSelectGameDir()}
                onOpenDataDir={() =>
                  void api.openLocalDir(snap.status.base_dir).catch((e) => toast.error(String(e)))
                }
                onClearCache={() => void handleClearImageCache()}
                onCopyMcpConfig={() =>
                  void api
                    .getMcpConfigSnippet()
                    .then((json) => navigator.clipboard.writeText(json))
                    .then(() =>
                      toast.success("已复制 MCP Server 配置 JSON，可直接粘贴到 Claude / Cursor / OMP")
                    )
                    .catch((e) => toast.error(`复制失败：${String(e)}`))
                }
                updateInfo={updateInfo}
                appVersion={appVersion}
                checkingUpdate={checkingUpdate}
                onCheckUpdate={() => void handleCheckUpdate(false)}
                onOpenUpdateModal={() => setUpdateModalOpen(true)}
              />
            )}
          </main>
        </div>

        {/* Full-Window Drag-Drop Import Overlay */}
        <AnimatePresence>
          {dragHovering && (
            <motion.div
              initial={{ opacity: 0 }}
              animate={{ opacity: 1 }}
              exit={{ opacity: 0 }}
              className="pointer-events-none fixed inset-0 z-50 flex items-center justify-center bg-black/40 backdrop-blur-sm"
            >
              <motion.div
                initial={{ scale: 0.94 }}
                animate={{ scale: 1 }}
                exit={{ scale: 0.96 }}
                className="flex flex-col items-center gap-3 rounded-2xl border-2 border-dashed border-[var(--accent)] bg-[var(--surface-elevated)]/95 px-12 py-9 shadow-2xl"
              >
                <div className="flex h-12 w-12 items-center justify-center rounded-2xl bg-[var(--accent-soft)] text-[var(--accent)]">
                  <FolderUp className="h-6 w-6" />
                </div>
                <div className="text-base font-semibold text-[var(--text-primary)]">
                  松开即可导入 Mod
                </div>
                <div className="text-xs text-[var(--text-secondary)]">
                  支持 .zip / .7z / .rar 压缩包或文件夹，将自动复制到本地 Mod 库
                </div>
              </motion.div>
            </motion.div>
          )}
        </AnimatePresence>

        <AuthSheet
          site={authSite}
          onClose={() => setAuthSite(null)}
          onSuccess={(nextSnap) => {
            setSnap(nextSnap);
            setMarketMemory((prev) => ({ ...prev, fileCache: {} }));
          }}
        />

        <CommandPalette
          open={paletteOpen}
          onClose={() => setPaletteOpen(false)}
          mods={snap?.mods ?? []}
          isDark={isCurrentlyDark}
          isDirty={snap?.status.is_dirty ?? false}
          onNavigate={setPage}
          onSelectMod={(id) => void handleSelectMod(id)}
          onToggleMod={(id, en) => void handleToggleMod(id, en)}
          onDeploy={() => void handleDeploy()}
          onLaunchGame={() => void handleLaunchGame()}
          onToggleTheme={() => void handleThemeChange(isCurrentlyDark ? "light" : "dark")}
          onClearCache={() => void handleClearImageCache()}
          extraCommands={[
            {
              id: "act:profiles",
              group: "快捷操作",
              title: "管理配装方案（Profiles）与导入/导出清单",
              subtitle: `当前已保存 ${snap?.profiles.length ?? 0} 套配装方案`,
              icon: <Bookmark className="h-4 w-4" />,
              onRun: () => setProfilesOpen(true),
            },
            {
              id: "act:bisect",
              group: "快捷操作",
              title: "启动二分法崩溃排查向导",
              subtitle: "折半部署硬链接，快速定位更新后致崩 Mod",
              icon: <Bug className="h-4 w-4" />,
              onRun: () => setBisectOpen(true),
            },
          ]}
        />

        <ProfilesModal
          open={profilesOpen}
          onOpenChange={setProfilesOpen}
          profiles={snap?.profiles ?? []}
          onSnapshot={applySnapshotAndRefresh}
          onDeployAfterSwitch={handleDeploy}
        />

        <CrashBisectModal
          open={bisectOpen}
          onOpenChange={setBisectOpen}
          mods={snap?.mods ?? []}
          installDir={snap?.status.install_dir ?? null}
          onSnapshot={applySnapshotAndRefresh}
        />

        {/* GitHub Releases Update Modal */}
        <Modal
          open={updateModalOpen && !!updateInfo}
          onOpenChange={setUpdateModalOpen}
          title={`发现新版本 v${updateInfo?.latest_version ?? ""}`}
          description={`当前版本 v${updateInfo?.current_version ?? appVersion}${updateInfo?.published_at ? ` · 发布于 ${updateInfo.published_at}` : ""}`}
        >
          <div className="space-y-4">
            <div className="max-h-60 overflow-y-auto whitespace-pre-wrap rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-4 text-xs leading-relaxed text-[var(--text-primary)]">
              {updateInfo?.notes || "本次发布包含稳定性与体验优化，详见 GitHub Release 页面。"}
            </div>
            <div className="flex justify-end gap-2">
              <Button variant="ghost" onClick={() => setUpdateModalOpen(false)}>
                稍后再说
              </Button>
              <Button
                variant="secondary"
                onClick={() =>
                  updateInfo &&
                  void api
                    .openExternalUrl(updateInfo.release_url)
                    .catch((e) => toast.error(String(e)))
                }
              >
                <ExternalLink className="h-3.5 w-3.5" />
                查看 Release 页
              </Button>
              {updateInfo?.download_url && (
                <Button
                  variant="accent"
                  onClick={() =>
                    void api
                      .openExternalUrl(updateInfo.download_url!)
                      .catch((e) => toast.error(String(e)))
                  }
                >
                  <Download className="h-3.5 w-3.5" />
                  下载 {updateInfo.asset_name ?? "新版安装包"}
                </Button>
              )}
            </div>
          </div>
        </Modal>

        {/* Unified Animated Radix Confirmation Dialog (Zero ugly window.confirm!) */}
        <Modal
          open={!!confirmState}
          onOpenChange={(open) => !open && setConfirmState(null)}
          title={confirmState?.title ?? ""}
          description={confirmState?.description}
          maxWidth="max-w-md"
        >
          <div className="flex justify-end gap-2 pt-2">
            <Button variant="ghost" onClick={() => setConfirmState(null)}>
              取消
            </Button>
            <Button
              variant={confirmState?.variant ?? "primary"}
              onClick={() => {
                const action = confirmState?.onConfirm;
                setConfirmState(null);
                if (action) void action();
              }}
            >
              {confirmState?.confirmLabel ?? "确定"}
            </Button>
          </div>
        </Modal>

        <Modal
          open={warOpen}
          onOpenChange={setWarOpen}
          title="超级地球战况简报"
          description="实时同步 api.helldivers2.dev 重要指令（Major Order）"
        >
          <div className="space-y-4">
            <div className="whitespace-pre-wrap rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-4 text-[13px] leading-relaxed text-[var(--text-primary)]">
              {snap?.war_text || "正在获取战况..."}
            </div>
            <div className="flex justify-end gap-2">
              <Button
                variant="secondary"
                disabled={warLoading}
                onClick={() => void handleRefreshWar()}
              >
                <RefreshCw className={cn("h-3.5 w-3.5", warLoading && "animate-spin")} />
                刷新战况
              </Button>
              <Button variant="primary" onClick={() => setWarOpen(false)}>
                关闭
              </Button>
            </div>
          </div>
        </Modal>
      </div>
    </MotionConfig>
  );
}
