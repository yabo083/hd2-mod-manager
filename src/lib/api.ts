import { invoke } from "@tauri-apps/api/core";

export interface OptionChoice {
  id: string;
  name: string;
  description: string;
  image: string | null;
  payload: string | null;
  selected: boolean;
  children: OptionGroup[];
}

export interface OptionGroup {
  id: string;
  name: string;
  description: string;
  image: string | null;
  multiple: boolean;
  choices: OptionChoice[];
}

export interface LocalSourceConfig {
  path: string;
  pattern?: string | null;
  auto_sync: boolean;
  last_synced_file?: string | null;
  last_synced_mtime_ns: number;
  last_synced_size: number;
  last_synced_at?: number | null;
}

export interface LocalSourceStatus {
  state: "up_to_date" | "update_available" | "missing";
  resolved_path: string | null;
  resolved_name: string | null;
  candidate_size: number;
  candidate_mtime: number;
}

export interface LocalSourceSyncResult {
  mod_id: string;
  mod_name: string;
  source_file: string;
  option_count: number;
}

export interface LocalSourcePreview {
  suggested_pattern: string | null;
  parent_dir: string | null;
  status: LocalSourceStatus;
  is_dir: boolean;
}

export interface LocalSourceErrorEvent {
  mod_id: string;
  mod_name: string;
  error: string;
}

export interface BatchLocalSourceSyncResult {
  synced: LocalSourceSyncResult[];
  failed: LocalSourceErrorEvent[];
}

export interface ModMeta {
  id: string;
  guid: string;
  name: string;
  author: string;
  link: string;
  order: number;
  enabled: boolean;
  description: string;
  category: string;
  preview: string | null;
  mod_dir: string;
  preview_abs: string | null;
  payload_mtime: number;
  total_bytes: number;
  is_locked: boolean;
  conflict_count: number;
  option_count: number;
  local_source?: LocalSourceConfig | null;
  local_source_status?: LocalSourceStatus | null;
}

export type StarPromptStatus = "pending" | "snoozed" | "dismissed" | "starred";

export interface AppSettings {
  theme: "system" | "dark" | "light";
  deploy_mode: "auto" | "hardlink" | "copy";
  window_material: "mica" | "mica_alt" | "acrylic" | "solid";
  surface_opacity: number;
  library_view: "list" | "grid";
  accent_color: string;
  language: "system" | "zh-CN" | "en-US";
  duplicate_import_policy: "ask" | "overwrite" | "keep_both";
  github_mirror: string;
  star_prompt_status: StarPromptStatus;
  star_prompt_snooze_until: number;
  window_width: number;
  window_height: number;
}

export interface NexusAuth {
  logged_in: boolean;
  username: string;
  user_id: number;
  is_premium: boolean;
  avatar_url: string;
}

export interface AyakaAuth {
  logged_in: boolean;
  has_api_key: boolean;
  has_cookie: boolean;
  username: string;
}

export interface AuthBundle {
  nexus: NexusAuth;
  ayaka: AyakaAuth;
}

export interface ArchiveConflictEntry {
  mod_id: string;
  mod_name: string;
  patch_number: number;
  preview_abs: string | null;
}

export interface ArchiveConflict {
  archive_hash: string;
  entries: ArchiveConflictEntry[];
}

export interface DeployDiffSummary {
  state: "unconfigured" | "synced" | "dirty";
  added_or_updated: number;
  removed: number;
  disk_modified: number;
  mode_changed: number;
  game_dir_drifted: number;
  reasons: string[];
  last_deployed_at: number | null;
}

export interface DeployStatusSummary {
  install_dir: string | null;
  base_dir: string;
  can_hardlink: boolean;
  is_dirty: boolean;
  diff: DeployDiffSummary;
  enabled_mod_count: number;
  total_mod_count: number;
  total_patch_files: number;
  total_bytes: number;
  conflicts: ArchiveConflict[];
}

export interface WorkspaceDiskChangedEvent {
  kind: "mods" | "game_data" | "config" | "local_source";
  kinds: Array<"mods" | "game_data" | "config" | "local_source">;
  paths: string[];
}

export interface CacheStats {
  file_count: number;
  total_bytes: number;
  max_bytes: number;
  ttl_days: number;
}

