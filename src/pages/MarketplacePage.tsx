import { useEffect, useMemo, useRef, useState } from "react";
import {
  CheckCircle2,
  ChevronLeft,
  ChevronRight,
  Clock,
  Compass,
  Copy,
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
import { useContextMenu } from "@/components/ContextMenu";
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

export interface CachedSearchEntry {
  data: SearchPage;
  fetchedAt: number;
  touchedAt?: number;
}

export interface RemoteQueryOpts {
  source: "nexus" | "ayaka";
  query: string;
  category: string;
  sort: string;
  page: number;
  includeAdult: boolean;
}

export interface MarketMemoryState {
  source: MarketSourceTab;
  query: string;
  submittedQuery: string;
  category: string;
  sort: string;
  page: number;
  includeAdult: boolean;
  recentSearches: string[];
  pageCache: Record<string, CachedSearchEntry>;
  fileCache: Record<string, { files: RemoteFile[]; fetchedAt: number }>;
  covers: Record<string, string>;
}

export const MARKET_STORAGE_KEY = "hd2mm_market_prefs_v1";
export const MARKET_PAGES_STORAGE_KEY = "hd2mm_market_pages_v1";

const MAX_CACHED_PAGES = 40;
const MAX_PERSISTED_PAGES = 6;
const MAX_FILE_CACHE_ENTRIES = 30;
/** Freshness window for "最新更新" page 1 so newly uploaded mods surface quickly via SWR */
const LATEST_PAGE1_SOFT_TTL_MS = 45 * 1000;
/** Freshness window for deeper pages & other sort modes */
const DEFAULT_SOFT_TTL_MS = 3 * 60 * 1000;
/** Maximum age for cold-start persisted snapshots displayed while revalidating */
const COLD_START_MAX_AGE_MS = 24 * 60 * 60 * 1000;
const FILE_CACHE_TTL_MS = 5 * 60 * 1000;

export function buildMarketCacheKey(opts: RemoteQueryOpts): string {
  return `${opts.source}|${opts.category}|${opts.sort}|${opts.includeAdult ? 1 : 0}|${opts.query.trim().toLowerCase()}|${opts.page}`;
}

function softTtlFor(opts: RemoteQueryOpts): number {
  if (opts.sort === "updated" && opts.page === 1 && !opts.query.trim()) {
    return LATEST_PAGE1_SOFT_TTL_MS;
  }
  return DEFAULT_SOFT_TTL_MS;
}

function prunePageCache(
  cache: Record<string, CachedSearchEntry>,
  maxEntries = MAX_CACHED_PAGES,
  keepKey?: string | null
): Record<string, CachedSearchEntry> {
  const entries = Object.entries(cache);
  if (entries.length <= maxEntries) return cache;
  entries.sort((a, b) => {
    if (keepKey && a[0] === keepKey) return -1;
    if (keepKey && b[0] === keepKey) return 1;
    return (b[1].touchedAt ?? b[1].fetchedAt) - (a[1].touchedAt ?? a[1].fetchedAt);
  });
  return Object.fromEntries(entries.slice(0, maxEntries));
}

function pruneFileCache(
  cache: Record<string, { files: RemoteFile[]; fetchedAt: number }>
): Record<string, { files: RemoteFile[]; fetchedAt: number }> {
  const now = Date.now();
  const fresh = Object.entries(cache).filter(
    ([, entry]) => now - entry.fetchedAt < FILE_CACHE_TTL_MS
  );
  if (fresh.length <= MAX_FILE_CACHE_ENTRIES) {
    return Object.fromEntries(fresh);
  }
  fresh.sort((a, b) => b[1].fetchedAt - a[1].fetchedAt);
  return Object.fromEntries(fresh.slice(0, MAX_FILE_CACHE_ENTRIES));
}

function loadPersistedPageCache(): Record<string, CachedSearchEntry> {
  try {
    const raw = localStorage.getItem(MARKET_PAGES_STORAGE_KEY);
    if (!raw) return {};
    const parsed = JSON.parse(raw);
    if (!parsed || typeof parsed !== "object") return {};
    const now = Date.now();
    const out: Record<string, CachedSearchEntry> = {};
    for (const [k, v] of Object.entries(parsed as Record<string, unknown>)) {
      if (!v || typeof v !== "object") continue;
      const entry = v as Partial<CachedSearchEntry>;
      if (
        entry.data &&
        Array.isArray(entry.data.items) &&
        typeof entry.fetchedAt === "number" &&
        now - entry.fetchedAt < COLD_START_MAX_AGE_MS
      ) {
        out[k] = { data: entry.data, fetchedAt: entry.fetchedAt };
      }
    }
    return prunePageCache(out, MAX_PERSISTED_PAGES);
  } catch {
    return {};
  }
}

export function loadInitialMarketMemory(): MarketMemoryState {
  const persistedPages = loadPersistedPageCache();
  const base: MarketMemoryState = {
    source: "nexus",
    query: "",
    submittedQuery: "",
    category: "__ALL__",
    sort: "updated",
    page: 1,
    includeAdult: false,
    recentSearches: [],
    pageCache: persistedPages,
    fileCache: {},
    covers: {},
  };
  try {
    const raw = localStorage.getItem(MARKET_STORAGE_KEY);
    if (!raw) return base;
    const saved = JSON.parse(raw);
    const savedQuery = typeof saved.query === "string" ? saved.query : "";
    return {
      ...base,
      source:
        saved.source === "ayaka" || saved.source === "favorites" ? saved.source : "nexus",
      query: savedQuery,
      submittedQuery: savedQuery,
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
  const [revalidating, setRevalidating] = useState(false);
  const [detailMod, setDetailMod] = useState<RemoteMod | null>(null);
  const [detailFiles, setDetailFiles] = useState<RemoteFile[]>([]);
  const [loadingFiles, setLoadingFiles] = useState(false);
  const { openMenu } = useContextMenu();

  const reqSeqRef = useRef(0);
  const scrollContainerRef = useRef<HTMLDivElement>(null);
  const inFlightPagesRef = useRef<Set<string>>(new Set());
  const inFlightCoversRef = useRef<Set<string>>(new Set());
  const coversRef = useRef<Record<string, string>>(memory.covers);
  coversRef.current = memory.covers;
  const pageCacheRef = useRef<Record<string, CachedSearchEntry>>(memory.pageCache);
  pageCacheRef.current = memory.pageCache;

  const activeOpts: RemoteQueryOpts | null = useMemo(() => {
    if (memory.source === "favorites") return null;
    return {
      source: memory.source,
      query: memory.submittedQuery,
      category: memory.category,
      sort: memory.sort,
      page: memory.page,
      includeAdult: memory.includeAdult,
    };
  }, [
    memory.source,
    memory.submittedQuery,
    memory.category,
    memory.sort,
    memory.page,
    memory.includeAdult,
  ]);

  const activeCacheKey = useMemo(
    () => (activeOpts ? buildMarketCacheKey(activeOpts) : null),
    [activeOpts]
  );

  const currentEntry = activeCacheKey ? memory.pageCache[activeCacheKey] ?? null : null;
  const currentPageData = currentEntry?.data ?? null;

  const authSig = `${auth.nexus.logged_in}:${auth.nexus.is_premium}:${auth.ayaka.logged_in}`;

  // Persist user browsing preferences to localStorage automatically
  useEffect(() => {
    try {
      localStorage.setItem(
        MARKET_STORAGE_KEY,
        JSON.stringify({
          source: memory.source,
          query: memory.submittedQuery,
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
    memory.submittedQuery,
    memory.category,
    memory.sort,
    memory.page,
    memory.includeAdult,
    memory.recentSearches,
  ]);

  // Persist the most recent 6 pages to localStorage for 0ms cold-start SWR
  useEffect(() => {
    try {
      const compact = prunePageCache(
        memory.pageCache,
        MAX_PERSISTED_PAGES,
        activeCacheKey
      );
      localStorage.setItem(MARKET_PAGES_STORAGE_KEY, JSON.stringify(compact));
    } catch {
      // ignore quota errors
    }
  }, [memory.pageCache, activeCacheKey]);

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

  const hydrateCovers = (
    items: RemoteMod[],
    opts: { concurrency: number; maxCount?: number; notifyStats: boolean; seqGuard?: number }
  ) => {
    const initialCovers: Record<string, string> = {};
    const missingUrls: string[] = [];
    for (const item of items) {
      if (!item.picture_url) continue;
      if (coversRef.current[item.picture_url]) continue;
      if (item.cached_cover_path) {
        const assetUrl = toAssetUrl(item.cached_cover_path);
        if (assetUrl) {
          initialCovers[item.picture_url] = assetUrl;
          continue;
        }
      }
      if (!inFlightCoversRef.current.has(item.picture_url)) {
        missingUrls.push(item.picture_url);
      }
    }

    if (Object.keys(initialCovers).length > 0) {
      onUpdateMemory((prev) => ({
        ...prev,
        covers: { ...prev.covers, ...initialCovers },
      }));
    }

    const targets =
      opts.maxCount !== undefined ? missingUrls.slice(0, opts.maxCount) : missingUrls;
    if (targets.length === 0) return;

    const queue = [...targets];
    const workerCount = Math.min(opts.concurrency, queue.length);
    const workers = Array.from({ length: workerCount }, async () => {
      while (queue.length > 0) {
        if (opts.seqGuard !== undefined && opts.seqGuard !== reqSeqRef.current) return;
        const url = queue.shift()!;
        if (coversRef.current[url] || inFlightCoversRef.current.has(url)) continue;
        inFlightCoversRef.current.add(url);
        try {
          const localPath = await api.cacheCoverImage(url);
          const assetUrl = toAssetUrl(localPath);
          if (assetUrl) {
            onUpdateMemory((prev) =>
              prev.covers[url] === assetUrl
                ? prev
                : { ...prev, covers: { ...prev.covers, [url]: assetUrl } }
            );
          }
        } catch {
          // skip broken remote cover
        } finally {
          inFlightCoversRef.current.delete(url);
        }
      }
    });

    void Promise.all(workers).then(() => {
      if (
        opts.notifyStats &&
        (opts.seqGuard === undefined || opts.seqGuard === reqSeqRef.current)
      ) {
        onCacheUpdated();
      }
    });
  };

  const fetchRemotePage = async (
    opts: RemoteQueryOpts,
    mode: { silent?: boolean; forceRefresh?: boolean } = {}
  ) => {
    const cacheKey = buildMarketCacheKey(opts);
    const seq = ++reqSeqRef.current;
    const prevCached = pageCacheRef.current[cacheKey];

    if (mode.silent) {
      setRevalidating(true);
    } else {
      setLoading(true);
    }

    inFlightPagesRef.current.add(cacheKey);
    try {
      const res = await api.searchMarketplace(opts);
      const fetchedAt = Date.now();

      onUpdateMemory((prev) => ({
        ...prev,
        pageCache: prunePageCache(
          {
            ...prev.pageCache,
            [cacheKey]: { data: res, fetchedAt, touchedAt: fetchedAt },
          },
          MAX_CACHED_PAGES,
          activeCacheKey
        ),
      }));

      // Notify non-intrusively when background SWR discovers freshly uploaded/updated mods on page 1
      if (
        mode.silent &&
        seq === reqSeqRef.current &&
        prevCached &&
        opts.sort === "updated" &&
        opts.page === 1
      ) {
        const oldIds = new Set(prevCached.data.items.map((m) => m.remote_id));
        const newCount = res.items.filter((m) => !oldIds.has(m.remote_id)).length;
        if (newCount > 0) {
          toast.info(`市场已同步：发现 ${newCount} 个最新更新的 Mod`);
        }
      }

      if (seq === reqSeqRef.current) {
        hydrateCovers(res.items, {
          concurrency: 8,
          notifyStats: true,
          seqGuard: seq,
        });
      }
    } catch (e) {
      if (!mode.silent && seq === reqSeqRef.current) {
        toast.error(`加载市场列表失败：${String(e)}`);
      }
    } finally {
      inFlightPagesRef.current.delete(cacheKey);
      if (seq === reqSeqRef.current) {
        setLoading(false);
        setRevalidating(false);
      }
    }
  };

  // Core SWR controller:
  // - Fresh cache hit (< softTtl): 0ms instant render, hydrate any missing covers, zero API request.
  // - Stale cache hit (>= softTtl): 0ms instant render + silent background revalidation for newest mods.
  // - Cache miss: blocking skeleton + foreground fetch.
  useEffect(() => {
    if (!activeOpts || !activeCacheKey) return;
    scrollContainerRef.current?.scrollTo({ top: 0 });

    const cached = pageCacheRef.current[activeCacheKey];
    if (cached) {
      const seq = ++reqSeqRef.current;
      const now = Date.now();
      setLoading(false);
      if (now - (cached.touchedAt ?? cached.fetchedAt) > 10_000) {
        onUpdateMemory((prev) => {
          const cur = prev.pageCache[activeCacheKey];
          if (!cur) return prev;
          return {
            ...prev,
            pageCache: {
              ...prev.pageCache,
              [activeCacheKey]: { ...cur, touchedAt: now },
            },
          };
        });
      }
      hydrateCovers(cached.data.items, {
        concurrency: 8,
        notifyStats: false,
        seqGuard: seq,
      });
      const age = now - cached.fetchedAt;
      if (age >= softTtlFor(activeOpts)) {
        void fetchRemotePage(activeOpts, { silent: true });
      } else {
        setRevalidating(false);
      }
      return;
    }

    void fetchRemotePage(activeOpts, { silent: false });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCacheKey]);

  // Predictive next-page prefetch: after 450ms idle on page N, warm page N+1 & its top covers silently
  useEffect(() => {
    if (!activeOpts || !currentPageData?.has_next || loading) return;
    const nextOpts: RemoteQueryOpts = { ...activeOpts, page: activeOpts.page + 1 };
    const nextKey = buildMarketCacheKey(nextOpts);
    const existing = pageCacheRef.current[nextKey];
    if (existing && Date.now() - existing.fetchedAt < DEFAULT_SOFT_TTL_MS) {
      return;
    }
    if (inFlightPagesRef.current.has(nextKey)) return;

    let cancelled = false;
    const timer = window.setTimeout(() => {
      if (cancelled || inFlightPagesRef.current.has(nextKey)) return;
      inFlightPagesRef.current.add(nextKey);
      void api
        .searchMarketplace(nextOpts)
        .then((res) => {
          onUpdateMemory((prev) => ({
            ...prev,
            pageCache: prunePageCache(
              {
                ...prev.pageCache,
                [nextKey]: { data: res, fetchedAt: Date.now() },
              },
              MAX_CACHED_PAGES,
              activeCacheKey
            ),
          }));
          if (!cancelled) {
            hydrateCovers(res.items, {
              concurrency: 3,
              maxCount: 9,
              notifyStats: false,
            });
          }
        })
        .catch(() => {
          // Silent prefetch failure is intentionally ignored
        })
        .finally(() => {
          inFlightPagesRef.current.delete(nextKey);
        });
    }, 450);

    return () => {
      cancelled = true;
      window.clearTimeout(timer);
    };
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [activeCacheKey, currentPageData?.has_next, loading]);

  // Cache covers for favorites tab as well
  useEffect(() => {
    if (memory.source !== "favorites") return;
    hydrateCovers(favorites, { concurrency: 6, maxCount: 18, notifyStats: false });
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [memory.source, favorites]);

  const triggerSearch = (explicitQuery?: string) => {
    const q = (explicitQuery ?? memory.query).trim();
    const nextHistory = q
      ? [q, ...memory.recentSearches.filter((x) => x !== q)].slice(0, 6)
      : memory.recentSearches;
    const sameActiveSearch =
      memory.source !== "favorites" &&
      q === memory.submittedQuery &&
      memory.page === 1;
    onUpdateMemory((prev) => ({
      ...prev,
      query: q,
      submittedQuery: q,
      page: 1,
      recentSearches: nextHistory,
    }));
    // If user presses Enter on the exact same query & page, force-refresh to fetch newest results
    if (sameActiveSearch && memory.source !== "favorites") {
      void fetchRemotePage(
        {
          source: memory.source,
          query: q,
          category: memory.category,
          sort: memory.sort,
          page: 1,
          includeAdult: memory.includeAdult,
        },
        { forceRefresh: true }
      );
    }
  };

  const openDetail = async (mod: RemoteMod) => {
    setDetailMod(mod);
    const fileKey = `${authSig}|${mod.source}:${mod.remote_id}`;
    const cachedFiles = memory.fileCache[fileKey];
    if (cachedFiles && Date.now() - cachedFiles.fetchedAt < FILE_CACHE_TTL_MS) {
      setDetailFiles(cachedFiles.files);
      setLoadingFiles(false);
      return;
    }

    setDetailFiles([]);
    setLoadingFiles(true);
    try {
      const files = await api.getRemoteFiles(mod);
      setDetailFiles(files);
      if (files.length > 0) {
        onUpdateMemory((prev) => ({
          ...prev,
          fileCache: pruneFileCache({
            ...prev.fileCache,
            [fileKey]: { files, fetchedAt: Date.now() },
          }),
        }));
      }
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
    return currentPageData?.items ?? [];
  }, [memory.source, memory.query, currentPageData, favorites]);

  const activeSiteForAuth: "nexus" | "ayaka" =
    memory.source === "ayaka" ? "ayaka" : "nexus";
  const isLoggedIn =
    activeSiteForAuth === "nexus" ? auth.nexus.logged_in : auth.ayaka.logged_in;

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
                disabled={loading || !currentPageData?.has_next}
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
              className="min-w-[88px]"
              disabled={loading}
              onClick={() =>
                activeOpts && void fetchRemotePage(activeOpts, { forceRefresh: true })
              }
            >
              <RefreshCw className={cn("h-3.5 w-3.5", (loading || revalidating) && "animate-spin")} />
              刷新最新
            </Button>
          </>
        ) : undefined
      }
    >
      <div ref={scrollContainerRef} className="min-h-0 flex-1 overflow-y-auto px-5 py-4">
        {memory.source !== "favorites" && (
          <div className="mb-3 flex items-center justify-between gap-3 text-xs text-[var(--text-muted)]">
            <span className="min-w-0 truncate">
              {loading && !currentPageData
                ? `正在加载 ${memory.source === "nexus" ? "Nexus Mods" : "AyakaMods"} 第 ${memory.page} 页...`
                : currentPageData
                  ? `${memory.source === "nexus" ? "Nexus Mods" : "AyakaMods"} · 本页 ${currentPageData.items.length} 个 Mod · 共约 ${currentPageData.total_count.toLocaleString()} 个`
                  : "准备加载远端 Mod"}
            </span>
            <span className="min-w-[118px] shrink-0 text-right tabular-nums opacity-80">
              {revalidating
                ? "后台同步最新中..."
                : currentEntry
                  ? `更新于 ${new Date(currentEntry.fetchedAt).toLocaleTimeString([], {
                      hour: "2-digit",
                      minute: "2-digit",
                      second: "2-digit",
                      hour12: false,
                    })}`
                  : ""}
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
                  onContextMenu={(e) => {
                    e.preventDefault();
                    e.stopPropagation();
                    openMenu({
                      x: e.clientX,
                      y: e.clientY,
                      title: mod.name,
                      items: [
                        {
                          id: "mkt:files",
                          slot: "primary",
                          label: "查看详情与可下载文件",
                          icon: <Download className="h-3.5 w-3.5" />,
                          onSelect: () => void openDetail(mod),
                        },
                        {
                          id: "mkt:fav",
                          slot: "primary",
                          label: isFav ? "取消收藏" : "加入收藏夹",
                          icon: <Heart className="h-3.5 w-3.5" />,
                          onSelect: () => onToggleFavorite(mod),
                        },
                        {
                          id: "mkt:open-page",
                          slot: "navigation",
                          label: "在系统浏览器打开原页面",
                          icon: <ExternalLink className="h-3.5 w-3.5" />,
                          onSelect: () =>
                            void api
                              .openExternalUrl(mod.page_url)
                              .catch((err) => toast.error(String(err))),
                        },
                        {
                          id: "mkt:copy-name",
                          slot: "navigation",
                          label: "复制 Mod 名称",
                          icon: <Copy className="h-3.5 w-3.5" />,
                          onSelect: () => {
                            void navigator.clipboard
                              .writeText(mod.name)
                              .then(() => toast.success("已复制 Mod 名称"))
                              .catch(() => {});
                          },
                        },
                      ],
                    });
                  }}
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
                          ? "bg-[#18181b]/85 text-[var(--accent-solid)]"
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
                    onClick={() =>
                      void api
                        .openExternalUrl(detailMod.page_url)
                        .catch((e) => toast.error(String(e)))
                    }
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

            {detailMod.source === "nexus" && auth.nexus.logged_in && !auth.nexus.is_premium && (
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
                        ? auth.nexus.logged_in && auth.nexus.is_premium
                          ? "应用内直下入库"
                          : auth.nexus.logged_in
                            ? "nxm:// 接管下载"
                            : "登录并下载"
                        : auth.ayaka.logged_in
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
