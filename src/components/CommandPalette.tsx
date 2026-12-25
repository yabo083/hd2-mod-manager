import { useEffect, useMemo, useRef, useState } from "react";
import * as Dialog from "@radix-ui/react-dialog";
import { Command } from "cmdk";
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
import type { ModMeta } from "@/lib/api";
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

const GROUP_ORDER: readonly PaletteCommand["group"][] = ["快捷操作", "页面导航", "本地 Mod"];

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
  const [search, setSearch] = useState("");
  const inputRef = useRef<HTMLInputElement>(null);
  const prevFocusRef = useRef<HTMLElement | null>(null);

  useEffect(() => {
    if (!open) {
      // Reset while closed so the next Dialog mount starts cleanly with empty search
      setSearch("");
    }
  }, [open]);

  const allCommands = useMemo<PaletteCommand[]>(() => {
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

    return [...actions, ...modItems];
  }, [
    mods,
    isDark,
    isDirty,
    extraCommands,
    onDeploy,
    onLaunchGame,
    onToggleTheme,
    onClearCache,
    onNavigate,
    onSelectMod,
    onToggleMod,
  ]);

  const commandById = useMemo(() => {
    const map = new Map<string, PaletteCommand>();
    for (const cmd of allCommands) {
      map.set(cmd.id, cmd);
    }
    return map;
  }, [allCommands]);

  const groupedCommands = useMemo(() => {
    const hasQuery = search.trim().length > 0;
    return GROUP_ORDER.map((group) => {
      const list = allCommands.filter((c) => c.group === group);
      return {
        group,
        items: group === "本地 Mod" && !hasQuery ? list.slice(0, 8) : list,
      };
    }).filter((g) => g.items.length > 0);
  }, [allCommands, search]);

  return (
    <Dialog.Root
      open={open}
      onOpenChange={(nextOpen) => {
        if (!nextOpen) onClose();
      }}
    >
      <Dialog.Portal>
        <Dialog.Overlay className="fixed inset-0 z-50 bg-black/40 backdrop-blur-[4px]" />
        <Dialog.Content
          aria-label="命令面板"
          onOpenAutoFocus={(e) => {
            prevFocusRef.current = document.activeElement as HTMLElement | null;
            e.preventDefault();
            inputRef.current?.focus();
          }}
          onCloseAutoFocus={(e) => {
            e.preventDefault();
            prevFocusRef.current?.focus?.();
          }}
          className="fixed left-1/2 top-[12vh] z-50 w-[92vw] max-w-[580px] -translate-x-1/2 overflow-hidden rounded-2xl border border-[var(--border-strong)] bg-[var(--surface-elevated)] shadow-2xl outline-none"
        >
          <Dialog.Title className="sr-only">命令面板</Dialog.Title>
          <Dialog.Description className="sr-only">
            搜索本地 Mod、切换页面或执行快捷操作
          </Dialog.Description>

          <Command
            loop
            label="命令面板"
            onKeyDown={(e) => {
              if (e.nativeEvent.isComposing) return;
              if (e.key === "Enter" && e.shiftKey) {
                const activeVal = e.currentTarget
                  .querySelector('[cmdk-item][aria-selected="true"]')
                  ?.getAttribute("data-value");
                const target = activeVal ? commandById.get(activeVal) : undefined;
                if (target?.onAltRun) {
                  e.preventDefault();
                  target.onAltRun();
                }
              }
            }}
            className="flex flex-col"
          >
            {/* Search input header */}
            <div className="flex h-12 items-center gap-3 border-b border-[var(--border-hairline)] px-4">
              <Search className="h-4 w-4 shrink-0 text-[var(--text-muted)]" />
              <Command.Input
                ref={inputRef}
                value={search}
                onValueChange={setSearch}
                placeholder="搜索 Mod、切换页面或执行快捷操作..."
                className="flex-1 bg-transparent text-[13.5px] text-[var(--text-primary)] placeholder:text-[var(--text-muted)] focus:outline-none"
              />
              <kbd className="rounded border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-1.5 py-0.5 font-mono-code text-[10px] text-[var(--text-muted)]">
                ESC
              </kbd>
            </div>

            {/* Results powered by cmdk fuzzy scoring & keyboard navigation */}
            <Command.List className="max-h-[380px] overflow-y-auto p-2">
              <Command.Empty className="py-10 text-center text-xs text-[var(--text-muted)]">
                未找到匹配的命令或 Mod
              </Command.Empty>

              {groupedCommands.map(({ group, items }) => (
                <Command.Group
                  key={group}
                  heading={group}
                  className="[&_[cmdk-group-heading]]:px-2.5 [&_[cmdk-group-heading]]:pt-2 [&_[cmdk-group-heading]]:pb-1 [&_[cmdk-group-heading]]:text-[10.5px] [&_[cmdk-group-heading]]:font-medium [&_[cmdk-group-heading]]:text-[var(--text-muted)]"
                >
                  {items.map((item) => (
                    <Command.Item
                      key={item.id}
                      value={item.id}
                      keywords={[item.title, item.subtitle ?? "", item.group]}
                      onSelect={() => {
                        item.onRun();
                        onClose();
                      }}
                      className="flex w-full items-center gap-3 rounded-xl px-2.5 py-2 text-left transition-colors cursor-pointer data-[selected=true]:bg-[var(--surface-selected)]"
                    >
                      {item.thumb ? (
                        <img
                          src={item.thumb}
                          alt=""
                          loading="lazy"
                          className="h-7 w-7 shrink-0 rounded-md border border-[var(--border-hairline)] object-cover"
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
                    </Command.Item>
                  ))}
                </Command.Group>
              ))}
            </Command.List>

            {/* Keyboard hints footer */}
            <div className="flex items-center justify-between border-t border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-4 py-2 text-[11px] text-[var(--text-muted)]">
              <span>↑↓ 选择 · Enter 打开/执行 · Shift+Enter 直接开关 Mod</span>
              <span className="font-mono-code">Ctrl + K</span>
            </div>
          </Command>
        </Dialog.Content>
      </Dialog.Portal>
    </Dialog.Root>
  );
}