export interface UpdateCheckResult {
  current_version: string;
  latest_version: string;
  has_update: boolean;
  release_url: string;
  download_url: string | null;
  sha256_url: string | null;
  asset_name: string | null;
  published_at: string;
  notes: string;
}

export interface UpdateProgressEvent {
  downloaded: number;
  total: number;
  stage: "downloading" | "verifying" | "installing" | "restarting" | "error";
  message: string;
}

export interface ProfileModState {
  id: string;
  enabled: boolean;
  order: number;
  selected_choices: string[];
}

export interface ModProfile {
  id: string;
  name: string;
  updated_at: string;
  enabled_count: number;
  mods: ProfileModState[];
}

export interface ModGroup {
  id: string;
  name: string;
  color: string;
  order: number;
  collapsed: boolean;
  mod_ids: string[];
}

export interface LoadoutImportReport {
  matched_count: number;
  missing_mods: string[];
}

export interface LibrarySnapshot {
  /** Monotonic sequence minted by the backend before the disk walk; used to drop stale snapshots. */
  snapshot_seq: number;
  mods: ModMeta[];
  status: DeployStatusSummary;
  settings: AppSettings;
  os_dark: boolean;
  auth: AuthBundle;
  nxm_registered: boolean;
  war_text: string;
  cache_stats: CacheStats;
  favorites: RemoteMod[];
  profiles: ModProfile[];
  groups: ModGroup[];
}

export interface DeployResult {
  total_files: number;
  linked_count: number;
  copied_count: number;
  kept_count: number;
  upgraded_count: number;
  removed_count: number;
  total_bytes: number;
  written_bytes: number;
  mode_used: string;
  elapsed_ms: number;
  conflicts: ArchiveConflict[];
}

export interface PurgeResult {
  removed_count: number;
  elapsed_ms: number;
}

export interface ImportResult {
  mod_id: string;
  mod_name: string;
  updated_existing: boolean;
  option_count: number;
}

export type DuplicateImportAction = "overwrite" | "keep_both";

export interface ImportConflictItem {
  source_path: string;
  incoming_name: string;
  existing_mod_id: string;
  existing_mod_name: string;
  existing_category: string;
  existing_bytes: number;
}

export type ExportOutputMode = "zip" | "folder" | "separate_zips" | "bundle_zip";
export type ExportPayloadMode = "full" | "selected";

export interface ExportResult {
  exported_count: number;
  output_paths: string[];
  primary_output: string;
  total_files: number;
  total_bytes: number;
  elapsed_ms: number;
}

export interface ExportProgressEvent {
  current: number;
  total: number;
  mod_name: string;
  message: string;
}

export interface RemoteFile {
  file_id: string;
  name: string;
  version: string;
  size_bytes: number;
  category: string;
  download_url: string;
  description: string;
}

export interface RemoteMod {
  source: "nexus" | "ayaka";
  remote_id: string;
  name: string;
  author: string;
  summary: string;
  version: string;
  picture_url: string;
  cached_cover_path: string | null;
  page_url: string;
  downloads: number;
  endorsements: number;
  updated_at: string;
  category: string;
  adult_content: boolean;
}

export interface SearchPage {
  source: "nexus" | "ayaka";
  items: RemoteMod[];
  page: number;
  total_count: number;
  has_next: boolean;
}

export interface DownloadProgressEvent {
  task_id: string;
  current: number;
  total: number;
  message: string;
  status: "running" | "done" | "error";
}

