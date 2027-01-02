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
  FolderOpen,
  FolderPlus,
  FolderUp,
  Globe,
  Layers,
  Loader2,
  Moon,
  Play,
  RefreshCw,
  Search,
  Settings,
  ShieldCheck,
  Star,
  Sun,
} from "lucide-react";
import { AnimatePresence, MotionConfig, motion } from "motion/react";
import { Toaster, toast } from "sonner";
import {
  api,
  type DownloadProgressEvent,
  type DuplicateImportAction,
  type ImportConflictItem,
  type LibrarySnapshot,
  type LocalSourceErrorEvent,
  type LocalSourceSyncResult,
  type ModGroup,
  type ModMeta,
  type OptionGroup,
  type RemoteFile,
  type RemoteMod,
  type UpdateCheckResult,
  type UpdateProgressEvent,
} from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes, toAssetUrl } from "@/lib/format";
import { useTranslation } from "react-i18next";
import { setAppLanguage, type LanguageSetting } from "@/lib/i18n";
import { applyAccentTokens, DEFAULT_ACCENT_HEX, normalizeHexColor } from "@/lib/theme";
import { Button, Modal, Select } from "@/components/ui/primitives";
import { ContextMenuProvider, type ContextMenuItem } from "@/components/ContextMenu";
import { GlobalTooltipLayer } from "@/components/GlobalTooltip";
import { MarkdownView } from "@/components/MarkdownView";
import { TitleBar } from "@/components/TitleBar";
import { AuthSheet } from "@/components/AuthSheet";
import { CommandPalette } from "@/components/CommandPalette";
import { ProfilesModal } from "@/components/ProfilesModal";
import { CrashBisectModal } from "@/components/CrashBisectModal";
import { ExportModsModal } from "@/components/ExportModsModal";
import { ImportConflictModal } from "@/components/ImportConflictModal";
import { LocalSourceModal } from "@/components/LocalSourceModal";
import { HD2MM_GITHUB_URL, StarPromptModal } from "@/components/StarPromptModal";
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
  const { t } = useTranslation();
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
  const [exportModsTarget, setExportModsTarget] = useState<ModMeta[] | null>(null);
  const [localSourceMod, setLocalSourceMod] = useState<ModMeta | null>(null);
  const [starModalOpen, setStarModalOpen] = useState(false);
  const [pendingImport, setPendingImport] = useState<{
    paths: string[];
    conflicts: ImportConflictItem[];
  } | null>(null);
  const [updateInfo, setUpdateInfo] = useState<UpdateCheckResult | null>(null);
  const [updateModalOpen, setUpdateModalOpen] = useState(false);
  const [checkingUpdate, setCheckingUpdate] = useState(false);
  const [installingUpdate, setInstallingUpdate] = useState(false);
  const [updateProgress, setUpdateProgress] = useState<UpdateProgressEvent | null>(null);
  const [appVersion, setAppVersion] = useState("");
  const [systemDark, setSystemDark] = useState(() =>
    window.matchMedia("(prefers-color-scheme: dark)").matches
  );
  const opacitySaveTimerRef = useRef<number | null>(null);
  const accentSaveTimerRef = useRef<number | null>(null);
  const starPromptTimerRef = useRef<number | null>(null);
  const starAutoShownThisSessionRef = useRef(false);
  const activeOptReqRef = useRef(0);
  const taskActionLockRef = useRef<Set<string>>(new Set());
  // Highest `snapshot_seq` applied so far. Any snapshot minted earlier than this is stale
  // (e.g. a slow disk walk that lost a race with a mutation) and MUST be dropped.
  const lastSnapSeqRef = useRef(0);
  // Mirrors `activeModId` so async callbacks can read the current selection without
  // re-subscribing or closing over a stale value.
  const activeModIdRef = useRef<string | null>(null);
  activeModIdRef.current = activeModId;
  // Debounce timer for `onCacheUpdated` so cover hydration batches never storm get_snapshot.
  const cacheUpdatedTimerRef = useRef<number | null>(null);
  // Debounce timer for external disk watcher events so burst edits coalesce cleanly.
  const diskWatchTimerRef = useRef<number | null>(null);
  // Defer external disk refreshes that arrive while a deploy/import is busy.
  const pendingDiskRefreshRef = useRef(false);
  // Throttle timestamp for window-focus refresh checks.
  const lastFocusRefreshRef = useRef(0);
  // Latest external disk refresh handler (keeps mount-only listeners free of stale closures).
  const latestDiskRefreshRef = useRef<() => void>(() => {});
  // In-flight optimistic collapse overlays, per-group serialized IPC queues, and server states.
  const pendingCollapseRef = useRef<Map<string, { collapsed: boolean; reqId: number }>>(new Map());
  const serverCollapsedRef = useRef<Map<string, boolean>>(new Map());
  const collapseChainsRef = useRef<Map<string, Promise<void>>>(new Map());
  const collapseReqSeqRef = useRef(0);
  // Always points at the newest `drainPendingNxm` so the mount-only event listeners never
  // close over a stale snapshot. Assigned at the end of each render.
  const latestDrainNxmRef = useRef<() => void>(() => {});
  const [confirmState, setConfirmState] = useState<{
    title: string;
    description: string;
    confirmLabel: string;
    variant: "primary" | "accent" | "danger";
    onConfirm: () => Promise<void> | void;
  } | null>(null);

  const applyVisualSettings = useCallback(
    (
      theme: "system" | "dark" | "light",
      material: string,
      opacity: number,
      accentColor: string | undefined,
      sysDark: boolean
    ) => {
      const isDark = theme === "dark" || (theme === "system" && sysDark);
      document.documentElement.classList.toggle("dark", isDark);
      document.documentElement.setAttribute("data-material", material);
      const alpha = material === "solid" ? 1 : Math.max(0.55, Math.min(1, opacity / 100));
      document.documentElement.style.setProperty("--surface-alpha", alpha.toFixed(2));
      applyAccentTokens(accentColor ?? DEFAULT_ACCENT_HEX, isDark);
    },
    []
  );

  /** Single funnel for every snapshot update: drops stale/out-of-order responses. */
  const applyMonotonicSnapshot = useCallback((next: LibrarySnapshot): boolean => {
    if (next.snapshot_seq < lastSnapSeqRef.current) return false;
    lastSnapSeqRef.current = next.snapshot_seq;
    // Record server-confirmed collapse states and overlay any still-in-flight optimistic toggles.
    const nextServerCollapsed = new Map<string, boolean>();
    for (const g of next.groups) {
      nextServerCollapsed.set(g.id, g.collapsed);
    }
    serverCollapsedRef.current = nextServerCollapsed;
    const mergedGroups =
      pendingCollapseRef.current.size > 0
        ? next.groups.map((g) => {
            const pend = pendingCollapseRef.current.get(g.id);
            return pend ? { ...g, collapsed: pend.collapsed } : g;
          })
        : next.groups;

    setSnap((prev) => {
      const mergedNext = mergedGroups === next.groups ? next : { ...next, groups: mergedGroups };
      // Preserve in-flight debounced opacity / accent drags until their writes land.
      if (
        prev &&
        (opacitySaveTimerRef.current !== null || accentSaveTimerRef.current !== null)
      ) {
        return {
          ...mergedNext,
          settings: {
            ...mergedNext.settings,
            surface_opacity:
              opacitySaveTimerRef.current !== null
                ? prev.settings.surface_opacity
                : mergedNext.settings.surface_opacity,
            accent_color:
              accentSaveTimerRef.current !== null
                ? prev.settings.accent_color
                : mergedNext.settings.accent_color,
          },
        };
      }
      return mergedNext;
    });
    return true;
  }, []);

  const refreshActiveGroups = useCallback(async (modId: string) => {
    const seq = ++activeOptReqRef.current;
    try {
      const groups = await api.getModOptions(modId);
      if (seq === activeOptReqRef.current && activeModIdRef.current === modId) {
        setActiveGroups(groups);
      }
    } catch {
      if (seq === activeOptReqRef.current && activeModIdRef.current === modId) {
        setActiveGroups([]);
      }
    }
  }, []);

  const applySnapshotAndRefresh = useCallback(
    (next: LibrarySnapshot) => {
      applyMonotonicSnapshot(next);
      const currentModId = activeModIdRef.current;
      if (currentModId && next.mods.some((m) => m.id === currentModId)) {
        void refreshActiveGroups(currentModId);
      }
    },
    [applyMonotonicSnapshot, refreshActiveGroups]
  );

  const loadSnapshot = useCallback(async () => {
    const s = await api.getSnapshot();
    if (!applyMonotonicSnapshot(s)) return;
    setAppLanguage(s.settings.language ?? "system");
    setSystemDark(s.os_dark);
    applyVisualSettings(
      s.settings.theme,
      s.settings.window_material,
      s.settings.surface_opacity,
      s.settings.accent_color,
      s.os_dark
    );
    const currentModId = activeModIdRef.current;
    if (currentModId && s.mods.some((m) => m.id === currentModId)) {
      void refreshActiveGroups(currentModId);
    }
  }, [applyMonotonicSnapshot, applyVisualSettings, refreshActiveGroups]);

  const markTaskFailed = useCallback((taskId: string, message: string) => {
    setTasks((prev) =>
      prev.map((t) => (t.id === taskId ? { ...t, status: "error", message } : t))
    );
  }, []);

  const handleNxmUri = useCallback(
    (uri: string) => {
      const taskId = `nxm_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
      const nxmMatch = uri.match(/^nxm:\/\/[^/]+\/mods\/(\d+)\/files\/(\d+)/i);
      const partialKey = nxmMatch
        ? { source: "nexus", modId: nxmMatch[1], fileId: nxmMatch[2] }
        : undefined;
      setTasks((prev) => [
        {
          id: taskId,
          title: uri,
          source: "Nexus nxm://",
          current: 0,
          total: 0,
          message: "正在通过 nxm:// 解析并开始应用内下载...",
          status: "running",
          retryPayload: { kind: "nxm", uri },
          partialKey,
        },
        ...prev,
      ]);
      setPage("downloads");
      return api
        .handleNxmUri(uri, taskId)
        .then(([imp, nextSnap]) => {
          applyMonotonicSnapshot(nextSnap);
          toast.success(`已自动下载并导入：${imp.mod_name}`);
        })
        .catch((err) => {
          // Never leave the task stuck in "running": surface the failure on the task itself.
          const message = String(err);
          markTaskFailed(taskId, message);
          toast.error(`nxm:// 下载失败：${message}`);
        });
    },
    [applyMonotonicSnapshot, markTaskFailed]
  );

  /** Pull every queued `nxm://` URI out of the backend and start them all. */
  const drainPendingNxm = useCallback(async () => {
    try {
      const uris = await api.takePendingNxm();
      for (const uri of uris) {
        void handleNxmUri(uri);
      }
    } catch {
      // Transient IPC failure; the next `nxm-link-pending` wake-up will retry the drain.
    }
  }, [handleNxmUri]);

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

    // Cleanup the debounced cache-refresh + opacity + accent timers on unmount.
    return () => {
      if (cacheUpdatedTimerRef.current !== null) {
        window.clearTimeout(cacheUpdatedTimerRef.current);
        cacheUpdatedTimerRef.current = null;
      }
      if (opacitySaveTimerRef.current !== null) {
        window.clearTimeout(opacitySaveTimerRef.current);
        opacitySaveTimerRef.current = null;
      }
      if (accentSaveTimerRef.current !== null) {
        window.clearTimeout(accentSaveTimerRef.current);
        accentSaveTimerRef.current = null;
      }
      if (diskWatchTimerRef.current !== null) {
        window.clearTimeout(diskWatchTimerRef.current);
        diskWatchTimerRef.current = null;
      }
      if (starPromptTimerRef.current !== null) {
        window.clearTimeout(starPromptTimerRef.current);
        starPromptTimerRef.current = null;
      }
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  // Only listen to WebView2 `prefers-color-scheme` while theme === "system"; when theme is
  // explicitly "light" or "dark", `win.set_theme(...)` overrides WebView2's media query and
  // MUST NOT poison `systemDark` (authoritative OS preference comes from `snap.os_dark`).
  useEffect(() => {
    if (snap?.settings.theme !== "system") return;
    const mq = window.matchMedia("(prefers-color-scheme: dark)");
    const listener = (ev: MediaQueryListEvent) => {
      setSystemDark(ev.matches);
      applyVisualSettings(
        "system",
        snap.settings.window_material,
        snap.settings.surface_opacity,
        snap.settings.accent_color,
        ev.matches
      );
    };
    mq.addEventListener("change", listener);
    return () => mq.removeEventListener("change", listener);
  }, [
    snap?.settings.theme,
    snap?.settings.window_material,
    snap?.settings.surface_opacity,
    snap?.settings.accent_color,
    applyVisualSettings,
  ]);

  useEffect(() => {
    const unlistenProgress = listen<DownloadProgressEvent>("download-progress", (ev) => {
      const p = ev.payload;
      setTasks((prev) =>
        prev.map((t) => {
          if (t.id !== p.task_id) return t;
          const keepBytes = p.status === "error" && p.current === 0 && p.total === 0;
          return {
            ...t,
            current: keepBytes ? t.current : p.current,
            total: keepBytes ? t.total : p.total,
            message: p.message,
            status: p.status,
          };
        })
      );
    });

    const unlistenUpdate = listen<UpdateProgressEvent>("update-progress", (ev) => {
      setUpdateProgress(ev.payload);
    });

    // Lossless `nxm://` handshake: the backend queues every URI (CLI startup + single-instance
    // wake-up) and we drain the queue whenever it signals us. Nothing is emitted into the void.
    const unlistenNxmPending = listen("nxm-link-pending", () => {
      void latestDrainNxmRef.current();
    });

    const unlistenDiskChanged = listen("workspace-disk-changed", () => {
      if (diskWatchTimerRef.current !== null) {
        window.clearTimeout(diskWatchTimerRef.current);
      }
      diskWatchTimerRef.current = window.setTimeout(() => {
        diskWatchTimerRef.current = null;
        latestDiskRefreshRef.current();
      }, 120);
    });

    const unlistenFocusCheck = listen("workspace-focus-check", () => {
      const now = Date.now();
      if (now - lastFocusRefreshRef.current < 1500) return;
      lastFocusRefreshRef.current = now;
      latestDiskRefreshRef.current();
    });

    const unlistenAutoSynced = listen<LocalSourceSyncResult>("local-source-synced", (ev) => {
      const p = ev.payload;
      toast.success(
        t("localSource.toastAutoSynced", { name: p.mod_name, file: p.source_file })
      );
      latestDiskRefreshRef.current();
    });

    const unlistenAutoSyncErr = listen<LocalSourceErrorEvent>("local-source-error", (ev) => {
      const p = ev.payload;
      toast.error(
        t("localSource.toastAutoSyncError", { name: p.mod_name, error: p.error })
      );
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

    // Drain anything that was queued before the webview booted (e.g. `nxm://` CLI arg).
    void latestDrainNxmRef.current();

    return () => {
      void unlistenProgress.then((f) => f());
      void unlistenUpdate.then((f) => f());
      void unlistenNxmPending.then((f) => f());
      void unlistenDiskChanged.then((f) => f());
      void unlistenFocusCheck.then((f) => f());
      void unlistenAutoSynced.then((f) => f());
      void unlistenAutoSyncErr.then((f) => f());
      void unlistenEnter.then((f) => f());
      void unlistenLeave.then((f) => f());
      void unlistenDrop.then((f) => f());
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, []);

  /**
   * Change the inspected Mod. The ref is updated eagerly (not just in the render body) so that
   * `refreshActiveGroups`'s staleness guard compares against the new id even though React has
   * not re-rendered yet.
   */
  const selectMod = useCallback((modId: string | null) => {
    if (modId !== activeModIdRef.current) {
      setActiveGroups([]);
    }
    activeModIdRef.current = modId;
    setActiveModId(modId);
  }, []);

  // Drain any external disk refresh that was deferred while a deploy/import operation was busy.
  useEffect(() => {
    if (!busy && pendingDiskRefreshRef.current) {
      pendingDiskRefreshRef.current = false;
      void loadSnapshot().catch(() => {});
    }
  }, [busy, loadSnapshot]);

  const handleSelectMod = useCallback(
    async (modId: string) => {
      selectMod(modId);
      await refreshActiveGroups(modId);
    },
    [selectMod, refreshActiveGroups]
  );

  const handleToggleMod = useCallback(
    async (modId: string, enabled: boolean) => {
      try {
        const next = await api.toggleMods([modId], enabled);
        applyMonotonicSnapshot(next);
      } catch (e) {
        toast.error(`切换失败：${String(e)}`);
      }
    },
    [applyMonotonicSnapshot]
  );

  const handleBatchToggle = async (modIds: string[], enabled: boolean) => {
    try {
      const next = await api.toggleMods(modIds, enabled);
      applyMonotonicSnapshot(next);
      toast.success(`已${enabled ? "启用" : "禁用"}选中的 Mod`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleLockMods = async (modIds: string[]) => {
    try {
      const next = await api.lockMods(modIds);
      applyMonotonicSnapshot(next);
      toast.success(`已锁定 ${modIds.length} 个 Mod 为联动分组`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleUnlockMods = async (modIds: string[]) => {
    try {
      const next = await api.unlockMods(modIds);
      applyMonotonicSnapshot(next);
      toast.success("已解除选中 Mod 的锁定分组");
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleReorderMods = useCallback(
    async (orderedIds: string[]) => {
      try {
        const next = await api.reorderMods(orderedIds);
        applyMonotonicSnapshot(next);
      } catch (e) {
        toast.error(String(e));
      }
    },
    [applyMonotonicSnapshot]
  );

  const handleSaveModMeta = async (payload: {
    id: string;
    name: string;
    author: string;
    link: string;
    category: string;
    description: string;
  }) => {
    const next = await api.updateModMeta(payload);
    applyMonotonicSnapshot(next);
    toast.success(`已保存「${payload.name}」元数据`);
  };

  const handleSaveModOptions = async (modId: string, groups: OptionGroup[]) => {
    const prevGroups = activeGroups;
    const seq = ++activeOptReqRef.current;
    // Optimistic paint, but only if the inspector is still showing this Mod.
    if (activeModIdRef.current === modId) setActiveGroups(groups);
    try {
      const next = await api.saveModOptions(modId, groups);
      applyMonotonicSnapshot(next);
    } catch (e) {
      // Roll back the optimistic paint — unless a newer edit superseded it or the user
      // switched to another Mod in the meantime.
      if (activeModIdRef.current === modId && seq === activeOptReqRef.current) {
        setActiveGroups(prevGroups);
      }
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
          applyMonotonicSnapshot(next);
          if (activeModIdRef.current === mod.id) selectMod(null);
          toast.success(`已删除「${mod.name}」`);
        } catch (e) {
          toast.error(String(e));
        }
      },
    });
  };

  const handleBatchDeleteMods = (targets: ModMeta[]) => {
    if (targets.length === 0) return;
    if (targets.length === 1) {
      handleDeleteMod(targets[0]);
      return;
    }
    const previewNames = targets
      .slice(0, 4)
      .map((m) => `「${m.name}」`)
      .join("、");
    const extra = targets.length > 4 ? ` 等共 ${targets.length} 个 Mod` : "";
    setConfirmState({
      title: `批量删除 ${targets.length} 个 Mod？`,
      description: `将永久移除 ${previewNames}${extra} 的本地文件夹，不会影响游戏本体或其他 Mod。`,
      confirmLabel: `确认删除 (${targets.length})`,
      variant: "danger",
      onConfirm: async () => {
        try {
          const ids = targets.map((m) => m.id);
          const [deleted, next] = await api.batchDeleteMods(ids);
          applyMonotonicSnapshot(next);
          if (activeModIdRef.current && ids.includes(activeModIdRef.current)) {
            selectMod(null);
          }
          toast.success(`已批量删除 ${deleted} 个 Mod`);
        } catch (e) {
          toast.error(String(e));
          // Refresh snapshot in case a subset of mods succeeded before a later failure
          void loadSnapshot().catch(() => {});
        }
      },
    });
  };

  const handleCreateGroup = async (name: string, color: string) => {
    try {
      const [grp, next] = await api.createGroup(name, color);
      applyMonotonicSnapshot(next);
      toast.success(`已创建分组「${grp.name}」`);
    } catch (e) {
      toast.error(String(e));
      throw e;
    }
  };

  const handleUpdateGroup = async (params: {
    groupId: string;
    name?: string;
    color?: string;
    collapsed?: boolean;
  }) => {
    try {
      const [, next] = await api.updateGroup(params);
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(String(e));
      throw e;
    }
  };

  /**
   * Enqueue a single-group collapse persistence write on that group's sequential promise chain so
   * rapid double-clicks can never overlap or resolve out of commit order.
   */
  const enqueueGroupCollapse = useCallback(
    (groupId: string, collapsed: boolean, reqId: number): Promise<void> => {
      const prev = collapseChainsRef.current.get(groupId) ?? Promise.resolve();
      const next = prev
        .catch(() => {})
        .then(async () => {
          // If a newer toggle for this same group superseded us while queued, skip the stale write.
          const latest = pendingCollapseRef.current.get(groupId);
          if (latest && latest.reqId !== reqId) return;
          const newSeq = await api.setGroupCollapsed(groupId, collapsed);
          if (newSeq > lastSnapSeqRef.current) {
            lastSnapSeqRef.current = newSeq;
          }
          serverCollapsedRef.current.set(groupId, collapsed);
          const cur = pendingCollapseRef.current.get(groupId);
          if (cur?.reqId === reqId) {
            pendingCollapseRef.current.delete(groupId);
          }
        });
      collapseChainsRef.current.set(groupId, next);
      return next;
    },
    []
  );

  /** Zero-latency optimistic group collapse/expand persisted via serialized lightweight IPC. */
  const handleToggleGroupCollapsed = useCallback(
    (groupId: string, collapsed: boolean) => {
      const reqId = ++collapseReqSeqRef.current;
      pendingCollapseRef.current.set(groupId, { collapsed, reqId });
      setSnap((prev) =>
        prev
          ? {
              ...prev,
              groups: prev.groups.map((g) => (g.id === groupId ? { ...g, collapsed } : g)),
            }
          : prev
      );
      void enqueueGroupCollapse(groupId, collapsed, reqId).catch((e) => {
        const cur = pendingCollapseRef.current.get(groupId);
        if (cur?.reqId === reqId) {
          pendingCollapseRef.current.delete(groupId);
          const confirmed = serverCollapsedRef.current.get(groupId) ?? !collapsed;
          setSnap((prev) =>
            prev
              ? {
                  ...prev,
                  groups: prev.groups.map((g) =>
                    g.id === groupId ? { ...g, collapsed: confirmed } : g
                  ),
                }
              : prev
          );
        }
        toast.error(String(e));
      });
    },
    [enqueueGroupCollapse]
  );

  const handleToggleAllGroupsCollapsed = useCallback(
    (collapsed: boolean, groupIds: string[]) => {
      if (groupIds.length === 0) return;
      const reqIds = new Map<string, number>();
      for (const gid of groupIds) {
        const reqId = ++collapseReqSeqRef.current;
        reqIds.set(gid, reqId);
        pendingCollapseRef.current.set(gid, { collapsed, reqId });
      }
      const targetSet = new Set(groupIds);
      setSnap((prev) =>
        prev
          ? {
              ...prev,
              groups: prev.groups.map((g) =>
                targetSet.has(g.id) ? { ...g, collapsed } : g
              ),
            }
          : prev
      );
      void Promise.allSettled(
        groupIds.map((gid) => enqueueGroupCollapse(gid, collapsed, reqIds.get(gid)!))
      ).then((results) => {
        const failedIds: string[] = [];
        let firstError: unknown = null;
        results.forEach((res, idx) => {
          if (res.status === "rejected") {
            const gid = groupIds[idx];
            const expectedReqId = reqIds.get(gid);
            const cur = pendingCollapseRef.current.get(gid);
            if (firstError === null) firstError = res.reason;
            if (cur?.reqId === expectedReqId) {
              failedIds.push(gid);
            }
          }
        });
        if (failedIds.length > 0) {
          // Immediately restore failed groups to their last server-confirmed state before
          // clearing pending entries and scheduling an authoritative refresh.
          const failedSet = new Set(failedIds);
          setSnap((prev) =>
            prev
              ? {
                  ...prev,
                  groups: prev.groups.map((g) =>
                    failedSet.has(g.id)
                      ? { ...g, collapsed: serverCollapsedRef.current.get(g.id) ?? !collapsed }
                      : g
                  ),
                }
              : prev
          );
          for (const gid of failedIds) {
            const cur = pendingCollapseRef.current.get(gid);
            if (cur?.reqId === reqIds.get(gid)) {
              pendingCollapseRef.current.delete(gid);
            }
          }
          toast.error(String(firstError));
          void loadSnapshot().catch(() => {});
        }
      });
    },
    [enqueueGroupCollapse, loadSnapshot]
  );

  const handleDeleteGroup = (group: ModGroup) => {
    setConfirmState({
      title: `解散分组「${group.name}」？`,
      description: "仅移除此分组，组内所有 Mod 会完整保留并回到「默认 · 未分组」。",
      confirmLabel: "确认解散",
      variant: "primary",
      onConfirm: async () => {
        try {
          const next = await api.deleteGroup(group.id);
          applyMonotonicSnapshot(next);
          toast.success(`已解散分组「${group.name}」`);
        } catch (e) {
          toast.error(String(e));
        }
      },
    });
  };

  const handleReorderGroups = async (orderedIds: string[]) => {
    try {
      const next = await api.reorderGroups(orderedIds);
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleAssignModsToGroup = async (modIds: string[], groupId: string | null) => {
    try {
      const next = await api.assignModsToGroup(modIds, groupId);
      applyMonotonicSnapshot(next);
      const targetName = groupId
        ? next.groups.find((g) => g.id === groupId)?.name ?? "目标分组"
        : t("groups.defaultName");
      toast.success(`已将 ${modIds.length} 个 Mod 移入「${targetName}」`);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleAutoCategorize = async () => {
    try {
      const [moved, next] = await api.autoCategorizeUngrouped();
      applyMonotonicSnapshot(next);
      if (moved > 0) {
        toast.success(`已智能归类 ${moved} 个未分组 Mod`);
      } else {
        toast.info("当前没有可自动匹配的未分组 Mod");
      }
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleSyncOrderByGroups = async () => {
    try {
      const next = await api.syncLoadOrderByGroups();
      applyMonotonicSnapshot(next);
      toast.success("已按当前分组顺序同步 Mod 加载优先级");
    } catch (e) {
      toast.error(String(e));
    }
  };

  const scheduleStarPromptIfEligible = useCallback((nextSnap: LibrarySnapshot) => {
    if (starAutoShownThisSessionRef.current) return;
    if (nextSnap.status.enabled_mod_count === 0) return;
    const st = nextSnap.settings.star_prompt_status ?? "pending";
    const nowSec = Math.floor(Date.now() / 1000);
    const eligible =
      st === "pending" ||
      (st === "snoozed" && nowSec >= (nextSnap.settings.star_prompt_snooze_until ?? 0));
    if (!eligible) return;

    if (starPromptTimerRef.current !== null) {
      window.clearTimeout(starPromptTimerRef.current);
    }
    starPromptTimerRef.current = window.setTimeout(() => {
      starPromptTimerRef.current = null;
      if (starAutoShownThisSessionRef.current) return;
      // Never pop up if the user switched windows or another dialog/menu is active.
      if (!document.hasFocus() || document.visibilityState !== "visible") return;
      if (
        document.querySelector(
          '[role="dialog"], [role="alertdialog"], [role="menu"][data-state="open"]'
        )
      ) {
        return;
      }
      starAutoShownThisSessionRef.current = true;
      setStarModalOpen(true);
    }, 900);
  }, []);

  const handleStarPromptStar = async () => {
    try {
      await api.openExternalUrl(HD2MM_GITHUB_URL);
      const next = await api.updateSettings({
        starPromptStatus: "starred",
        starPromptSnoozeUntil: 0,
      });
      applyMonotonicSnapshot(next);
      starAutoShownThisSessionRef.current = true;
      setStarModalOpen(false);
      toast.success(t("starPrompt.thankYouToast"));
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleStarPromptSnooze = () => {
    setStarModalOpen(false);
    starAutoShownThisSessionRef.current = true;
    const snoozeUntil = Math.floor(Date.now() / 1000) + 7 * 86400;
    void api
      .updateSettings({
        starPromptStatus: "snoozed",
        starPromptSnoozeUntil: snoozeUntil,
      })
      .then((next) => applyMonotonicSnapshot(next))
      .catch((e) => {
        starAutoShownThisSessionRef.current = false;
        toast.error(String(e));
      });
  };

  const handleStarPromptDismiss = () => {
    setStarModalOpen(false);
    starAutoShownThisSessionRef.current = true;
    void api
      .updateSettings({
        starPromptStatus: "dismissed",
        starPromptSnoozeUntil: 0,
      })
      .then((next) => applyMonotonicSnapshot(next))
      .catch((e) => {
        starAutoShownThisSessionRef.current = false;
        toast.error(String(e));
      });
  };

  /**
   * Deploy the current Mod set. Returns `true` only when the sync actually landed on disk, so
   * callers (e.g. launch-game, profile quick-switch) can abort instead of launching a broken game.
   */
  const handleDeploy = async (opts?: { allowStarPrompt?: boolean }): Promise<boolean> => {
    if (!snap?.status.install_dir || snap.status.diff?.state === "unconfigured") {
      const missingDir =
        Boolean(snap?.status.install_dir) &&
        snap?.status.diff?.reasons?.includes("install_dir_missing");
      toast.warning(
        missingDir
          ? t("library.syncTooltipMissingDir")
          : "请先在「账号与设置」中配置 Helldivers 2 的 data 目录"
      );
      setPage("settings");
      return false;
    }
    setBusy(true);
    try {
      const [res, next] = await api.deployMods();
      applyMonotonicSnapshot(next);
      const modeZh =
        res.mode_used === "hardlink"
          ? "硬链接零写入"
          : res.mode_used === "copy"
            ? "物理复制"
            : "混合模式";
      toast.success(
        `已同步 ${res.total_files} 个 patch（${modeZh} · 跳过 ${res.kept_count} · 新增 ${res.linked_count + res.copied_count} · 升级 ${res.upgraded_count} · 耗时 ${res.elapsed_ms.toFixed(0)} ms）`
      );
      if (opts?.allowStarPrompt !== false) {
        scheduleStarPromptIfEligible(next);
      }
      return true;
    } catch (e) {
      toast.error(`部署失败：${String(e)}`);
      return false;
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
          applyMonotonicSnapshot(next);
          toast.success(`已清除 ${res.removed_count} 个 patch 文件（${res.elapsed_ms.toFixed(0)} ms）`);
        } catch (e) {
          toast.error(`清除失败：${String(e)}`);
        } finally {
          setBusy(false);
        }
      },
    });
  };

  const executeImportPaths = async (
    paths: string[],
    opts?: {
      conflictActions?: Record<string, DuplicateImportAction>;
      defaultAction?: DuplicateImportAction;
    }
  ) => {
    setBusy(true);
    try {
      const [results, next] = await api.importLocalMods(paths, opts);
      applySnapshotAndRefresh(next);
      const overwritten = results.filter((r) => r.updated_existing);
      const added = results.length - overwritten.length;
      if (results.length === 1) {
        if (results[0].updated_existing) {
          toast.success(
            t("importConflict.toastOverwrittenSingle", { name: results[0].mod_name })
          );
        } else {
          toast.success(
            `已复制到本地 Mod 库：${results[0].mod_name}（${results[0].option_count} 个选项）`
          );
        }
      } else if (overwritten.length > 0 && added === 0) {
        toast.success(
          t("importConflict.toastOverwrittenBatch", { count: overwritten.length })
        );
      } else if (overwritten.length > 0) {
        toast.success(
          t("importConflict.toastMixedBatch", {
            added,
            overwritten: overwritten.length,
          })
        );
      } else {
        toast.success(`已成功导入 ${results.length} 个 Mod 到本地库`);
      }
    } catch (e) {
      toast.error(`导入失败：${String(e)}`);
    } finally {
      setBusy(false);
    }
  };

  const handleImportPaths = async (paths: string[]) => {
    const policy = snap?.settings.duplicate_import_policy ?? "ask";
    if (policy === "overwrite" || policy === "keep_both") {
      await executeImportPaths(paths, { defaultAction: policy });
      return;
    }
    try {
      const conflicts = await api.checkImportConflicts(paths);
      if (conflicts.length > 0) {
        setPendingImport({ paths, conflicts });
        return;
      }
    } catch {
      // Pre-flight check is best-effort; proceed directly on transient failure
    }
    await executeImportPaths(paths, { defaultAction: "keep_both" });
  };

  const handleResolveImportConflicts = async (
    actions: Record<string, DuplicateImportAction>,
    rememberAsDefault: DuplicateImportAction | null
  ) => {
    const current = pendingImport;
    setPendingImport(null);
    if (!current) return;
    if (rememberAsDefault) {
      await handleDuplicatePolicyChange(rememberAsDefault);
    }
    // Always scope Overwrite strictly to conflicts reviewed in the modal; unreviewed items in
    // this batch (e.g. bundles or non-zip files that didn't trigger preflight) stay KeepBoth.
    await executeImportPaths(current.paths, {
      conflictActions: actions,
      defaultAction: "keep_both",
    });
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

  const handleReplaceModFromFile = async (mod: ModMeta) => {
    if (busy) return;
    const selected = await openDialog({
      multiple: false,
      filters: [{ name: "Mod Archive", extensions: ["zip", "7z", "rar"] }],
    });
    if (typeof selected !== "string" || !selected) return;
    setBusy(true);
    try {
      const [imp, next] = await api.replaceModFromPath(mod.id, selected);
      applySnapshotAndRefresh(next);
      toast.success(t("localSource.toastReplaced", { name: imp.mod_name }));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleReplaceModFromFolder = async (mod: ModMeta) => {
    if (busy) return;
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected !== "string" || !selected) return;
    setBusy(true);
    try {
      const [imp, next] = await api.replaceModFromPath(mod.id, selected);
      applySnapshotAndRefresh(next);
      toast.success(t("localSource.toastReplaced", { name: imp.mod_name }));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSaveLocalSource = async (params: {
    modId: string;
    path: string;
    pattern: string | null;
    autoSync: boolean;
    syncNow: boolean;
  }) => {
    if (busy) return;
    setBusy(true);
    try {
      const [synced, next] = await api.setModLocalSource(params);
      applySnapshotAndRefresh(next);
      const targetName = next.mods.find((m) => m.id === params.modId)?.name ?? params.modId;
      if (synced) {
        toast.success(
          t("localSource.toastSynced", { name: synced.mod_name, file: synced.source_file })
        );
      } else {
        toast.success(t("localSource.toastBound", { name: targetName }));
      }
    } catch (e) {
      toast.error(String(e));
      throw e;
    } finally {
      setBusy(false);
    }
  };

  const handleClearLocalSource = async (mod: ModMeta) => {
    if (busy) return;
    setBusy(true);
    try {
      const next = await api.clearModLocalSource(mod.id);
      applyMonotonicSnapshot(next);
      toast.success(t("localSource.toastCleared", { name: mod.name }));
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSyncLocalSource = async (mod: ModMeta) => {
    if (busy) return;
    setBusy(true);
    try {
      const [res, next] = await api.syncModLocalSource(mod.id);
      applySnapshotAndRefresh(next);
      toast.success(
        t("localSource.toastSynced", { name: res.mod_name, file: res.source_file })
      );
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSyncAllLocalSources = async () => {
    if (busy) return;
    setBusy(true);
    try {
      const [batch, next] = await api.syncAllLocalSources();
      applySnapshotAndRefresh(next);
      if (batch.failed.length === 0 && batch.synced.length > 0) {
        toast.success(t("localSource.toastBatchSynced", { count: batch.synced.length }));
      } else if (batch.failed.length > 0) {
        const detail = batch.failed.map((f) => `${f.mod_name}: ${f.error}`).join("; ");
        toast.warning(
          t("localSource.toastBatchPartial", {
            synced: batch.synced.length,
            failed: batch.failed.length,
            detail,
          })
        );
      }
    } catch (e) {
      toast.error(String(e));
    } finally {
      setBusy(false);
    }
  };

  const handleSelectGameDir = async () => {
    const selected = await openDialog({ directory: true, multiple: false });
    if (typeof selected === "string" && selected) {
      try {
        const next = await api.setInstallDir(selected);
        applyMonotonicSnapshot(next);
        toast.success(`游戏目录已更新为：${next.status.install_dir}`);
      } catch (e) {
        toast.error(`设置游戏目录失败：${String(e)}`);
      }
    }
  };

  const handleLanguageChange = async (language: LanguageSetting) => {
    setAppLanguage(language);
    setSnap((prev) =>
      prev ? { ...prev, settings: { ...prev.settings, language } } : prev
    );
    try {
      const next = await api.updateSettings({ language });
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleThemeChange = async (theme: "system" | "dark" | "light") => {
    const effectiveOsDark = snap?.os_dark ?? systemDark;
    if (snap) {
      if (theme === "system") setSystemDark(effectiveOsDark);
      applyVisualSettings(
        theme,
        snap.settings.window_material,
        snap.settings.surface_opacity,
        snap.settings.accent_color,
        effectiveOsDark
      );
    }
    try {
      const next = await api.updateSettings({ theme });
      applyMonotonicSnapshot(next);
      setSystemDark(next.os_dark);
      applyVisualSettings(
        next.settings.theme,
        next.settings.window_material,
        next.settings.surface_opacity,
        next.settings.accent_color,
        next.os_dark
      );
    } catch (e) {
      toast.error(`保存主题失败：${String(e)}`);
    }
  };

  const handleAccentColorChange = (rawHex: string) => {
    const accentColor = normalizeHexColor(rawHex);
    if (!accentColor) return;
    if (snap) {
      applyVisualSettings(
        snap.settings.theme,
        snap.settings.window_material,
        snap.settings.surface_opacity,
        accentColor,
        systemDark
      );
    } else {
      applyAccentTokens(accentColor, systemDark);
    }
    setSnap((prev) =>
      prev ? { ...prev, settings: { ...prev.settings, accent_color: accentColor } } : prev
    );
    if (accentSaveTimerRef.current !== null) {
      window.clearTimeout(accentSaveTimerRef.current);
    }
    accentSaveTimerRef.current = window.setTimeout(() => {
      accentSaveTimerRef.current = null;
      void api
        .updateSettings({ accentColor })
        .then((next) => applyMonotonicSnapshot(next))
        .catch((e) => toast.error(`保存主题色失败：${String(e)}`));
    }, 240);
  };

  const handleMaterialChange = async (
    windowMaterial: "mica" | "mica_alt" | "acrylic" | "solid"
  ) => {
    if (snap) {
      applyVisualSettings(
        snap.settings.theme,
        windowMaterial,
        snap.settings.surface_opacity,
        snap.settings.accent_color,
        systemDark
      );
    }
    try {
      const next = await api.updateSettings({ windowMaterial });
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(`切换窗口材质失败：${String(e)}`);
    }
  };

  const handleOpacityChange = (surfaceOpacity: number) => {
    // Immediate 60/120fps visual update; debounce YAML disk persistence (260ms).
    // Functional updater so rapid slider drags never clobber other settings fields.
    if (snap) {
      applyVisualSettings(
        snap.settings.theme,
        snap.settings.window_material,
        surfaceOpacity,
        snap.settings.accent_color,
        systemDark
      );
    }
    setSnap((prev) =>
      prev
        ? { ...prev, settings: { ...prev.settings, surface_opacity: surfaceOpacity } }
        : prev
    );
    if (opacitySaveTimerRef.current !== null) {
      window.clearTimeout(opacitySaveTimerRef.current);
    }
    opacitySaveTimerRef.current = window.setTimeout(() => {
      opacitySaveTimerRef.current = null;
      void api
        .updateSettings({ surfaceOpacity })
        .then((next) => applyMonotonicSnapshot(next))
        .catch((e) => toast.error(`保存不透明度失败：${String(e)}`));
    }, 260);
  };

  const handleLibraryViewChange = async (libraryView: "list" | "grid") => {
    setSnap((prev) =>
      prev ? { ...prev, settings: { ...prev.settings, library_view: libraryView } } : prev
    );
    try {
      const next = await api.updateSettings({ libraryView });
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(`保存视图失败：${String(e)}`);
    }
  };

  const handleDeployModeChange = async (deployMode: "auto" | "hardlink" | "copy") => {
    try {
      const next = await api.updateSettings({ deployMode });
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(`保存部署方式失败：${String(e)}`);
    }
  };

  const handleDuplicatePolicyChange = async (
    duplicateImportPolicy: "ask" | "overwrite" | "keep_both"
  ) => {
    try {
      const next = await api.updateSettings({ duplicateImportPolicy });
      applyMonotonicSnapshot(next);
    } catch (e) {
      toast.error(String(e));
    }
  };

  const handleGithubMirrorChange = async (githubMirror: string): Promise<boolean> => {
    try {
      const next = await api.updateSettings({ githubMirror });
      applyMonotonicSnapshot(next);
      toast.success(t("settings.mirrorSavedToast"));
      return true;
    } catch (e) {
      toast.error(String(e));
      return false;
    }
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
            applyMonotonicSnapshot(updated);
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

    const taskId = `dl_${Date.now()}_${Math.random().toString(36).slice(2, 6)}`;
    setTasks((prev) => [
      {
        id: taskId,
        title: `${mod.name} · ${file.name}`,
        source: mod.source === "nexus" ? "Nexus Mods" : "AyakaMods",
        current: 0,
        total: file.size_bytes,
        message: "正在连接服务器...",
        status: "running",
        retryPayload: { kind: "remote", modItem: mod, file },
        partialKey: { source: mod.source, modId: mod.remote_id, fileId: file.file_id },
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
      applyMonotonicSnapshot(nextSnap);
      toast.success(`下载并入库完成：${imp.mod_name}`);
    } catch (e) {
      // Never leave the task stuck in "running" — mark the failure on the task row itself.
      const message = String(e);
      markTaskFailed(taskId, message);
      toast.error(`下载失败：${message}`);
    }
  };

  const handleRetryDownloadTask = async (task: DownloadTaskItem) => {
    if (!task.retryPayload || task.status === "running" || taskActionLockRef.current.has(task.id)) {
      return;
    }
    taskActionLockRef.current.add(task.id);
    setTasks((prev) =>
      prev.map((item) =>
        item.id === task.id
          ? { ...item, status: "running", message: t("downloads.resuming") }
          : item
      )
    );
    try {
      const [imp, nextSnap] =
        task.retryPayload.kind === "remote"
          ? await api.startRemoteDownload({
              taskId: task.id,
              modItem: task.retryPayload.modItem,
              file: task.retryPayload.file,
            })
          : await api.handleNxmUri(task.retryPayload.uri, task.id);
      applyMonotonicSnapshot(nextSnap);
      toast.success(`下载并入库完成：${imp.mod_name}`);
    } catch (e) {
      const message = String(e);
      markTaskFailed(task.id, message);
      toast.error(`下载失败：${message}`);
    } finally {
      taskActionLockRef.current.delete(task.id);
    }
  };

  const handleDiscardDownloadTask = async (task: DownloadTaskItem) => {
    if (task.status === "running" || taskActionLockRef.current.has(task.id)) return;
    taskActionLockRef.current.add(task.id);
    try {
      if (task.partialKey) {
        await api.discardPartialDownload(task.partialKey);
      }
      setTasks((prev) => prev.filter((item) => item.id !== task.id));
      toast.success(t("downloads.discarded"));
    } catch (e) {
      toast.error(String(e));
    } finally {
      taskActionLockRef.current.delete(task.id);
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
          const ok = await handleDeploy({ allowStarPrompt: false });
          if (!ok) return;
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
        setUpdateProgress(null);
        setUpdateModalOpen(true);
      } else if (!silent) {
        toast.success(t("update.upToDateToast", { version: res.current_version }));
      }
    } catch (e) {
      if (!silent) toast.error(t("update.checkFailedToast", { error: String(e) }));
    } finally {
      setCheckingUpdate(false);
    }
  };

  const handleInstallUpdate = async () => {
    if (!updateInfo?.download_url || installingUpdate) return;
    setInstallingUpdate(true);
    setUpdateProgress({
      downloaded: 0,
      total: 0,
      stage: "downloading",
      message: t("update.connecting"),
    });
    try {
      await api.installUpdateAndRelaunch(updateInfo.download_url, updateInfo.sha256_url);
      toast.success(t("update.restartingToast"));
    } catch (e) {
      const msg = String(e);
      setUpdateProgress({
        downloaded: 0,
        total: 0,
        stage: "error",
        message: msg,
      });
      toast.error(t("update.failedToast", { error: msg }));
      setInstallingUpdate(false);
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
      // Keep the debounced cache-update refresh from firing on a cleared cache.
      if (cacheUpdatedTimerRef.current !== null) {
        window.clearTimeout(cacheUpdatedTimerRef.current);
        cacheUpdatedTimerRef.current = null;
      }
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

  // Keep the mount-only `nxm-link-pending` and FS-watcher listeners pointed at the newest closures.
  latestDrainNxmRef.current = () => {
    void drainPendingNxm();
  };
  latestDiskRefreshRef.current = () => {
    if (busy) {
      pendingDiskRefreshRef.current = true;
      return;
    }
    void loadSnapshot().catch(() => {});
  };

  /**
   * Cover hydration touches every card, so batch the resulting snapshot refreshes instead of
   * hammering `get_snapshot` once per cover.
   */
  const handleCacheUpdated = () => {
    if (cacheUpdatedTimerRef.current !== null) return;
    cacheUpdatedTimerRef.current = window.setTimeout(() => {
      cacheUpdatedTimerRef.current = null;
      void loadSnapshot().catch((e) => toast.error(`刷新本地库失败：${String(e)}`));
    }, 1500);
  };

  const navItems: Array<{
    id: NavPage;
    icon: typeof Layers;
    label: string;
    badge?: string;
  }> = [
    {
      id: "library",
      icon: Layers,
      label: t("nav.library"),
      badge: snap ? `${snap.status.enabled_mod_count}/${snap.status.total_mod_count}` : undefined,
    },
    { id: "market", icon: Compass, label: t("nav.market") },
    {
      id: "downloads",
      icon: Download,
      label: t("nav.downloads"),
      badge: activeDownloads > 0 ? String(activeDownloads) : undefined,
    },
    { id: "settings", icon: Settings, label: t("nav.settings") },
  ];

  const activeModPreviewUrl =
    activeModId && snap
      ? toAssetUrl(snap.mods.find((m) => m.id === activeModId)?.preview_abs ?? null)
      : null;

  const buildGlobalContextItems = (): ContextMenuItem[] => [
    {
      id: "global:deploy",
      slot: "primary",
      label: snap?.status.is_dirty ? t("ctx.deployDirty") : t("ctx.deployClean"),
      icon: <RefreshCw className="h-3.5 w-3.5" />,
      disabled: busy || !snap,
      onSelect: () => void handleDeploy(),
    },
    {
      id: "global:import-files",
      slot: "primary",
      label: t("ctx.importArchives"),
      icon: <FolderPlus className="h-3.5 w-3.5" />,
      disabled: busy,
      onSelect: () => void handleImportFiles(),
    },
    {
      id: "global:import-folder",
      slot: "primary",
      label: t("ctx.importFolder"),
      icon: <FolderUp className="h-3.5 w-3.5" />,
      disabled: busy,
      onSelect: () => void handleImportFolder(),
    },
    {
      id: "global:palette",
      slot: "secondary",
      label: t("ctx.palette"),
      shortcut: "Ctrl+K",
      icon: <Search className="h-3.5 w-3.5" />,
      onSelect: () => setPaletteOpen(true),
    },
    {
      id: "global:profiles",
      slot: "secondary",
      label: t("ctx.profiles"),
      icon: <Bookmark className="h-3.5 w-3.5" />,
      onSelect: () => setProfilesOpen(true),
    },
    {
      id: "global:bisect",
      slot: "secondary",
      label: t("ctx.bisect"),
      icon: <Bug className="h-3.5 w-3.5" />,
      onSelect: () => setBisectOpen(true),
    },
    {
      id: "global:theme",
      slot: "navigation",
      label: isCurrentlyDark ? t("ctx.switchToLight") : t("ctx.switchToDark"),
      icon: isCurrentlyDark ? <Sun className="h-3.5 w-3.5" /> : <Moon className="h-3.5 w-3.5" />,
      onSelect: () => void handleThemeChange(isCurrentlyDark ? "light" : "dark"),
    },
    {
      id: "global:refresh",
      slot: "navigation",
      label: t("ctx.refreshLibrary"),
      icon: <RefreshCw className="h-3.5 w-3.5" />,
      onSelect: () =>
        void loadSnapshot()
          .then(() => toast.success(t("ctx.refreshLibrary")))
          .catch((e) => toast.error(String(e))),
    },
    ...(snap
      ? [
          {
            id: "global:open-base",
            slot: "navigation" as const,
            label: t("ctx.openBaseDir"),
            icon: <FolderOpen className="h-3.5 w-3.5" />,
            onSelect: () =>
              void api.openLocalDir(snap.status.base_dir).catch((e) => toast.error(String(e))),
          },
        ]
      : []),
  ];

  return (
    <MotionConfig reducedMotion="user">
      <ContextMenuProvider getDefaultItems={buildGlobalContextItems}>
      <GlobalTooltipLayer />
      <div className="relative flex h-screen w-screen flex-col overflow-hidden">
        {/* Full-Window Atmospheric Ambient Backdrop (spanned seamlessly behind TitleBar, Rail, Canvas & Inspector) */}
        <div
          aria-hidden="true"
          className="pointer-events-none fixed inset-0 z-0 overflow-hidden"
        >
          <div
            className="absolute inset-0 transition-opacity duration-500"
            style={{
              background: isCurrentlyDark
                ? "radial-gradient(ellipse 68% 52% at 84% -8%, rgb(var(--accent-rgb) / 0.10), transparent 72%)"
                : "radial-gradient(ellipse 68% 52% at 84% -8%, rgb(var(--accent-rgb) / 0.07), transparent 72%)",
            }}
          />
          <AnimatePresence>
            {activeModPreviewUrl && (
              <motion.img
                key={activeModPreviewUrl}
                src={activeModPreviewUrl}
                alt=""
                initial={{ opacity: 0 }}
                animate={{ opacity: isCurrentlyDark ? 0.11 : 0.06 }}
                exit={{ opacity: 0 }}
                transition={{ duration: 0.55, ease: "easeOut" }}
                className="ambient-cover-mask absolute -inset-[12%] h-[124%] w-[124%] object-cover blur-[100px] saturate-[1.35]"
              />
            )}
          </AnimatePresence>
        </div>

        <Toaster
          position="bottom-right"
          closeButton
          gap={10}
          offset={16}
          theme={isCurrentlyDark ? "dark" : "light"}
          toastOptions={{
            classNames: {
              toast: "hd2-toast",
              title: "hd2-toast-title",
              description: "hd2-toast-desc",
              actionButton: "hd2-toast-action",
              cancelButton: "hd2-toast-cancel",
              closeButton: "hd2-toast-close",
              icon: "hd2-toast-icon",
            },
          }}
        />

        <div className="relative z-10 flex min-h-0 flex-1 flex-col overflow-hidden">
        <TitleBar
          subtitle={appVersion ? `v${appVersion}` : undefined}
          onOpenPalette={() => setPaletteOpen(true)}
          rightSlot={
            <div className="mr-1 flex items-center gap-1">
              {updateInfo?.has_update && (
                <button
                  type="button"
                  onClick={() => setUpdateModalOpen(true)}
                  onDoubleClick={(e) => e.stopPropagation()}
                  className="inline-flex h-6 items-center gap-1 rounded-full bg-[var(--accent-soft)] px-2.5 text-[11px] font-semibold text-[var(--accent)] ring-1 ring-inset ring-[var(--accent-border)] transition-colors hover:bg-[var(--accent-solid)] hover:text-[var(--accent-fg)] cursor-pointer"
                >
                  <ArrowUpCircle className="h-3 w-3" />
                  {t("update.badge", { version: updateInfo.latest_version })}
                </button>
              )}
              <button
                type="button"
                onClick={() => setStarModalOpen(true)}
                onDoubleClick={(e) => e.stopPropagation()}
                title={t("starPrompt.triggerTitle")}
                aria-label={t("starPrompt.triggerTitle")}
                className="flex h-7 w-7 items-center justify-center rounded-md text-[var(--text-secondary)] transition-colors hover:bg-[var(--accent-soft)] hover:text-[var(--accent)] cursor-pointer"
              >
                <Star className="h-3.5 w-3.5" />
              </button>
            </div>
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
                  <div className="font-medium text-[var(--text-primary)]">{t("sidebar.warTitle")}</div>
                  <div className="truncate text-[11px] text-[var(--text-muted)]">
                    {snap?.war_text.split("\n").filter(Boolean)[1] || t("sidebar.warFallback")}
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
                  {t("sidebar.launchGame")}
                </Button>
                <Button
                  variant="secondary"
                  size="icon"
                  title={t("sidebar.toggleTheme")}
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
                {t("loading.library")}
              </div>
            ) : page === "library" ? (
              <LibraryPage
                mods={snap.mods}
                groups={snap.groups}
                status={snap.status}
                viewMode={snap.settings.library_view}
                activeModId={activeModId}
                activeGroups={activeGroups}
                busy={busy}
                onViewModeChange={(v) => void handleLibraryViewChange(v)}
                onSelectMod={handleSelectMod}
                onCloseDetail={() => selectMod(null)}
                onToggleMod={handleToggleMod}
                onBatchToggle={(ids, en) => void handleBatchToggle(ids, en)}
                onLockMods={(ids) => void handleLockMods(ids)}
                onUnlockMods={(ids) => void handleUnlockMods(ids)}
                onReorderMods={handleReorderMods}
                onSaveModMeta={handleSaveModMeta}
                onSaveModOptions={handleSaveModOptions}
                onDeleteMod={(m) => void handleDeleteMod(m)}
                onBatchDeleteMods={(targets) => handleBatchDeleteMods(targets)}
                onCreateGroup={handleCreateGroup}
                onUpdateGroup={handleUpdateGroup}
                onToggleGroupCollapsed={handleToggleGroupCollapsed}
                onToggleAllGroupsCollapsed={handleToggleAllGroupsCollapsed}
                onDeleteGroup={handleDeleteGroup}
                onReorderGroups={(ids) => void handleReorderGroups(ids)}
                onAssignModsToGroup={(ids, gid) => void handleAssignModsToGroup(ids, gid)}
                onAutoCategorize={() => void handleAutoCategorize()}
                onSyncOrderByGroups={() => void handleSyncOrderByGroups()}
                onDeploy={() => void handleDeploy()}
                onPurge={() => void handlePurge()}
                onImportFiles={() => void handleImportFiles()}
                onImportFolder={() => void handleImportFolder()}
                onExportMods={(targets) => setExportModsTarget(targets)}
                onOpenDir={(p) => void api.openLocalDir(p).catch((e) => toast.error(String(e)))}
                onOpenLink={(u) => void api.openExternalUrl(u).catch((e) => toast.error(String(e)))}
                onOpenProfiles={() => setProfilesOpen(true)}
                onOpenBisect={() => setBisectOpen(true)}
                onReplaceModFromFile={(m) => void handleReplaceModFromFile(m)}
                onReplaceModFromFolder={(m) => void handleReplaceModFromFolder(m)}
                onOpenLocalSource={(m) => setLocalSourceMod(m)}
                onSyncLocalSource={(m) => void handleSyncLocalSource(m)}
                onClearLocalSource={(m) => void handleClearLocalSource(m)}
                onSyncAllLocalSources={() => void handleSyncAllLocalSources()}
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
                onCacheUpdated={handleCacheUpdated}
              />
            ) : page === "downloads" ? (
              <DownloadsPage
                tasks={tasks}
                nxmRegistered={snap.nxm_registered}
                onClearCompleted={() =>
                  setTasks((prev) => prev.filter((t) => t.status === "running"))
                }
                onRetryTask={(task) => void handleRetryDownloadTask(task)}
                onDiscardTask={(task) => void handleDiscardDownloadTask(task)}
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
                  void api
                    .logoutNexus()
                    .then((s) => {
                      applyMonotonicSnapshot(s);
                      setMarketMemory((prev) => ({ ...prev, fileCache: {} }));
                      toast.success("已退出 Nexus Mods 账号");
                    })
                    .catch((e) => toast.error(String(e)))
                }
                onLogoutAyaka={() =>
                  void api
                    .logoutAyaka()
                    .then((s) => {
                      applyMonotonicSnapshot(s);
                      setMarketMemory((prev) => ({ ...prev, fileCache: {} }));
                      toast.success("已退出 AyakaMods 账号");
                    })
                    .catch((e) => toast.error(String(e)))
                }
                onRegisterNxm={() =>
                  void api
                    .registerNxm()
                    .then((s) => {
                      applyMonotonicSnapshot(s);
                      toast.success("已精确绑定 nxm:// 协议到当前 HD2MM");
                    })
                    .catch((e) => toast.error(String(e)))
                }
                onLanguageChange={(l) => void handleLanguageChange(l)}
                onThemeChange={(t) => void handleThemeChange(t)}
                onAccentColorChange={handleAccentColorChange}
                onMaterialChange={(m) => void handleMaterialChange(m)}
                onOpacityChange={(o) => void handleOpacityChange(o)}
                onDeployModeChange={(m) => void handleDeployModeChange(m)}
                onDuplicatePolicyChange={(p) => void handleDuplicatePolicyChange(p)}
                onGithubMirrorChange={handleGithubMirrorChange}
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
                onOpenStarPrompt={() => setStarModalOpen(true)}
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
                  {t("drop.title")}
                </div>
                <div className="text-xs text-[var(--text-secondary)]">
                  {t("drop.desc")}
                </div>
              </motion.div>
            </motion.div>
          )}
        </AnimatePresence>

        <AuthSheet
          site={authSite}
          onClose={() => setAuthSite(null)}
          onSuccess={(nextSnap) => {
            applyMonotonicSnapshot(nextSnap);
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
          localMods={snap?.mods ?? []}
          onSnapshot={applySnapshotAndRefresh}
          onDeployAfterSwitch={() => handleDeploy({ allowStarPrompt: false })}
          onBatchToggle={(ids, en) => void handleBatchToggle(ids, en)}
          onLockMods={(ids) => void handleLockMods(ids)}
          onUnlockMods={(ids) => void handleUnlockMods(ids)}
          onExportMods={(targets) => setExportModsTarget(targets)}
          onBatchDeleteMods={(targets) => handleBatchDeleteMods(targets)}
        />

        <CrashBisectModal
          open={bisectOpen}
          onOpenChange={setBisectOpen}
          mods={snap?.mods ?? []}
          installDir={snap?.status.install_dir ?? null}
          onSnapshot={applySnapshotAndRefresh}
        />

        {/* GitHub Releases In-App Self-Update Modal */}
        <Modal
          open={updateModalOpen && !!updateInfo}
          onOpenChange={(open) => {
            if (!open && installingUpdate) return;
            if (!open) setUpdateProgress(null);
            setUpdateModalOpen(open);
          }}
          title={t("update.modalTitle", { version: updateInfo?.latest_version ?? "" })}
          description={t("update.modalDesc", {
            current: updateInfo?.current_version ?? appVersion,
            published: updateInfo?.published_at
              ? t("update.publishedSuffix", { date: updateInfo.published_at })
              : "",
          })}
        >
          <div className="space-y-4">
            <div className="max-h-60 overflow-y-auto overscroll-contain rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-4">
              <MarkdownView
                content={updateInfo?.notes || t("update.defaultNotes")}
                onOpenUrl={(url) =>
                  void api.openExternalUrl(url).catch((e) => toast.error(String(e)))
                }
              />
            </div>

            {updateProgress ? (
              <div className="space-y-2 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] p-3.5">
                <div className="flex items-center justify-between gap-2 text-xs">
                  <span className="truncate font-medium text-[var(--text-primary)]">
                    {updateProgress.message}
                  </span>
                  {updateProgress.stage === "downloading" && updateProgress.downloaded > 0 && (
                    <span className="shrink-0 font-mono-code text-[11px] text-[var(--text-secondary)] tabular-nums">
                      {updateProgress.total > 0
                        ? `${formatBytes(updateProgress.downloaded)} / ${formatBytes(updateProgress.total)}`
                        : formatBytes(updateProgress.downloaded)}
                    </span>
                  )}
                </div>
                <div className="h-1.5 w-full overflow-hidden rounded-full bg-[var(--surface-subtle)]">
                  {updateProgress.stage === "downloading" && updateProgress.total === 0 ? (
                    <div className="h-full w-1/3 animate-pulse rounded-full bg-[var(--accent-solid)]" />
                  ) : (
                    <div
                      className={cn(
                        "h-full rounded-full transition-all duration-200",
                        updateProgress.stage === "error"
                          ? "bg-rose-500"
                          : updateProgress.stage === "restarting"
                            ? "bg-emerald-500"
                            : "bg-[var(--accent-solid)]"
                      )}
                      style={{
                        width: `${
                          updateProgress.stage === "error"
                            ? 100
                            : updateProgress.stage === "verifying" ||
                                updateProgress.stage === "installing" ||
                                updateProgress.stage === "restarting"
                              ? 100
                              : updateProgress.total > 0
                                ? Math.min(
                                    100,
                                    Math.round(
                                      (updateProgress.downloaded / updateProgress.total) * 100
                                    )
                                  )
                                : 0
                        }%`,
                      }}
                    />
                  )}
                </div>
              </div>
            ) : (
              <div className="space-y-2.5">
                <div className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-3.5 py-2">
                  <span className="text-xs font-medium text-[var(--text-secondary)]">
                    {t("update.mirrorLabel")}
                  </span>
                  {(() => {
                    const currentMirror = snap?.settings.github_mirror || "auto";
                    const builtinValues = [
                      "auto",
                      "gh-proxy.com",
                      "ghfast.top",
                      "ghproxy.net",
                      "github.akams.cn",
                      "direct",
                    ];
                    const isCustom = !builtinValues.includes(currentMirror);
                    const opts = [
                      { value: "auto", label: t("settings.mirrorAuto") },
                      { value: "gh-proxy.com", label: t("settings.mirrorGhProxy") },
                      { value: "ghfast.top", label: t("settings.mirrorGhFast") },
                      { value: "ghproxy.net", label: t("settings.mirrorGhProxyNet") },
                      { value: "github.akams.cn", label: t("settings.mirrorAkams") },
                      { value: "direct", label: t("settings.mirrorDirect") },
                      ...(isCustom
                        ? [{ value: currentMirror, label: currentMirror.replace(/^https:\/\//, "") }]
                        : []),
                    ];
                    return (
                      <Select
                        value={currentMirror}
                        onValueChange={(v) => void handleGithubMirrorChange(v)}
                        options={opts}
                        className="w-56"
                      />
                    );
                  })()}
                </div>
                <div className="flex items-center gap-2 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] px-3.5 py-2.5 text-[11.5px] text-[var(--text-secondary)]">
                  <ShieldCheck className="h-4 w-4 shrink-0 text-emerald-500" />
                  <span>{t("update.integrityHint")}</span>
                </div>
              </div>
            )}

            <div className="flex justify-end gap-2">
              <Button
                variant="ghost"
                disabled={installingUpdate}
                onClick={() => {
                  setUpdateProgress(null);
                  setUpdateModalOpen(false);
                }}
              >
                {t("update.later")}
              </Button>
              <Button
                variant="secondary"
                disabled={installingUpdate}
                onClick={() =>
                  updateInfo &&
                  void api
                    .openExternalUrl(updateInfo.release_url)
                    .catch((e) => toast.error(String(e)))
                }
              >
                <ExternalLink className="h-3.5 w-3.5" />
                {t("update.viewRelease")}
              </Button>
              {updateInfo?.download_url && (
                <Button
                  variant="accent"
                  disabled={installingUpdate}
                  onClick={() => void handleInstallUpdate()}
                >
                  {installingUpdate ? (
                    <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  ) : (
                    <Download className="h-3.5 w-3.5" />
                  )}
                  {installingUpdate ? t("update.updating") : t("update.applyAndRestart")}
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
              {t("common.cancel")}
            </Button>
            <Button
              variant={confirmState?.variant ?? "primary"}
              onClick={() => {
                const action = confirmState?.onConfirm;
                setConfirmState(null);
                if (action) void action();
              }}
            >
              {confirmState?.confirmLabel ?? t("common.confirm")}
            </Button>
          </div>
        </Modal>

        <ExportModsModal
          mods={exportModsTarget}
          onClose={() => setExportModsTarget(null)}
        />

        <LocalSourceModal
          mod={localSourceMod}
          busy={busy}
          onClose={() => setLocalSourceMod(null)}
          onSave={handleSaveLocalSource}
        />

        <StarPromptModal
          open={starModalOpen}
          canDismiss={
            (snap?.settings.star_prompt_status ?? "pending") !== "starred" &&
            (snap?.settings.star_prompt_status ?? "pending") !== "dismissed"
          }
          onClose={() => setStarModalOpen(false)}
          onStar={() => void handleStarPromptStar()}
          onSnooze={handleStarPromptSnooze}
          onDismiss={handleStarPromptDismiss}
        />

        <ImportConflictModal
          open={!!pendingImport}
          conflicts={pendingImport?.conflicts ?? []}
          onCancel={() => setPendingImport(null)}
          onResolve={(actions, remember) =>
            void handleResolveImportConflicts(actions, remember)
          }
        />

        <Modal
          open={warOpen}
          onOpenChange={setWarOpen}
          title={t("war.modalTitle")}
          description={t("war.modalDesc")}
        >
          <div className="space-y-4">
            <div className="whitespace-pre-wrap rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-4 text-[13px] leading-relaxed text-[var(--text-primary)] select-text">
              {snap?.war_text || t("war.loading")}
            </div>
            <div className="flex justify-end gap-2">
              <Button
                variant="secondary"
                disabled={warLoading}
                onClick={() => void handleRefreshWar()}
              >
                <RefreshCw className={cn("h-3.5 w-3.5", warLoading && "animate-spin")} />
                {t("war.refresh")}
              </Button>
              <Button variant="primary" onClick={() => setWarOpen(false)}>
                {t("common.close")}
              </Button>
            </div>
          </div>
        </Modal>
        </div>
      </div>
      </ContextMenuProvider>
    </MotionConfig>
  );
}
