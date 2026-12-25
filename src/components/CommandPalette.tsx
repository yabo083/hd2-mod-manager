import { useEffect, useMemo, useRef, useState } from "react";
import {
  Compass,
  Download,
  Layers,
  Moon,
  Play,
  RefreshCw,
  Search,
  Settings,
  Sparkles,
  Sun,
  Trash2,
} from "lucide-react";
import { AnimatePresence, motion } from "motion/react";
import type { ModMeta } from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes, toAssetUrl } from "@/lib/format";
import { Badge } from "@/components/ui/primitives";

export interface PaletteCommand {
  id: string;
  group: "快捷操作" | "页面导航" | "本地 Mod";
  title: string;
  subtitle?: string;
  badge?: string;
  thumb?: string | null;
  icon?: React.ReactNode;
  mod?: ModMeta;
  onRun: () => void;
  onAltRun?: () => void;
}

export function CommandPalette({
  open,
  onClose,
  mods,
  isDark,
  isDirty,
  onNavigate,
  onSelectMod,
  onToggleMod,
  onDeploy,
  onLaunchGame,
  onToggleTheme,
  onClearCache,
  extraCommands = [],
}: {
  open: boolean;
  onClose: () => void;
  mods: ModMeta[];
  isDark: boolean;
  isDirty: boolean;
  onNavigate: (page: "library" | "market" | "downloads" | "settings") => void;
  onSelectMod: (modId: string) => void;
  onToggleMod: (modId: string, enabled: boolean) => void;
  onDeploy: () => void;
  onLaunchGame: () => void;
  onToggleTheme: () => void;
  onClearCache: () => void;
  extraCommands?: PaletteCommand[];
}) {
  const [query, setQuery] = useState("");
  const [activeIndex, setActiveIndex] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);

  const prevFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open) return;
    prevFocusRef.current = document.activeElement as HTMLElement | null;
    setQuery("");
    setActiveIndex(0);
    const tid = window.setTimeout(() => inputRef.current?.focus(), 20);
    return () => {
      window.clearTimeout(tid);
      prevFocusRef.current?.focus?.();
    };
  }, [open]);

  const items = useMemo<PaletteCommand[]>(() => {
    const actions: PaletteCommand[] = [
      {
        id: "act:deploy",
        group: "快捷操作",
        title: isDirty ? "立即硬链接同步变更到游戏" : "同步 Mod 到游戏目录",
        subtitle: "同盘 0 写入增量 NTFS 硬链接",
        badge: isDirty ? "待同步" : undefined,
        icon: <RefreshCw className="h-4 w-4 text-[var(--accent)]" />,
        onRun: onDeploy,
      },
      {
        id: "act:launch",
        group: "快捷操作",
        title: "启动《绝地潜兵2》",
        subtitle: "通过 Steam 启动 Helldivers 2",
        icon: <Play className="h-4 w-4" />,
        onRun: onLaunchGame,
      },
      {
        id: "act:theme",
        group: "快捷操作",
        title: isDark ? "切换为浅色主题（暖象牙白）" : "切换为深色主题（曜石黑）",
        subtitle: "实时同步 Win11 Mica 材质",
        icon: isDark ? <Sun className="h-4 w-4" /> : <Moon className="h-4 w-4" />,
        onRun: onToggleTheme,
      },
      ...extraCommands,
      {
        id: "act:clear-cache",
        group: "快捷操作",
        title: "清空市场封面缩略图缓存",
        subtitle: "释放 cache/covers 占用空间",
        icon: <Trash2 className="h-4 w-4" />,
        onRun: onClearCache,
      },
      {
        id: "nav:library",
        group: "页面导航",
        title: "前往 Mod 库",
        icon: <Layers className="h-4 w-4" />,
        onRun: () => onNavigate("library"),
      },
      {
        id: "nav:market",
        group: "页面导航",
        title: "前往探索市场（N 网 / A 网 / 收藏夹）",
        icon: <Compass className="h-4 w-4" />,
        onRun: () => onNavigate("market"),
      },
      {
        id: "nav:downloads",
        group: "页面导航",
        title: "前往下载与入库任务",
        icon: <Download className="h-4 w-4" />,
        onRun: () => onNavigate("downloads"),
      },
      {
        id: "nav:settings",
        group: "页面导航",
        title: "前往账号授权与外观设置",
        icon: <Settings className="h-4 w-4" />,
        onRun: () => onNavigate("settings"),
      },
    ];

    const modItems: PaletteCommand[] = mods.map((m) => ({
      id: `mod:${m.id}`,
      group: "本地 Mod",
      title: m.name,
      subtitle: `${m.enabled ? "已启用" : "未启用"} · ${formatBytes(m.total_bytes)}${m.category ? ` · ${m.category}` : ""}`,
      badge: m.enabled ? "已启用" : undefined,
      thumb: toAssetUrl(m.preview_abs),
      mod: m,
      onRun: () => {
        onNavigate("library");
        onSelectMod(m.id);
      },
      onAltRun: () => {
        onToggleMod(m.id, !m.enabled);
      },
    }));

    const all = [...actions, ...modItems];
    const q = query.trim().toLowerCase();
    if (!q) return all.slice(0, 14);
    return all
      .filter((it) =>
        `${it.title} ${it.subtitle ?? ""} ${it.group}`.toLowerCase().includes(q)
      )
      .slice(0, 16);
  }, [
    mods,
    isDark,
    isDirty,
    query,
    extraCommands,
    onDeploy,
    onLaunchGame,
    onToggleTheme,
    onClearCache,
    onNavigate,
    onSelectMod,
    onToggleMod,
  ]);

  useEffect(() => {
    setActiveIndex(0);
  }, [query, open]);

  // The list shrinks as the query narrows; `activeIndex` can otherwise dangle past the end and
  // leave nothing highlighted even though Enter would still fire on a phantom index.
  const safeActiveIndex = items.length > 0 ? Math.min(activeIndex, items.length - 1) : 0;

  // Global keydown while palette is open so clicking scrollbar/headers never breaks keyboard nav
  useEffect(() => {
    if (!open) return;
    const onKey = (e: KeyboardEvent) => {
      if (e.isComposing) return;
      if (e.key === "Escape") {
        e.preventDefault();
        onClose();
        return;
      }
      if (e.key === "ArrowDown") {
        e.preventDefault();
        setActiveIndex((i) => (items.length ? (i + 1) % items.length : 0));
        return;
      }
      if (e.key === "ArrowUp") {
        e.preventDefault();
        setActiveIndex((i) => (items.length ? (i - 1 + items.length) % items.length : 0));
        return;
      }
      if (e.key === "Enter") {
        e.preventDefault();
        const target = items[safeActiveIndex];
        if (!target) return;
        if (e.shiftKey && target.onAltRun) {
          target.onAltRun();
        } else {
          target.onRun();
          onClose();
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [open, items, safeActiveIndex, onClose]);

  return (
    <AnimatePresence>
      {open && (
        <div className="fixed inset-0 z-50 flex items-start justify-center pt-[12vh]">
          <motion.div
            initial={{ opacity: 0 }}
            animate={{ opacity: 1 }}
            exit={{ opacity: 0 }}
            transition={{ duration: 0.14 }}
            onClick={onClose}
            className="fixed inset-0 bg-black/40 backdrop-blur-[4px]"
          />
          <motion.div
            initial={{ opacity: 0, scale: 0.96, y: -8 }}
            animate={{ opacity: 1, scale: 1, y: 0 }}
            exit={{ opacity: 0, scale: 0.97, y: -6 }}
            transition={{ type: "spring", stiffness: 460, damping: 34 }}
            role="dialog"
            aria-modal="true"
            aria-label="命令面板"
            className="relative z-10 flex w-[92vw] max-w-[580px] flex-col overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] shadow-2xl"
          >
            {/* Search input header */}
            <div className="flex h-12 items-center gap-3 border-b border-[var(--border-hairline)] px-4">
              <Search className="h-4 w-4 shrink-0 text-[var(--text-muted)]" />
              <input
                ref={inputRef}
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索 Mod、切换页面或执行快捷操作..."
                className="flex-1 bg-transparent text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none"
              />
              <kbd className="rounded border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-1.5 py-0.5 font-mono-code text-[10px] text-[var(--text-muted)]">
                ESC
              </kbd>
            </div>

            {/* Results */}
            <div className="max-h-[380px] overflow-y-auto p-2">
              {items.length === 0 ? (
                <div className="py-10 text-center text-xs text-[var(--text-muted)]">
                  未找到匹配的命令或 Mod
                </div>
              ) : (
                items.map((item, idx) => {
                  const selected = idx === safeActiveIndex;
                  const showGroup = idx === 0 || items[idx - 1].group !== item.group;
                  return (
                    <div key={item.id}>
                      {showGroup && (
                        <div className="px-2.5 pt-2 pb-1 text-[10.5px] font-medium text-[var(--text-muted)]">
                          {item.group}
                        </div>
                      )}
                      <button
                        type="button"
                        onMouseEnter={() => setActiveIndex(idx)}
                        onClick={() => {
                          item.onRun();
                          onClose();
                        }}
                        className={cn(
                          "flex w-full items-center gap-3 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer",
                          selected ? "bg-[var(--surface-selected)]" : "hover:bg-[var(--surface-subtle)]"
                        )}
                      >
                        {item.thumb ? (
                          <img
                            src={item.thumb}
                            alt=""
                            className="h-7 w-7 shrink-0 rounded-md object-cover border border-[var(--border-hairline)]"
                          />
                        ) : (
                          <div className="flex h-7 w-7 shrink-0 items-center justify-center rounded-md bg-[var(--surface-subtle)] text-[var(--text-secondary)]">
                            {item.icon ?? <Sparkles className="h-3.5 w-3.5" />}
                          </div>
                        )}
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-[13px] font-medium text-[var(--text-primary)]">
                            {item.title}
                          </div>
                          {item.subtitle && (
                            <div className="truncate text-[11px] text-[var(--text-secondary)]">
                              {item.subtitle}
                            </div>
                          )}
                        </div>
                        {item.badge && (
                          <Badge tone={item.mod ? "ok" : "accent"}>{item.badge}</Badge>
                        )}
                      </button>
                    </div>
                  );
                })
              )}
            </div>

            {/* Keyboard hints footer */}
            <div className="flex items-center justify-between border-t border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-4 py-2 text-[11px] text-[var(--text-muted)]">
              <span>↑↓ 选择 · Enter 打开/执行 · Shift+Enter 直接开关 Mod</span>
              <span className="font-mono-code">Ctrl + K</span>
            </div>
          </motion.div>
        </div>
      )}
    </AnimatePresence>
  );
}