export const api = {
  getSnapshot: () => invoke<LibrarySnapshot>("get_snapshot"),
  getModOptions: (modId: string) => invoke<OptionGroup[]>("get_mod_options", { modId }),
  saveModOptions: (modId: string, groups: OptionGroup[]) =>
    invoke<LibrarySnapshot>("save_mod_options", { modId, groups }),
  toggleMods: (modIds: string[], enabled: boolean) =>
    invoke<LibrarySnapshot>("toggle_mods", { modIds, enabled }),
  lockMods: (modIds: string[]) => invoke<LibrarySnapshot>("lock_mods", { modIds }),
  unlockMods: (modIds: string[]) => invoke<LibrarySnapshot>("unlock_mods", { modIds }),
  reorderMods: (orderedIds: string[]) => invoke<LibrarySnapshot>("reorder_mods", { orderedIds }),
  updateModMeta: (payload: {
    id: string;
    name: string;
    author: string;
    link: string;
    category: string;
    description: string;
  }) => invoke<LibrarySnapshot>("update_mod_meta", { payload }),
  deleteMod: (modId: string) => invoke<LibrarySnapshot>("delete_mod", { modId }),
  batchDeleteMods: (modIds: string[]) =>
    invoke<[number, LibrarySnapshot]>("batch_delete_mods", { modIds }),
  createGroup: (name: string, color: string) =>
    invoke<[ModGroup, LibrarySnapshot]>("create_group", { name, color }),
  updateGroup: (params: {
    groupId: string;
    name?: string | null;
    color?: string | null;
    collapsed?: boolean | null;
  }) =>
    invoke<[ModGroup, LibrarySnapshot]>("update_group", {
      groupId: params.groupId,
      name: params.name ?? null,
      color: params.color ?? null,
      collapsed: params.collapsed ?? null,
    }),
  setGroupCollapsed: (groupId: string, collapsed: boolean) =>
    invoke<number>("set_group_collapsed", { groupId, collapsed }),
  deleteGroup: (groupId: string) => invoke<LibrarySnapshot>("delete_group", { groupId }),
  reorderGroups: (orderedIds: string[]) =>
    invoke<LibrarySnapshot>("reorder_groups", { orderedIds }),
  assignModsToGroup: (modIds: string[], groupId: string | null) =>
    invoke<LibrarySnapshot>("assign_mods_to_group", { modIds, groupId }),
  autoCategorizeUngrouped: () =>
    invoke<[number, LibrarySnapshot]>("auto_categorize_ungrouped"),
  syncLoadOrderByGroups: () => invoke<LibrarySnapshot>("sync_load_order_by_groups"),
  deployMods: () => invoke<[DeployResult, LibrarySnapshot]>("deploy_mods"),
  purgeMods: () => invoke<[PurgeResult, LibrarySnapshot]>("purge_mods"),
  checkImportConflicts: (sourcePaths: string[]) =>
    invoke<ImportConflictItem[]>("check_import_conflicts", { sourcePaths }),
  importLocalMods: (
    sourcePaths: string[],
    opts?: {
      conflictActions?: Record<string, DuplicateImportAction>;
      defaultAction?: DuplicateImportAction;
    }
  ) =>
    invoke<[ImportResult[], LibrarySnapshot]>("import_local_mods", {
      sourcePaths,
      conflictActions: opts?.conflictActions ?? null,
      defaultAction: opts?.defaultAction ?? null,
    }),
  replaceModFromPath: (modId: string, sourcePath: string) =>
    invoke<[ImportResult, LibrarySnapshot]>("replace_mod_from_path", { modId, sourcePath }),
  previewLocalSource: (path: string, pattern?: string | null) =>
    invoke<LocalSourcePreview>("preview_local_source", {
      path,
      pattern: pattern ?? null,
    }),
  setModLocalSource: (params: {
    modId: string;
    path: string;
    pattern?: string | null;
    autoSync: boolean;
    syncNow: boolean;
  }) =>
    invoke<[LocalSourceSyncResult | null, LibrarySnapshot]>("set_mod_local_source", {
      modId: params.modId,
      path: params.path,
      pattern: params.pattern ?? null,
      autoSync: params.autoSync,
      syncNow: params.syncNow,
    }),
  clearModLocalSource: (modId: string) =>
    invoke<LibrarySnapshot>("clear_mod_local_source", { modId }),
  syncModLocalSource: (modId: string) =>
    invoke<[LocalSourceSyncResult, LibrarySnapshot]>("sync_mod_local_source", { modId }),
  syncAllLocalSources: () =>
    invoke<[BatchLocalSourceSyncResult, LibrarySnapshot]>("sync_all_local_sources"),
  exportMods: (params: {
    modIds: string[];
    destPath: string;
    outputMode: ExportOutputMode;
    payloadMode: ExportPayloadMode;
  }) => invoke<ExportResult>("export_mods", params),
  setInstallDir: (dir: string) => invoke<LibrarySnapshot>("set_install_dir", { dir }),
  updateSettings: (params: {
    theme?: string;
    deployMode?: string;
    windowMaterial?: string;
    surfaceOpacity?: number;
    libraryView?: string;
    accentColor?: string;
    language?: string;
    duplicateImportPolicy?: "ask" | "overwrite" | "keep_both";
    githubMirror?: string;
    starPromptStatus?: StarPromptStatus;
    starPromptSnoozeUntil?: number;
  }) =>
    invoke<LibrarySnapshot>("update_settings", {
      theme: params.theme,
      deployMode: params.deployMode,
      windowMaterial: params.windowMaterial,
      surfaceOpacity: params.surfaceOpacity,
      libraryView: params.libraryView,
      accentColor: params.accentColor,
      language: params.language,
      duplicateImportPolicy: params.duplicateImportPolicy,
      githubMirror: params.githubMirror,
      starPromptStatus: params.starPromptStatus,
      starPromptSnoozeUntil: params.starPromptSnoozeUntil,
    }),
  refreshWarStatus: () => invoke<string>("refresh_war_status"),
  launchGame: () => invoke<void>("launch_game"),
  openExternalUrl: (url: string) => invoke<void>("open_external_url", { url }),
  openLocalDir: (path: string) => invoke<void>("open_local_dir", { path }),

  checkClipboardForAuth: (site: "nexus" | "ayaka") =>
    invoke<string | null>("check_clipboard_for_auth", { site }),
  validateNexusAuth: (apiKey: string) =>
    invoke<LibrarySnapshot>("validate_nexus_auth", { apiKey }),
  logoutNexus: () => invoke<LibrarySnapshot>("logout_nexus"),
  validateAyakaAuth: (apiKey: string, cookie: string) =>
    invoke<LibrarySnapshot>("validate_ayaka_auth", { apiKey, cookie }),
  logoutAyaka: () => invoke<LibrarySnapshot>("logout_ayaka"),
  registerNxm: () => invoke<LibrarySnapshot>("register_nxm"),
  getMcpConfigSnippet: () => invoke<string>("get_mcp_config_snippet"),
  checkForUpdates: () => invoke<UpdateCheckResult>("check_for_updates"),
  installUpdateAndRelaunch: (downloadUrl: string, sha256Url: string | null) =>
    invoke<void>("install_update_and_relaunch", { downloadUrl, sha256Url }),

  searchMarketplace: (params: {
    source: "nexus" | "ayaka";
    query: string;
    category: string;
    sort: string;
    page: number;
    includeAdult: boolean;
  }) => invoke<SearchPage>("search_marketplace", params),
  toggleFavorite: (modItem: RemoteMod) =>
    invoke<[boolean, RemoteMod[]]>("toggle_favorite", { modItem }),
  saveProfile: (name: string, existingId?: string | null) =>
    invoke<[ModProfile, LibrarySnapshot]>("save_profile", { name, existingId: existingId ?? null }),
  switchProfile: (profileId: string) =>
    invoke<[ModProfile, LibrarySnapshot]>("switch_profile", { profileId }),
  deleteProfile: (profileId: string) =>
    invoke<LibrarySnapshot>("delete_profile", { profileId }),
  bisectDeploySubset: (enabledIds: string[]) =>
    invoke<[DeployResult, LibrarySnapshot]>("bisect_deploy_subset", { enabledIds }),
  exportLoadoutJson: () => invoke<string>("export_loadout_json"),
  importLoadoutJson: (rawJson: string) =>
    invoke<[LoadoutImportReport, LibrarySnapshot]>("import_loadout_json", { rawJson }),
  getRemoteFiles: (modItem: RemoteMod) =>
    invoke<RemoteFile[]>("get_remote_files", { modItem }),
  cacheCoverImage: (url: string) => invoke<string>("cache_cover_image", { url }),
  clearImageCache: () => invoke<CacheStats>("clear_image_cache"),
  startRemoteDownload: (params: {
    taskId: string;
    modItem: RemoteMod;
    file: RemoteFile;
    nxmKey?: string | null;
    nxmExpires?: string | null;
  }) => invoke<[ImportResult, LibrarySnapshot]>("start_remote_download", params),
  discardPartialDownload: (params: {
    source: string;
    modId: string;
    fileId: string;
  }) => invoke<boolean>("discard_partial_download", params),
  handleNxmUri: (uri: string, taskId: string) =>
    invoke<[ImportResult, LibrarySnapshot]>("handle_nxm_uri", { uri, taskId }),
  takePendingNxm: () => invoke<string[]>("take_pending_nxm"),
};
