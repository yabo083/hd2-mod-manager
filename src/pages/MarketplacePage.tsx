import { useEffect, useMemo, useRef, useState } from "react";
import {
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Clock,
  Compass,
  Download,
  ExternalLink,
  Heart,
  Loader2,
  RefreshCw,
  Search,
  UserCheck,
  UserX,
} from "lucide-react";
import { toast } from "sonner";
import {
  api,
  type AuthBundle,
  type ModMeta,
  type RemoteFile,
  type RemoteMod,
  type SearchPage,
} from "@/lib/api";
import { cn } from "@/lib/cn";
import { formatBytes, toAssetUrl } from "@/lib/format";
import { EmptyState, PageShell } from "@/components/layout/PageShell";
import {
  Badge,
  Button,
  Checkbox,
  Input,
  Modal,
  SegmentedControl,
  Select,
} from "@/components/ui/primitives";

export type MarketSourceTab = "nexus" | "ayaka" | "favorites";

export interface MarketMemoryState {
  source: MarketSourceTab;
  query: string;
  category: string;
  sort: string;
  page: number;
  includeAdult: boolean;
  recentSearches: string[];
  result: SearchPage | null;
  covers: Record<string, string>;
}

export const MARKET_STORAGE_KEY = "hd2mm_market_prefs_v1";

export function loadInitialMarketMemory(): MarketMemoryState {
  const base: MarketMemoryState = {
    source: "nexus",
    query: "",
    category: "__ALL__",
    sort: "updated",
    page: 1,
    includeAdult: false,
    recentSearches: [],
    result: null,
    covers: {},
  };
  try {
    const raw = localStorage.getItem(MARKET_STORAGE_KEY);
    if (!raw) return base;
    const saved = JSON.parse(raw);
    return {
      ...base,
      source:
        saved.source === "ayaka" || saved.source === "favorites" ? saved.source : "nexus",
      query: typeof saved.query === "string" ? saved.query : "",
      category: typeof saved.category === "string" ? saved.category : "__ALL__",
      sort: typeof saved.sort === "string" ? saved.sort : "updated",
      page: typeof saved.page === "number" && saved.page >= 1 ? saved.page : 1,
      includeAdult: Boolean(saved.includeAdult),
      recentSearches: Array.isArray(saved.recentSearches)
        ? saved.recentSearches.filter((x: unknown) => typeof x === "string").slice(0, 6)
        : [],
    };
  } catch {
    return base;
  }
}

const NEXUS_CATEGORIES = [
  { value: "__ALL__", label: "全部分类" },
  { value: "Armour", label: "护甲" },
  { value: "Weapons", label: "武器" },
  { value: "Audio", label: "音效" },
  { value: "Visuals", label: "视觉" },
  { value: "User Interface", label: "界面" },
  { value: "Gameplay", label: "玩法" },
  { value: "Animations", label: "动作" },
  { value: "Miscellaneous", label: "杂项" },
] as const;

const AYAKA_CATEGORIES = [
  { value: "__ALL__", label: "全部分类" },
  { value: "Armour", label: "护甲 / 外观" },
  { value: "Weapons", label: "武器" },
  { value: "Audio", label: "音效 / 语音" },
  { value: "User Interface", label: "界面 / HUD" },
  { value: "Gameplay", label: "脚本 / 插件" },
] as const;

export function MarketplacePage({
  auth,
  localMods,
  favorites,
  memory,
  onUpdateMemory,
  onToggleFavorite,
  onDownloadFile,
  onOpenAuth,
  onCacheUpdated,
}: {
  auth: AuthBundle;
  localMods: ModMeta[];
  favorites: RemoteMod[];
  memory: MarketMemoryState;
  onUpdateMemory: (updater: (prev: MarketMemoryState) => MarketMemoryState) => void;
  onToggleFavorite: (mod: RemoteMod) => void;
  onDownloadFile: (mod: RemoteMod, file: RemoteFile) => void;
  onOpenAuth: (site: "nexus" | "ayaka") => void;
  onCacheUpdated: () => void;
}) {
  const [loading, setLoading] = useState(false);
  const [detailMod, setDetailMod] = useState<RemoteMod | null>(null);
  const [detailFiles, setDetailFiles] = useState<RemoteFile[]>([]);
  const [loadingFiles, setLoadingFiles] = useState(false);

  const reqSeqRef = useRef(0);
  const lastFetchedSigRef = useRef<string>("");

  // Persist user browsing preferences to localStorage automatically
  useEffect(() => {
    try {
      localStorage.setItem(
        MARKET_STORAGE_KEY,
        JSON.stringify({
          source: memory.source,
          query: memory.query,
          category: memory.category,
          sort: memory.sort,
          page: memory.page,
          includeAdult: memory.includeAdult,
          recentSearches: memory.recentSearches,
        })
      );
    } catch {
      // ignore
    }
  }, [
    memory.source,
    memory.query,
    memory.category,
    memory.sort,
    memory.page,
    memory.includeAdult,
    memory.recentSearches,
  ]);

  const installedUrls = useMemo(() => {
    const set = new Set<string>();
    for (const m of localMods) {
      if (m.link.trim()) {
        set.add(m.link.trim().replace(/\/+$/, "").toLowerCase());
      }
    }
    return set;
  }, [localMods]);

  const favoriteKeys = useMemo(
    () => new Set(favorites.map((f) => `${f.source}:${f.remote_id}`)),
    [favorites]
  );

  const fetchRemotePage = async (opts: {
    source: "nexus" | "ayaka";
    query: string;
    category: string;
    sort: string;
    page: number;
    includeAdult: boolean;
  }) => {
    const seq = ++reqSeqRef.current;
    const sig = JSON.stringify(opts);
    lastFetchedSigRef.current = sig;
    setLoading(true);
    try {
      const res = await api.searchMarketplace(opts);
      if (seq !== reqSeqRef.current) return;

      const initialCovers: Record<string, string> = {};
      const missingUrls: string[] = [];
      for (const item of res.items) {
        if (item.cached_cover_path) {
          const url = toAssetUrl(item.cached_cover_path);
          if (url) initialCovers[item.picture_url] = url;
        } else if (item.picture_url) {
          missingUrls.push(item.picture_url);
        }
      }

      onUpdateMemory((prev) => ({
        ...prev,
        result: res,
        covers:
          Object.keys(initialCovers).length > 0
            ? { ...prev.covers, ...initialCovers }
            : prev.covers,
      }));

      if (missingUrls.length > 0) {
        const queue = [...missingUrls];
        const workers = Array.from({ length: 4 }, async () => {
          while (queue.length > 0) {
            if (seq !== reqSeqRef.current) return;
            const url = queue.shift()!;
            try {
              const localPath = await api.cacheCoverImage(url);
              const assetUrl = toAssetUrl(localPath);
              if (assetUrl && seq === reqSeqRef.current) {
                onUpdateMemory((prev) => ({
                  ...prev,
                  covers: { ...prev.covers, [url]: assetUrl },
                }));
              }
            } catch {
              // skip broken remote cover
            }
          }
        });
        void Promise.all(workers).then(() => {
          if (seq === reqSeqRef.current) onCacheUpdated();
        });
      }
    } catch (e) {
      if (seq === reqSeqRef.current) {
        toast.error(`加载市场列表失败：${String(e)}`);
      }
    } finally {
      if (seq === reqSeqRef.current) setLoading(false);
    }
  };

  // Auto-load only if query params actually changed or no result cached in memory yet!
  useEffect(() => {
    if (memory.source === "favorites") return;
    const opts = {
      source: memory.source,
      query: memory.query,
      category: memory.category,
      sort: memory.sort,
      page: memory.page,
      includeAdult: memory.includeAdult,
    };
    const sig = JSON.stringify(opts);
    if (memory.result && memory.result.source === memory.source && lastFetchedSigRef.current === sig) {
      return;
    }
    // If we already have memory.result matching current source on tab re-entry, keep it without jarring flash!
    if (
      memory.result &&
      memory.result.source === memory.source &&
      memory.result.page === memory.page &&
      lastFetchedSigRef.current === ""
    ) {
      lastFetchedSigRef.current = sig;
      return;
    }
    void fetchRemotePage(opts);
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [memory.source, memory.category, memory.sort, memory.page, memory.includeAdult]);

  // Cache covers for favorites tab as well
  useEffect(() => {
    if (memory.source !== "favorites") return;
    const missing = favorites
      .map((f) => f.picture_url)
      .filter((u) => u && !memory.covers[u]);
    if (missing.length === 0) return;
    void Promise.all(
      missing.slice(0, 12).map(async (url) => {
        try {
          const p = await api.cacheCoverImage(url);
          const asset = toAssetUrl(p);
          if (asset) {
            onUpdateMemory((prev) => ({
              ...prev,
              covers: { ...prev.covers, [url]: asset },
            }));
          }
        } catch {
          // ignore
        }
      })
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [memory.source, favorites]);

  const triggerSearch = (explicitQuery?: string) => {
    const q = (explicitQuery ?? memory.query).trim();
    const nextHistory = q
      ? [q, ...memory.recentSearches.filter((x) => x !== q)].slice(0, 6)
      : memory.recentSearches;
    onUpdateMemory((prev) => ({
      ...prev,
      query: q,
      page: 1,
      recentSearches: nextHistory,
    }));
    if (memory.source !== "favorites") {
      void fetchRemotePage({
        source: memory.source,
        query: q,
        category: memory.category,
        sort: memory.sort,
        page: 1,
        includeAdult: memory.includeAdult,
      });
    }
  };

  const openDetail = async (mod: RemoteMod) => {
    setDetailMod(mod);
    setDetailFiles([]);
    setLoadingFiles(true);
    try {
      const files = await api.getRemoteFiles(mod);
      setDetailFiles(files);
    } catch (e) {
      toast.error(`获取可下载文件失败：${String(e)}`);
    } finally {
      setLoadingFiles(false);
    }
  };

  const visibleItems = useMemo(() => {
    if (memory.source === "favorites") {
      const kw = memory.query.trim().toLowerCase();
      if (!kw) return favorites;
      return favorites.filter((m) =>
        `${m.name} ${m.author} ${m.summary}`.toLowerCase().includes(kw)
      );
    }
    return memory.result?.items ?? [];
  }, [memory.source, memory.query, memory.result, favorites]);

  const activeSiteForAuth: "nexus" | "ayaka" =
    memory.source === "ayaka" ? "ayaka" : "nexus";
  const isLoggedIn =
    activeSiteForAuth === "nexus"
      ? Boolean(auth.nexus.api_key)
      : Boolean(auth.ayaka.api_key || auth.ayaka.cookie);

  const catList = memory.source === "ayaka" ? AYAKA_CATEGORIES : NEXUS_CATEGORIES;

  return (
    <PageShell
      headerLeft={
        <>
          <SegmentedControl
            value={memory.source}
            onChange={(v) =>
              onUpdateMemory((prev) => ({
                ...prev,
                source: v,
                category: "__ALL__",
                page: 1,
              }))
            }
            layoutId="market-source-seg"
            className="w-[272px] shrink-0 tabular-nums"
            options={[
              { value: "nexus", label: "Nexus Mods" },
              { value: "ayaka", label: "AyakaMods" },
              {
                value: "favorites",
                label: favorites.length > 0 ? `收藏夹 (${favorites.length})` : "收藏夹",
              },
            ]}
          />

          <div className="relative w-64 min-w-[120px] shrink">
            <Search className="pointer-events-none absolute left-2.5 top-1/2 h-3.5 w-3.5 -translate-y-1/2 text-[var(--text-muted)]" />
            <Input
              value={memory.query}
              onChange={(e) =>
                onUpdateMemory((prev) => ({ ...prev, query: e.target.value }))
              }
              onKeyDown={(e) => {
                if (e.key === "Enter") triggerSearch();
              }}
              placeholder={
                memory.source === "favorites"
                  ? "筛选收藏夹中的 Mod..."
                  : "搜索远端 Mod（回车搜索）..."
              }
              className="pl-8"
            />
          </div>

          {memory.source !== "favorites" && (
            <Select
              value={memory.sort}
              onValueChange={(v) =>
                onUpdateMemory((prev) => ({ ...prev, sort: v, page: 1 }))
              }
              options={[
                { value: "updated", label: "最新更新" },
                { value: "downloads", label: "最多下载" },
                { value: "endorsements", label: "热门推荐" },
              ]}
              className="w-28 shrink-0"
            />
          )}

          {memory.source === "nexus" && (
            <label className="inline-flex shrink-0 items-center gap-1.5 text-xs text-[var(--text-secondary)] cursor-pointer select-none px-1">
              <Checkbox
                checked={memory.includeAdult}
                onCheckedChange={(v) =>
                  onUpdateMemory((prev) => ({
                    ...prev,
                    includeAdult: v === true,
                    page: 1,
                  }))
                }
              />
              <span>NSFW</span>
            </label>
          )}
        </>
      }
      headerRight={
        memory.source !== "favorites" ? (
          <Button
            variant="secondary"
            className="max-w-[210px]"
            onClick={() => onOpenAuth(activeSiteForAuth)}
          >
            {isLoggedIn ? (
              <>
                <UserCheck className="h-3.5 w-3.5 shrink-0 text-emerald-500" />
                <span className="truncate">
                  {activeSiteForAuth === "nexus"
                    ? `${auth.nexus.username || "Nexus"} · ${auth.nexus.is_premium ? "Premium" : "Free"}`
                    : auth.ayaka.username || "AyakaMods"}
                </span>
              </>
            ) : (
              <>
                <UserX className="h-3.5 w-3.5 shrink-0 text-[var(--text-muted)]" />
                <span>{activeSiteForAuth === "nexus" ? "登录 N 网" : "登录 A 网"}</span>
              </>
            )}
          </Button>
        ) : undefined
      }
      subbar={
        memory.source !== "favorites" ? (
          <div className="flex w-full items-center gap-1.5 overflow-x-auto py-1">
            {catList.map((c) => {
              const active = memory.category === c.value;
              return (
                <button
                  key={c.value}
                  type="button"
                  onClick={() =>
                    onUpdateMemory((prev) => ({
                      ...prev,
                      category: c.value,
                      page: 1,
                    }))
                  }
                  className={cn(
                    "h-6.5 shrink-0 rounded-full px-3 text-xs font-medium transition-colors cursor-pointer",
                    active
                      ? "bg-[var(--cta-bg)] text-[var(--cta-fg)]"
                      : "text-[var(--text-secondary)] hover:bg-[var(--surface-subtle)] hover:text-[var(--text-primary)]"
                  )}
                >
                  {c.label}
                </button>
              );
            })}

            {memory.recentSearches.length > 0 && (
              <>
                <span className="mx-1 h-3.5 w-px shrink-0 bg-[var(--border-strong)]" />
                <Clock className="h-3 w-3 shrink-0 text-[var(--text-muted)]" />
                {memory.recentSearches.slice(0, 4).map((term) => (
                  <button
                    key={term}
                    type="button"
                    onClick={() => triggerSearch(term)}
                    className="h-6 shrink-0 rounded-full border border-[var(--border-hairline)] bg-[var(--surface-card)] px-2.5 text-[11px] text-[var(--text-secondary)] hover:border-[var(--border-strong)] hover:text-[var(--text-primary)] cursor-pointer"
                  >
                    {term}
                  </button>
                ))}
              </>
            )}
          </div>
        ) : undefined
      }
      footer={
        memory.source !== "favorites" ? (
          <>
            <div className="flex items-center gap-2">
              <Button
                variant="secondary"
                size="sm"
                disabled={loading || memory.page <= 1}
                onClick={() =>
                  onUpdateMemory((prev) => ({
                    ...prev,
                    page: Math.max(1, prev.page - 1),
                  }))
                }
              >
                <ChevronLeft className="h-3.5 w-3.5" />
                上一页
              </Button>
              <span className="min-w-[68px] px-2 text-center text-xs text-[var(--text-secondary)] tabular-nums">
                第 {memory.page} 页
              </span>
              <Button
                variant="secondary"
                size="sm"
                disabled={loading || !memory.result?.has_next}
                onClick={() =>
                  onUpdateMemory((prev) => ({ ...prev, page: prev.page + 1 }))
                }
              >
                下一页
                <ChevronRight className="h-3.5 w-3.5" />
              </Button>
            </div>

            <Button
              variant="ghost"
              size="sm"
              disabled={loading}
              onClick={() =>
                void fetchRemotePage({
                  source: memory.source as "nexus" | "ayaka",
                  query: memory.query,
                  category: memory.category,
                  sort: memory.sort,
                  page: memory.page,
                  includeAdult: memory.includeAdult,
                })
              }
            >
              <RefreshCw className={cn("h-3.5 w-3.5", loading && "animate-spin")} />
              刷新列表
            </Button>
          </>
        ) : undefined
      }
    >
      <div className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {memory.source !== "favorites" && (
          <div className="mb-3 flex items-center justify-between text-xs text-[var(--text-muted)]">
            <span>
              {loading
                ? `正在加载 ${memory.source === "nexus" ? "Nexus Mods" : "AyakaMods"} 第 ${memory.page} 页...`
                : memory.result
                  ? `${memory.source === "nexus" ? "Nexus Mods" : "AyakaMods"} · 本页 ${memory.result.items.length} 个 Mod · 共约 ${memory.result.total_count.toLocaleString()} 个`
                  : "准备加载远端 Mod"}
            </span>
          </div>
        )}

        {loading && memory.source !== "favorites" && visibleItems.length === 0 ? (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {Array.from({ length: 6 }).map((_, i) => (
              <div
                key={i}
                className="overflow-hidden rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)]"
              >
                <div className="aspect-[16/9] w-full animate-pulse bg-[var(--surface-subtle)]" />
                <div className="space-y-2 p-3.5">
                  <div className="h-4 w-2/3 animate-pulse rounded bg-[var(--surface-subtle)]" />
                  <div className="h-3 w-full animate-pulse rounded bg-[var(--surface-subtle)]" />
                </div>
              </div>
            ))}
          </div>
        ) : visibleItems.length === 0 ? (
          <EmptyState
            icon={
              memory.source === "favorites" ? (
                <Heart className="h-5 w-5" />
              ) : (
                <Compass className="h-5 w-5" />
              )
            }
            title={
              memory.source === "favorites" ? "还没有收藏任何 Mod" : "没有找到匹配的远端 Mod"
            }
            description={
              memory.source === "favorites"
                ? "在 Nexus Mods 或 AyakaMods 卡片右上角点击心形按钮，即可跨站收藏到此处随时下载。"
                : "尝试切换分类、放宽关键词或切换到另一个站点浏览。"
            }
          />
        ) : (
          <div className="grid grid-cols-1 gap-4 md:grid-cols-2 xl:grid-cols-3">
            {visibleItems.map((mod) => {
              const coverSrc =
                memory.covers[mod.picture_url] ??
                (mod.cached_cover_path ? toAssetUrl(mod.cached_cover_path) : null);
              const isFav = favoriteKeys.has(`${mod.source}:${mod.remote_id}`);
              const isInstalled = installedUrls.has(
                mod.page_url.trim().replace(/\/+$/, "").toLowerCase()
              );

              return (
                <div
                  key={`${mod.source}:${mod.remote_id}`}
                  onClick={() => void openDetail(mod)}
                  className="group flex flex-col overflow-hidden rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-card)] transition-all duration-200 hover:-translate-y-0.5 hover:border-[var(--border-strong)] hover:shadow-lg cursor-pointer"
                >
                  <div className="relative aspect-[16/9] w-full overflow-hidden bg-[var(--surface-subtle)]">
                    {coverSrc ? (
                      <img
                        src={coverSrc}
                        alt={mod.name}
                        loading="lazy"
                        className="h-full w-full object-cover transition-transform duration-300 ease-out group-hover:scale-[1.03]"
                      />
                    ) : (
                      <div className="flex h-full w-full items-center justify-center text-xs text-[var(--text-muted)]">
                        {mod.picture_url ? "加载封面..." : "无封面"}
                      </div>
                    )}

                    {/* Top-left installed / source pill */}
                    <div className="absolute left-2.5 top-2.5 flex items-center gap-1.5">
                      {isInstalled && (
                        <span className="inline-flex items-center gap-1 rounded-full bg-emerald-600/90 px-2 py-0.5 text-[10.5px] font-medium text-white backdrop-blur-sm">
                          <CheckCircle2 className="h-3 w-3" />
                          已安装
                        </span>
                      )}
                      {memory.source === "favorites" && (
                        <span className="rounded-full bg-black/65 px-2 py-0.5 text-[10px] font-medium text-white backdrop-blur-sm">
                          {mod.source === "nexus" ? "N 网" : "A 网"}
                        </span>
                      )}
                    </div>

                    {/* Top-right favorite heart button */}
                    <button
                      type="button"
                      onClick={(e) => {
                        e.stopPropagation();
                        onToggleFavorite(mod);
                      }}
                      title={isFav ? "取消收藏" : "加入收藏夹"}
                      className={cn(
                        "absolute right-2.5 top-2.5 flex h-7 w-7 items-center justify-center rounded-full backdrop-blur-md transition-all active:scale-90 cursor-pointer",
                        isFav
                          ? "bg-[#18181b]/85 text-[#f5c518]"
                          : "bg-black/45 text-white/85 opacity-0 group-hover:opacity-100 focus-visible:opacity-100 hover:bg-black/70"
                      )}
                    >
                      <Heart className={cn("h-3.5 w-3.5", isFav && "fill-current")} />
                    </button>
                  </div>

                  <div className="flex flex-1 flex-col p-3.5">
                    <div
                      title={mod.name}
                      className="truncate text-[13.5px] font-semibold tracking-[-0.01em] text-[var(--text-primary)]"
                    >
                      {mod.name}
                    </div>
                    <p className="mt-1 line-clamp-2 text-xs text-[var(--text-secondary)]">
                      {mod.summary.trim() || "点击查看详情与可下载文件"}
                    </p>
                    <div className="mt-auto flex items-center justify-between gap-2 pt-3 text-[11.5px] text-[var(--text-muted)] tabular-nums">
                      <span className="truncate">{mod.author || "未知作者"}</span>
                      <div className="flex items-center gap-2 shrink-0">
                        {mod.downloads > 0 && (
                          <span>
                            {mod.downloads >= 1000
                              ? `${(mod.downloads / 1000).toFixed(1)}k`
                              : mod.downloads}
                          </span>
                        )}
                        {mod.version && (
                          <Badge>
                            {mod.version.toLowerCase().startsWith("v")
                              ? mod.version
                              : `v${mod.version}`}
                          </Badge>
                        )}
                      </div>
                    </div>
                  </div>
                </div>
              );
            })}
          </div>
        )}
      </div>

      {/* Remote Mod File Detail Modal */}
      <Modal
        open={!!detailMod}
        onOpenChange={(open) => !open && setDetailMod(null)}
        title={detailMod?.name ?? ""}
        description={
          detailMod
            ? `${detailMod.source === "nexus" ? "Nexus Mods" : "AyakaMods"} · 作者：${detailMod.author || "未知"}${detailMod.version ? ` · v${detailMod.version}` : ""}`
            : undefined
        }
        maxWidth="max-w-2xl"
      >
        {detailMod && (
          <div className="space-y-4">
            <div className="flex gap-4">
              {(memory.covers[detailMod.picture_url] ??
                toAssetUrl(detailMod.cached_cover_path)) && (
                <img
                  src={
                    (memory.covers[detailMod.picture_url] ??
                      toAssetUrl(detailMod.cached_cover_path))!
                  }
                  alt=""
                  className="h-28 w-48 shrink-0 rounded-xl border border-[var(--border-hairline)] object-cover"
                />
              )}
              <div className="min-w-0 flex-1 space-y-2.5">
                <p className="text-xs leading-relaxed text-[var(--text-secondary)] line-clamp-4">
                  {detailMod.summary || "暂无简介"}
                </p>
                <div className="flex items-center gap-2">
                  <Button
                    variant="secondary"
                    size="sm"
                    onClick={() => void api.openPath(detailMod.page_url)}
                  >
                    <ExternalLink className="h-3.5 w-3.5" />
                    打开原页面
                  </Button>
                  <Button
                    variant="secondary"
                    size="sm"
                    className="min-w-[80px]"
                    onClick={() => onToggleFavorite(detailMod)}
                  >
                    <Heart
                      className={cn(
                        "h-3.5 w-3.5",
                        favoriteKeys.has(`${detailMod.source}:${detailMod.remote_id}`) &&
                          "fill-[var(--accent)] text-[var(--accent)]"
                      )}
                    />
                    {favoriteKeys.has(`${detailMod.source}:${detailMod.remote_id}`)
                      ? "已收藏"
                      : "收藏"}
                  </Button>
                </div>
              </div>
            </div>

            {detailMod.source === "nexus" && auth.nexus.api_key && !auth.nexus.is_premium && (
              <div className="rounded-xl border border-[var(--accent-border)] bg-[var(--accent-soft)] px-3.5 py-2.5 text-[11.5px] leading-relaxed text-[var(--text-secondary)]">
                Nexus 免费账号点击下方按钮将直达带 <code className="font-mono-code">&amp;nmm=1</code> 的管理器授权页；在页面点 <strong className="text-[var(--text-primary)]">Slow Download</strong> 后，浏览器会直接唤起 <code className="font-mono-code">nxm://</code> 交由本应用内下载并入库，不会经过 IDM 或浏览器下载器。
              </div>
            )}

            <div className="space-y-2">
              <div className="text-xs font-semibold text-[var(--text-secondary)]">
                可下载文件列表
              </div>
              {loadingFiles ? (
                <div className="flex items-center gap-2 py-6 text-xs text-[var(--text-muted)]">
                  <Loader2 className="h-4 w-4 animate-spin" />
                  正在获取文件列表...
                </div>
              ) : detailFiles.length === 0 ? (
                <div className="rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] p-4 text-xs text-[var(--text-secondary)]">
                  未检测到直接下载链接（若为 A 网，请先完成账号登录，或点上方在系统浏览器下载后拖入管理器）。
                </div>
              ) : (
                <div className="max-h-64 space-y-2 overflow-y-auto pr-1">
                  {detailFiles.map((f) => {
                    const btnLabel =
                      detailMod.source === "nexus"
                        ? auth.nexus.api_key && auth.nexus.is_premium
                          ? "应用内直下入库"
                          : auth.nexus.api_key
                            ? "nxm:// 接管下载"
                            : "登录并下载"
                        : auth.ayaka.api_key || auth.ayaka.cookie
                          ? "应用内直下入库"
                          : "登录并下载";
                    return (
                      <div
                        key={f.file_id}
                        className="flex items-center justify-between gap-3 rounded-xl border border-[var(--border-hairline)] bg-[var(--surface-subtle)] px-3.5 py-2.5"
                      >
                        <div className="min-w-0 flex-1">
                          <div className="truncate text-[13px] font-medium text-[var(--text-primary)]">
                            {f.name}
                          </div>
                          <div className="mt-0.5 text-[11.5px] text-[var(--text-secondary)] tabular-nums">
                            {[
                              f.category,
                              f.version && `v${f.version}`,
                              f.size_bytes > 0 && formatBytes(f.size_bytes),
                            ]
                              .filter(Boolean)
                              .join(" · ") || "压缩包"}
                          </div>
                        </div>
                        <Button
                          variant="primary"
                          size="sm"
                          onClick={() => {
                            onDownloadFile(detailMod, f);
                            setDetailMod(null);
                          }}
                        >
                          <Download className="h-3.5 w-3.5" />
                          {btnLabel}
                        </Button>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        )}
      </Modal>
    </PageShell>
  );
}
