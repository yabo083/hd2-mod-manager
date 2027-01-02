//! Industry-standard headless CLI control plane (`hd2mm --cli <subcommand>`).
//!
//! Built on `clap` v4 with:
//! - Global options: `--data-dir <PATH>`, `--format <json|compact|table>`, `-q/--quiet`
//! - Deterministic POSIX-style exit codes (`0` ok, `1` error, `2` invalid args, `3` not found, `4` conflict)
//! - Structured JSON error envelopes on `stderr` (`{ "ok": false, "code": "...", "error": "..." }`)
//! - 100% backward compatibility with existing `hd2mm --cli` subcommands plus full mod lifecycle
//!   primitives (`inspect`, `diff`, `import`, `replace`/`update`, `remove`, `meta`, `options`,
//!   `reorder`, `move`, `lock`/`unlock`, `group`, `source`, `config`, `schema`).

use std::io::{self, Write};
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand, ValueEnum};
use serde_json::{json, Value};

use crate::core::agent::{self, AgentError, EXIT_ERROR, EXIT_INVALID_ARGS, EXIT_OK};
use crate::core::config;
use crate::core::deploy;
use crate::core::local_source;
use crate::core::options;
use crate::core::paths::AppPaths;
use crate::core::profiles;
use crate::core::repository;
use crate::core::safety;

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum OutputFormat {
    /// Pretty-printed JSON (default, backward compatible)
    Json,
    /// Single-line minified JSON (for pipelines / NDJSON tooling)
    Compact,
    /// Human-readable aligned text summary / table
    Table,
}

#[derive(Debug, Parser)]
#[command(
    name = "hd2mm --cli",
    version = env!("CARGO_PKG_VERSION"),
    about = "HD2MM headless control plane for Helldivers 2 mod authoring, automation, and AI agents",
    disable_help_subcommand = false
)]
struct Cli {
    /// Override HD2MM data directory (defaults to HD2MM_DATA_DIR / portable discovery)
    #[arg(long, global = true, value_name = "PATH")]
    data_dir: Option<PathBuf>,

    /// Output format on stdout
    #[arg(long, global = true, value_enum, default_value_t = OutputFormat::Json)]
    format: OutputFormat,

    /// Suppress stdout body on success (exit code only)
    #[arg(short, long, global = true)]
    quiet: bool,

    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Show workspace paths, hardlink readiness, sync status, and counts
    Status,

    /// Inspect planned deployment files and exact sync drift breakdown
    #[command(alias = "plan")]
    Diff,

    /// List locally installed mods with optional filters
    List {
        /// Only enabled mods
        #[arg(long, conflicts_with = "disabled")]
        enabled: bool,
        /// Only disabled mods
        #[arg(long, conflicts_with = "enabled")]
        disabled: bool,
        /// Filter by group ID, group name, or "default"
        #[arg(long, value_name = "GROUP")]
        group: Option<String>,
        /// Substring filter matching id, name, author, description, or category
        #[arg(long, short = 's', value_name = "QUERY")]
        search: Option<String>,
        /// Only mods with a pending local update source
        #[arg(long)]
        updates_only: bool,
    },

    /// Inspect full details of one mod (meta, options, local source, conflicts, payload files)
    #[command(alias = "show")]
    Inspect {
        /// Target mod ID
        mod_id: String,
    },

    /// Show shared Helldivers 2 archive hash overlaps and patch_0..N priority
    Conflicts {
        /// Optional mod ID to filter conflicts
        #[arg(long = "mod", value_name = "MOD_ID")]
        mod_id: Option<String>,
    },

    /// Import one or more local archives (.zip/.7z/.rar), folders, or HD2MM bundles
    #[command(alias = "install")]
    Import {
        /// Local archive or folder path(s) to import
        #[arg(required = true)]
        sources: Vec<String>,
        /// Behavior when a same-name mod already exists
        #[arg(long, value_enum, default_value_t = DuplicateMode::KeepBoth)]
        on_duplicate: DuplicateMode,
        /// Shorthand for --on-duplicate overwrite
        #[arg(long, conflicts_with = "on_duplicate")]
        overwrite: bool,
        /// Override display name (single source only)
        #[arg(long, value_name = "NAME")]
        name: Option<String>,
        /// Category name to assign
        #[arg(long, value_name = "CATEGORY")]
        category: Option<String>,
        /// Target group ID or name to assign imported mod(s) into
        #[arg(long, value_name = "GROUP")]
        group: Option<String>,
        /// Enable imported mod(s) immediately
        #[arg(long)]
        enable: bool,
        /// Deploy to game data immediately after import
        #[arg(long)]
        deploy: bool,
        /// Bind each imported source path as the mod's local update source
        #[arg(long)]
        bind_source: bool,
        /// Enable auto-sync when used with --bind-source
        #[arg(long, requires = "bind_source")]
        auto_sync: bool,
        /// Inspect conflicts without modifying disk
        #[arg(long)]
        dry_run: bool,
    },

    /// Transactionally replace an existing mod in place (or sync from its bound local source)
    #[command(alias = "update")]
    Replace {
        /// Existing target mod ID
        mod_id: String,
        /// Replacement archive or folder path (omit to sync from bound local_source)
        source_path: Option<String>,
        /// Ensure the mod is enabled after replacing
        #[arg(long)]
        enable: bool,
        /// Deploy to game data immediately after replacing
        #[arg(long)]
        deploy: bool,
        /// Validate target and source without mutating disk
        #[arg(long)]
        dry_run: bool,
    },

    /// Permanently delete one or more mods from the local library (pruning locks & groups)
    #[command(alias = "delete")]
    Remove {
        /// Mod ID(s) to remove
        #[arg(required = true)]
        mod_ids: Vec<String>,
        /// Deploy to game data after removal
        #[arg(long)]
        deploy: bool,
        /// Preview which mod IDs would be removed without mutating disk
        #[arg(long)]
        dry_run: bool,
    },

    /// Enable or disable one or more mods (respecting linked mod lock groups)
    Toggle {
        /// Enable the listed mods
        #[arg(long, conflicts_with = "disable")]
        enable: bool,
        /// Disable the listed mods
        #[arg(long, conflicts_with = "enable")]
        disable: bool,
        /// Deploy immediately after toggling
        #[arg(long)]
        deploy: bool,
        /// Target mod ID(s)
        #[arg(required = true)]
        mod_ids: Vec<String>,
    },

    /// Edit mod metadata fields
    Meta {
        #[command(subcommand)]
        action: MetaAction,
    },

    /// Inspect or select differential mod options
    Options {
        #[command(subcommand)]
        action: OptionsAction,
    },

    /// Set exact global mod load order (higher index overrides lower index)
    Reorder {
        /// Ordered mod IDs (unlisted mods are appended deterministically)
        #[arg(required = true)]
        ordered_ids: Vec<String>,
        /// Deploy immediately after reordering
        #[arg(long)]
        deploy: bool,
    },

    /// Move a single mod to top, bottom, or before/after another mod
    Move(MoveArgs),

    /// Lock two or more mods together so they toggle as a linked group
    Lock {
        #[arg(required = true)]
        mod_ids: Vec<String>,
    },

    /// Unlock one or more mods from their linked lock group
    Unlock {
        #[arg(required = true)]
        mod_ids: Vec<String>,
    },

    /// Manage organizational mod groups
    Group {
        #[command(subcommand)]
        action: GroupAction,
    },

    /// Manage local update sources (IAS exports / local build auto-sync)
    Source {
        #[command(subcommand)]
        action: SourceAction,
    },

    /// Deploy enabled mods into Helldivers 2/data using incremental NTFS hardlinks
    Deploy {
        /// Compute and print planned files without touching game data
        #[arg(long)]
        dry_run: bool,
    },

    /// Remove all deployed *.patch_* files from Helldivers 2/data
    Purge {
        /// List patch files that would be removed without deleting them
        #[arg(long)]
        dry_run: bool,
    },

    /// Manage saved mod profiles
    Profile {
        #[command(subcommand)]
        action: ProfileAction,
    },

    /// Export or import declarative loadout.json manifests
    Loadout {
        #[command(subcommand)]
        action: LoadoutAction,
    },

    /// Export one or more mods as standard HD2 mod loader packages
    Export {
        /// Target mod ID(s)
        #[arg(required = true)]
        mod_ids: Vec<String>,
        /// Output .zip file path (zip/bundle_zip) or target directory (folder/separate_zips)
        #[arg(long, short = 'o', value_name = "PATH")]
        dest: String,
        /// Package output layout
        #[arg(long, default_value = "zip")]
        mode: String,
        /// Payload scope (full or selected)
        #[arg(long, default_value = "full")]
        payload: String,
    },

    /// Read or update workspace configuration and settings
    Config {
        #[command(subcommand)]
        action: ConfigAction,
    },

    /// Print machine-readable CLI/MCP command schema & exit code contract
    Schema,
}

#[derive(Debug, Clone, Copy, ValueEnum)]
#[value(rename_all = "snake_case")]
enum DuplicateMode {
    #[value(name = "keep_both", alias = "keep-both")]
    KeepBoth,
    Overwrite,
    Fail,
}

impl DuplicateMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::KeepBoth => "keep_both",
            Self::Overwrite => "overwrite",
            Self::Fail => "fail",
        }
    }
}

#[derive(Debug, Subcommand)]
enum MetaAction {
    /// Update one or more metadata fields on an installed mod
    Set {
        mod_id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        author: Option<String>,
        #[arg(long)]
        link: Option<String>,
        #[arg(long)]
        category: Option<String>,
        #[arg(long = "desc", alias = "description")]
        description: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
enum OptionsAction {
    /// List differential option groups and choice IDs for a mod
    List { mod_id: String },
    /// Select and/or deselect differential option choices by choice ID
    Select {
        mod_id: String,
        /// Choice IDs to select (positional or --select)
        #[arg(value_name = "CHOICE_ID")]
        positional_select: Vec<String>,
        /// Choice IDs to select
        #[arg(long = "select", value_name = "CHOICE_ID")]
        select: Vec<String>,
        /// Choice IDs to deselect
        #[arg(long = "deselect", value_name = "CHOICE_ID")]
        deselect: Vec<String>,
        /// Deploy immediately after updating options
        #[arg(long)]
        deploy: bool,
    },
}

#[derive(Debug, Args)]
struct MoveArgs {
    /// Target mod ID to reposition
    mod_id: String,
    /// Move to top of load order (lowest override priority)
    #[arg(long, group = "move_target")]
    top: bool,
    /// Move to bottom of load order (highest override priority)
    #[arg(long, group = "move_target")]
    bottom: bool,
    /// Insert immediately before TARGET_ID
    #[arg(long, value_name = "TARGET_ID", group = "move_target")]
    before: Option<String>,
    /// Insert immediately after TARGET_ID
    #[arg(long, value_name = "TARGET_ID", group = "move_target")]
    after: Option<String>,
    /// Deploy immediately after moving
    #[arg(long)]
    deploy: bool,
}

#[derive(Debug, Subcommand)]
enum GroupAction {
    /// List all mod groups
    List,
    /// Create a new mod group
    Create {
        name: String,
        #[arg(long, default_value = "#6b9bb5")]
        color: String,
    },
    /// Update a group's name, color, or collapsed state
    Update {
        group_id: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long)]
        color: Option<String>,
        #[arg(long)]
        collapsed: Option<bool>,
    },
    /// Dissolve a group (all member mods remain installed)
    Delete { group_id: String },
    /// Assign one or more mods to a group (by group ID or name)
    Assign {
        group_id: String,
        #[arg(required = true)]
        mod_ids: Vec<String>,
    },
    /// Move one or more mods back to Default/Ungrouped
    Unassign {
        #[arg(required = true)]
        mod_ids: Vec<String>,
    },
    /// Set visual order of groups
    Reorder {
        #[arg(required = true)]
        ordered_ids: Vec<String>,
    },
    /// Sync global mod load order to match group order
    SyncOrder {
        #[arg(long)]
        deploy: bool,
    },
    /// Auto-classify ungrouped mods using keyword heuristics
    AutoCategorize,
}

#[derive(Debug, Subcommand)]
enum SourceAction {
    /// Show bound local source configuration & status for one mod
    Get { mod_id: String },
    /// Bind a mod to a local archive, folder, or watched folder + glob pattern
    Set {
        mod_id: String,
        path: String,
        /// Optional case-insensitive filename glob when path is a directory
        #[arg(long)]
        pattern: Option<String>,
        /// Automatically replace in place when the watched source updates
        #[arg(long)]
        auto_sync: bool,
        /// Immediately sync from the bound source now
        #[arg(long)]
        sync_now: bool,
        /// Deploy immediately after syncing
        #[arg(long)]
        deploy: bool,
    },
    /// Unbind a mod's local update source
    Clear { mod_id: String },
    /// Check update status for one bound mod or all bound mods
    Check { mod_id: Option<String> },
    /// Sync one bound mod (or --all pending mods) from their local update source
    Sync {
        /// Mod ID to sync (omit when passing --all)
        mod_id: Option<String>,
        /// Sync all bound mods whose status is update_available
        #[arg(long)]
        all: bool,
        /// Deploy immediately after syncing
        #[arg(long)]
        deploy: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ProfileAction {
    /// List all saved profiles
    List,
    /// Save current loadout as a profile
    Save {
        name: String,
        /// Optional existing profile ID to overwrite
        #[arg(long = "id")]
        existing_id: Option<String>,
    },
    /// Switch active loadout to a saved profile
    Switch {
        profile_id: String,
        #[arg(long)]
        deploy: bool,
    },
    /// Delete a saved profile
    Delete { profile_id: String },
}

#[derive(Debug, Subcommand)]
enum LoadoutAction {
    /// Export current enabled loadout as JSON
    Export,
    /// Import a loadout.json file from disk
    Import {
        path: String,
        #[arg(long)]
        deploy: bool,
    },
}

#[derive(Debug, Subcommand)]
enum ConfigAction {
    /// Print current workspace paths and settings
    Get,
    /// Update workspace paths or deployment/import settings
    Set {
        #[arg(long)]
        install_dir: Option<String>,
        #[arg(long)]
        deploy_mode: Option<String>,
        #[arg(long)]
        duplicate_policy: Option<String>,
        #[arg(long)]
        github_mirror: Option<String>,
        #[arg(long)]
        language: Option<String>,
    },
}

/// Structured result of parsing and executing one CLI invocation (shared by `run_cli` and tests).
#[derive(Debug)]
pub struct CliOutcome {
    pub exit_code: i32,
    pub stdout: Option<String>,
    pub stderr: Option<String>,
    pub value: Result<Value, AgentError>,
}

/// Shared parse + execute + format pipeline used by both `run_cli` and unit tests.
pub fn execute_cli_args(default_paths: &AppPaths, args: &[String]) -> CliOutcome {
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push("hd2mm --cli".to_string());
    argv.extend(args.iter().cloned());

    let parsed = match Cli::try_parse_from(&argv) {
        Ok(cli) => cli,
        Err(err) => {
            use clap::error::ErrorKind;
            match err.kind() {
                ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => {
                    let text = err.to_string();
                    return CliOutcome {
                        exit_code: EXIT_OK,
                        stdout: Some(text.clone()),
                        stderr: None,
                        value: Ok(json!({ "text": text })),
                    };
                }
                _ => {
                    let msg = err.to_string().trim().to_string();
                    let err_json = json!({
                        "ok": false,
                        "code": "INVALID_ARGS",
                        "error": msg
                    })
                    .to_string();
                    return CliOutcome {
                        exit_code: EXIT_INVALID_ARGS,
                        stdout: None,
                        stderr: Some(err_json),
                        value: Err(AgentError::invalid_args(msg)),
                    };
                }
            }
        }
    };

    let effective_paths = match parsed.data_dir {
        Some(ref dir) => AppPaths::new(dir.clone()),
        None => default_paths.clone(),
    };
    if let Err(e) = effective_paths.ensure_runtime_dirs() {
        let err = AgentError::internal(format!(
            "无法初始化 HD2MM 数据目录（{}）：{e}",
            effective_paths.base_dir.display()
        ));
        let err_json = json!({
            "ok": false,
            "code": err.code_str(),
            "error": err.message
        })
        .to_string();
        return CliOutcome {
            exit_code: err.exit_code(),
            stdout: None,
            stderr: Some(err_json),
            value: Err(err),
        };
    }

    let (cmd_tag, result) = execute_command(&effective_paths, parsed.command);
    match result {
        Ok(val) => {
            let stdout = if parsed.quiet {
                None
            } else {
                Some(format_output(cmd_tag, &val, parsed.format))
            };
            CliOutcome {
                exit_code: EXIT_OK,
                stdout,
                stderr: None,
                value: Ok(val),
            }
        }
        Err(err) => {
            let err_json = json!({
                "ok": false,
                "code": err.code_str(),
                "error": err.message
            })
            .to_string();
            CliOutcome {
                exit_code: err.exit_code(),
                stdout: None,
                stderr: Some(err_json),
                value: Err(err),
            }
        }
    }
}

/// Entrypoint invoked by `main.rs` for `hd2mm --cli ...` (and `--help` / `--version`).
pub fn run_cli(default_paths: &AppPaths, args: &[String]) -> i32 {
    let outcome = execute_cli_args(default_paths, args);
    if let Some(ref text) = outcome.stdout {
        let mut out = io::stdout().lock();
        let write_ok = if text.ends_with('\n') {
            write!(out, "{text}").is_ok()
        } else {
            writeln!(out, "{text}").is_ok()
        };
        if !write_ok || out.flush().is_err() {
            return EXIT_ERROR;
        }
    }
    if let Some(ref err_text) = outcome.stderr {
        let mut errout = io::stderr().lock();
        let _ = writeln!(errout, "{err_text}");
        let _ = errout.flush();
    }
    outcome.exit_code
}

/// Testable helper returning `(exit_code, Result<Value, AgentError>)` without touching stdio.
pub fn dispatch_cli_for_test(
    default_paths: &AppPaths,
    args: &[String],
) -> (i32, Result<Value, AgentError>) {
    let out = execute_cli_args(default_paths, args);
    (out.exit_code, out.value)
}

fn execute_command(paths: &AppPaths, command: Commands) -> (&'static str, Result<Value, AgentError>) {
    match command {
        Commands::Status => ("status", agent::execute_tool(paths, "hd2mm_get_status", &json!({}))),
        Commands::Diff => ("diff", agent::execute_tool(paths, "hd2mm_get_diff", &json!({}))),
        Commands::List {
            enabled,
            disabled,
            group,
            search,
            updates_only,
        } => (
            "list",
            agent::execute_tool(
                paths,
                "hd2mm_list_mods",
                &json!({
                    "enabled_only": enabled,
                    "disabled_only": disabled,
                    "group": group,
                    "search": search,
                    "updates_only": updates_only
                }),
            ),
        ),
        Commands::Inspect { mod_id } => (
            "inspect",
            agent::execute_tool(paths, "hd2mm_inspect_mod", &json!({ "mod_id": mod_id })),
        ),
        Commands::Conflicts { mod_id } => (
            "conflicts",
            agent::execute_tool(paths, "hd2mm_get_conflicts", &json!({ "mod_id": mod_id })),
        ),
        Commands::Import {
            sources,
            on_duplicate,
            overwrite,
            name,
            category,
            group,
            enable,
            deploy,
            bind_source,
            auto_sync,
            dry_run,
        } => {
            let dup = if overwrite {
                "overwrite"
            } else {
                on_duplicate.as_str()
            };
            (
                "import",
                agent::execute_tool(
                    paths,
                    "hd2mm_import_mod",
                    &json!({
                        "source_paths": sources,
                        "on_duplicate": dup,
                        "name_hint": name,
                        "category": category.unwrap_or_default(),
                        "group": group,
                        "enable": enable,
                        "deploy": deploy,
                        "bind_source": bind_source,
                        "auto_sync": auto_sync,
                        "dry_run": dry_run
                    }),
                ),
            )
        }
        Commands::Replace {
            mod_id,
            source_path,
            enable,
            deploy,
            dry_run,
        } => (
            "replace",
            agent::execute_tool(
                paths,
                "hd2mm_replace_mod",
                &json!({
                    "mod_id": mod_id,
                    "source_path": source_path,
                    "enable": enable,
                    "deploy": deploy,
                    "dry_run": dry_run
                }),
            ),
        ),
        Commands::Remove {
            mod_ids,
            deploy,
            dry_run,
        } => (
            "remove",
            agent::execute_tool(
                paths,
                "hd2mm_delete_mods",
                &json!({
                    "mod_ids": mod_ids,
                    "deploy": deploy,
                    "dry_run": dry_run
                }),
            ),
        ),
        Commands::Toggle {
            enable,
            disable,
            deploy,
            mod_ids,
        } => {
            if !enable && !disable {
                return (
                    "toggle",
                    Err(AgentError::invalid_args("请指定 --enable 或 --disable")),
                );
            }
            (
                "toggle",
                agent::execute_tool(
                    paths,
                    "hd2mm_toggle_mods",
                    &json!({
                        "mod_ids": mod_ids,
                        "enabled": enable,
                        "deploy": deploy
                    }),
                ),
            )
        }
        Commands::Meta { action } => match action {
            MetaAction::Set {
                mod_id,
                name,
                author,
                link,
                category,
                description,
            } => {
                if name.is_none()
                    && author.is_none()
                    && link.is_none()
                    && category.is_none()
                    && description.is_none()
                {
                    return (
                        "meta",
                        Err(AgentError::invalid_args(
                            "请至少指定一个要修改的字段（--name / --author / --link / --category / --desc）",
                        )),
                    );
                }
                let mut map = serde_json::Map::new();
                map.insert("mod_id".into(), json!(mod_id));
                if let Some(v) = name {
                    map.insert("name".into(), json!(v));
                }
                if let Some(v) = author {
                    map.insert("author".into(), json!(v));
                }
                if let Some(v) = link {
                    map.insert("link".into(), json!(v));
                }
                if let Some(v) = category {
                    map.insert("category".into(), json!(v));
                }
                if let Some(v) = description {
                    map.insert("description".into(), json!(v));
                }
                (
                    "meta",
                    agent::execute_tool(paths, "hd2mm_update_mod_meta", &Value::Object(map)),
                )
            }
        },
        Commands::Options { action } => match action {
            OptionsAction::List { mod_id } => {
                let res = (|| {
                    safety::validate_mod_id(&mod_id).map_err(AgentError::invalid_args)?;
                    let meta = repository::get_mod(paths, &mod_id)
                        .ok_or_else(|| AgentError::not_found(format!("未找到 Mod：{mod_id}")))?;
                    let groups = options::load_groups(paths, &mod_id);
                    Ok(json!({
                        "mod_id": meta.id,
                        "mod_name": meta.name,
                        "options": groups
                    }))
                })();
                ("options", res)
            }
            OptionsAction::Select {
                mod_id,
                positional_select,
                mut select,
                deselect,
                deploy,
            } => {
                select.extend(positional_select);
                (
                    "options",
                    agent::execute_tool(
                        paths,
                        "hd2mm_set_mod_options",
                        &json!({
                            "mod_id": mod_id,
                            "select": select,
                            "deselect": deselect,
                            "deploy": deploy
                        }),
                    ),
                )
            }
        },
        Commands::Reorder {
            ordered_ids,
            deploy,
        } => (
            "reorder",
            agent::execute_tool(
                paths,
                "hd2mm_reorder_mods",
                &json!({ "ordered_ids": ordered_ids, "deploy": deploy }),
            ),
        ),
        Commands::Move(mv) => {
            let (position, target_id) = if mv.top {
                ("top", None)
            } else if mv.bottom {
                ("bottom", None)
            } else if let Some(tid) = mv.before {
                ("before", Some(tid))
            } else if let Some(tid) = mv.after {
                ("after", Some(tid))
            } else {
                return (
                    "move",
                    Err(AgentError::invalid_args(
                        "请指定 --top、--bottom、--before <id> 或 --after <id>",
                    )),
                );
            };
            (
                "move",
                agent::execute_tool(
                    paths,
                    "hd2mm_move_mod",
                    &json!({
                        "mod_id": mv.mod_id,
                        "position": position,
                        "target_id": target_id,
                        "deploy": mv.deploy
                    }),
                ),
            )
        }
        Commands::Lock { mod_ids } => (
            "lock",
            agent::execute_tool(
                paths,
                "hd2mm_manage_locks",
                &json!({ "action": "lock", "mod_ids": mod_ids }),
            ),
        ),
        Commands::Unlock { mod_ids } => (
            "unlock",
            agent::execute_tool(
                paths,
                "hd2mm_manage_locks",
                &json!({ "action": "unlock", "mod_ids": mod_ids }),
            ),
        ),
        Commands::Group { action } => match action {
            GroupAction::List => (
                "group_list",
                agent::execute_tool(paths, "hd2mm_manage_groups", &json!({ "action": "list" })),
            ),
            GroupAction::Create { name, color } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "create", "name": name, "color": color }),
                ),
            ),
            GroupAction::Update {
                group_id,
                name,
                color,
                collapsed,
            } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({
                        "action": "update",
                        "group_id": group_id,
                        "name": name,
                        "color": color,
                        "collapsed": collapsed
                    }),
                ),
            ),
            GroupAction::Delete { group_id } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "delete", "group_id": group_id }),
                ),
            ),
            GroupAction::Assign { group_id, mod_ids } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "assign", "group_id": group_id, "mod_ids": mod_ids }),
                ),
            ),
            GroupAction::Unassign { mod_ids } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "unassign", "mod_ids": mod_ids }),
                ),
            ),
            GroupAction::Reorder { ordered_ids } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "reorder", "ordered_ids": ordered_ids }),
                ),
            ),
            GroupAction::SyncOrder { deploy } => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "sync_order", "deploy": deploy }),
                ),
            ),
            GroupAction::AutoCategorize => (
                "group",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_groups",
                    &json!({ "action": "auto_categorize" }),
                ),
            ),
        },
        Commands::Source { action } => match action {
            SourceAction::Get { mod_id } => (
                "source",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_local_source",
                    &json!({ "action": "get", "mod_id": mod_id }),
                ),
            ),
            SourceAction::Set {
                mod_id,
                path,
                pattern,
                auto_sync,
                sync_now,
                deploy,
            } => (
                "source",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_local_source",
                    &json!({
                        "action": "set",
                        "mod_id": mod_id,
                        "path": path,
                        "pattern": pattern,
                        "auto_sync": auto_sync,
                        "sync_now": sync_now,
                        "deploy": deploy
                    }),
                ),
            ),
            SourceAction::Clear { mod_id } => (
                "source",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_local_source",
                    &json!({ "action": "clear", "mod_id": mod_id }),
                ),
            ),
            SourceAction::Check { mod_id } => (
                "source_check",
                agent::execute_tool(
                    paths,
                    "hd2mm_manage_local_source",
                    &json!({ "action": "check", "mod_id": mod_id }),
                ),
            ),
            SourceAction::Sync {
                mod_id,
                all,
                deploy,
            } => {
                if all {
                    (
                        "source",
                        agent::execute_tool(
                            paths,
                            "hd2mm_manage_local_source",
                            &json!({ "action": "sync_all", "deploy": deploy }),
                        ),
                    )
                } else if let Some(mid) = mod_id {
                    (
                        "source",
                        agent::execute_tool(
                            paths,
                            "hd2mm_manage_local_source",
                            &json!({ "action": "sync", "mod_id": mid, "deploy": deploy }),
                        ),
                    )
                } else {
                    (
                        "source",
                        Err(AgentError::invalid_args(
                            "请提供 <mod_id> 或指定 --all",
                        )),
                    )
                }
            }
        },
        Commands::Deploy { dry_run } => (
            "deploy",
            agent::execute_tool(paths, "hd2mm_deploy", &json!({ "dry_run": dry_run })),
        ),
        Commands::Purge { dry_run } => (
            "purge",
            agent::execute_tool(paths, "hd2mm_purge", &json!({ "dry_run": dry_run })),
        ),
        Commands::Profile { action } => match action {
            ProfileAction::List => (
                "profile_list",
                agent::execute_tool(paths, "hd2mm_list_profiles", &json!({})),
            ),
            ProfileAction::Save { name, existing_id } => {
                if name.trim().is_empty() {
                    return (
                        "profile",
                        Err(AgentError::invalid_args("配装方案名称不能为空")),
                    );
                }
                (
                    "profile",
                    agent::with_agent_lock(paths, || {
                        let prof = profiles::save_profile(paths, &name, existing_id.as_deref())
                            .map_err(|e| {
                                if e.contains("不能为空") {
                                    AgentError::invalid_args(e)
                                } else {
                                    AgentError::internal(e)
                                }
                            })?;
                        serde_json::to_value(prof).map_err(|e| AgentError::internal(e.to_string()))
                    }),
                )
            }
            ProfileAction::Switch { profile_id, deploy } => (
                "profile",
                agent::execute_tool(
                    paths,
                    "hd2mm_switch_profile",
                    &json!({ "profile_id": profile_id, "deploy": deploy }),
                ),
            ),
            ProfileAction::Delete { profile_id } => (
                "profile",
                agent::with_agent_lock(paths, || {
                    if !profiles::list_profiles(paths)
                        .iter()
                        .any(|p| p.id == profile_id)
                    {
                        return Err(AgentError::not_found(format!(
                            "未找到配装方案：{profile_id}"
                        )));
                    }
                    profiles::delete_profile(paths, &profile_id).map_err(AgentError::internal)?;
                    Ok(json!({ "ok": true, "deleted_profile_id": profile_id }))
                }),
            ),
        },
        Commands::Loadout { action } => match action {
            LoadoutAction::Export => (
                "loadout",
                agent::execute_tool(paths, "hd2mm_export_loadout", &json!({})),
            ),
            LoadoutAction::Import { path, deploy } => {
                let res = (|| {
                    let raw = std::fs::read_to_string(&path).map_err(|e| {
                        if e.kind() == io::ErrorKind::NotFound {
                            AgentError::not_found(format!("未找到 loadout 文件：{path}"))
                        } else {
                            AgentError::internal(e.to_string())
                        }
                    })?;
                    let deploy_target = if deploy {
                        let d = config::load_install_dir(paths)
                            .filter(|p| p.is_dir())
                            .ok_or_else(|| {
                                AgentError::conflict(
                                    "未配置有效的 Helldivers 2 data 目录，已中止导入部署",
                                )
                            })?;
                        Some(d)
                    } else {
                        None
                    };
                    agent::with_agent_lock(paths, || {
                        let rep = profiles::import_loadout_json(paths, &raw)
                            .map_err(AgentError::invalid_args)?;
                        let mut out = serde_json::to_value(&rep)
                            .map_err(|e| AgentError::internal(e.to_string()))?;
                        if let Some(ref dir) = deploy_target {
                            let settings = config::load_settings(paths);
                            let dep = deploy::deploy(paths, dir, &settings.deploy_mode)
                                .map_err(AgentError::internal)?;
                            if let Some(obj) = out.as_object_mut() {
                                obj.insert(
                                    "deploy".to_string(),
                                    serde_json::to_value(dep)
                                        .map_err(|e| AgentError::internal(e.to_string()))?,
                                );
                            }
                        }
                        Ok(out)
                    })
                })();
                ("loadout", res)
            }
        },
        Commands::Export {
            mod_ids,
            dest,
            mode,
            payload,
        } => (
            "export",
            agent::execute_tool(
                paths,
                "hd2mm_export_mods",
                &json!({
                    "mod_ids": mod_ids,
                    "dest_path": dest,
                    "output_mode": mode,
                    "payload_mode": payload
                }),
            ),
        ),
        Commands::Config { action } => match action {
            ConfigAction::Get => {
                let settings = config::load_settings(paths);
                let install_dir = config::load_install_dir(paths);
                (
                    "config",
                    Ok(json!({
                        "base_dir": paths.base_dir.to_string_lossy(),
                        "install_dir": install_dir.map(|p| p.to_string_lossy().to_string()),
                        "settings": settings
                    })),
                )
            }
            ConfigAction::Set {
                install_dir,
                deploy_mode,
                duplicate_policy,
                github_mirror,
                language,
            } => {
                let res = (|| {
                    if install_dir.is_none()
                        && deploy_mode.is_none()
                        && duplicate_policy.is_none()
                        && github_mirror.is_none()
                        && language.is_none()
                    {
                        return Err(AgentError::invalid_args(
                            "请至少指定一个配置项（--install-dir / --deploy-mode / --duplicate-policy / --github-mirror / --language）",
                        ));
                    }
                    let validated_dir = if let Some(ref raw_dir) = install_dir {
                        let trimmed = raw_dir.trim();
                        if trimmed.is_empty() {
                            return Err(AgentError::invalid_args("install_dir 不能为空"));
                        }
                        let mut p = PathBuf::from(trimmed);
                        if p.join("data").is_dir()
                            && p.file_name()
                                .map(|n| !n.to_string_lossy().eq_ignore_ascii_case("data"))
                                .unwrap_or(true)
                        {
                            p = p.join("data");
                        }
                        if !p.is_dir() {
                            return Err(AgentError::not_found(format!(
                                "游戏目录不存在：{}",
                                p.display()
                            )));
                        }
                        let canon = safety::validate_game_data_dir(&p)
                            .map_err(AgentError::invalid_args)?;
                        Some(local_source::strip_verbatim_prefix(&canon))
                    } else {
                        None
                    };
                    if let Some(ref dm) = deploy_mode {
                        if !matches!(dm.as_str(), "auto" | "hardlink" | "copy") {
                            return Err(AgentError::invalid_args(format!(
                                "无效的 deploy_mode：{dm}（可选 auto / hardlink / copy）"
                            )));
                        }
                    }
                    if let Some(ref dp) = duplicate_policy {
                        if !matches!(dp.as_str(), "ask" | "overwrite" | "keep_both") {
                            return Err(AgentError::invalid_args(format!(
                                "无效的 duplicate_policy：{dp}（可选 ask / overwrite / keep_both）"
                            )));
                        }
                    }
                    let valid_mirror = if let Some(ref gm) = github_mirror {
                        let norm = crate::core::updater::normalize_mirror_setting(gm).ok_or_else(|| {
                            AgentError::invalid_args(format!(
                                "无效的 github_mirror：{gm}（可选 auto / direct / gh-proxy.com / ghfast.top / ghproxy.net / github.akams.cn 或公网 https:// 镜像前缀）"
                            ))
                        })?;
                        Some(norm)
                    } else {
                        None
                    };
                    if let Some(ref lang) = language {
                        if !matches!(lang.as_str(), "system" | "zh-CN" | "en-US") {
                            return Err(AgentError::invalid_args(format!(
                                "无效的 language：{lang}（可选 system / zh-CN / en-US）"
                            )));
                        }
                    }

                    agent::with_agent_lock(paths, || {
                        if let Some(ref dir) = validated_dir {
                            config::save_install_dir(paths, dir).map_err(AgentError::internal)?;
                        }
                        let mut s = config::load_settings(paths);
                        if let Some(ref dm) = deploy_mode {
                            s.deploy_mode = dm.clone();
                        }
                        if let Some(ref dp) = duplicate_policy {
                            s.duplicate_import_policy = dp.clone();
                        }
                        if let Some(ref gm) = valid_mirror {
                            s.github_mirror = gm.clone();
                        }
                        if let Some(ref lang) = language {
                            s.language = lang.clone();
                        }
                        config::save_settings(paths, &s).map_err(AgentError::internal)?;
                        Ok(json!({
                            "ok": true,
                            "install_dir": config::load_install_dir(paths).map(|p| p.to_string_lossy().to_string()),
                            "settings": s
                        }))
                    })
                })();
                ("config", res)
            }
        },
        Commands::Schema => ("schema", Ok(build_cli_schema())),
    }
}

fn build_cli_schema() -> Value {
    json!({
        "name": "hd2mm",
        "version": env!("CARGO_PKG_VERSION"),
        "entrypoint": "hd2mm --cli [GLOBAL_OPTIONS] <SUBCOMMAND>",
        "global_options": [
            { "flag": "--data-dir <PATH>", "description": "Override HD2MM data directory" },
            { "flag": "--format <json|compact|table>", "default": "json", "description": "Stdout format" },
            { "flag": "-q, --quiet", "description": "Suppress stdout on success (exit code only)" }
        ],
        "exit_codes": {
            "0": "OK",
            "1": "INTERNAL_ERROR",
            "2": "INVALID_ARGS",
            "3": "NOT_FOUND",
            "4": "CONFLICT"
        },
        "commands": [
            "status",
            "diff (alias: plan)",
            "list [--enabled|--disabled] [--group <g>] [--search <q>] [--updates-only]",
            "inspect <mod_id> (alias: show)",
            "conflicts [--mod <mod_id>]",
            "import <source...> [--on-duplicate keep_both|overwrite|fail | --overwrite] [--name <n>] [--category <c>] [--group <g>] [--enable] [--deploy] [--bind-source [--auto-sync]] [--dry-run]",
            "replace <mod_id> [source_path] [--enable] [--deploy] [--dry-run] (alias: update)",
            "remove <mod_id...> [--deploy] [--dry-run] (alias: delete)",
            "toggle (--enable|--disable) [--deploy] <mod_id...>",
            "meta set <mod_id> [--name] [--author] [--link] [--category] [--desc]",
            "options list <mod_id> | options select <mod_id> [choice_id...] [--select <id>...] [--deselect <id>...] [--deploy]",
            "reorder <mod_id...> [--deploy]",
            "move <mod_id> (--top|--bottom|--before <id>|--after <id>) [--deploy]",
            "lock <mod_id...> | unlock <mod_id...>",
            "group <list|create|update|delete|assign|unassign|reorder|sync-order|auto-categorize>",
            "source <get|set|clear|check|sync>",
            "deploy [--dry-run] | purge [--dry-run]",
            "profile <list|save|switch|delete>",
            "loadout <export|import>",
            "export <mod_id...> --dest <path> [--mode ...] [--payload ...]",
            "config <get|set>",
            "schema"
        ],
        "mcp_tools": agent::mcp_tool_definitions()
    })
}

fn format_output(cmd_tag: &str, val: &Value, format: OutputFormat) -> String {
    match format {
        OutputFormat::Json => serde_json::to_string_pretty(val).unwrap_or_default(),
        OutputFormat::Compact => serde_json::to_string(val).unwrap_or_default(),
        OutputFormat::Table => format_table(cmd_tag, val),
    }
}

fn render_rows(headers: &[&str], rows: &[Vec<String>]) -> String {
    let mut widths: Vec<usize> = headers.iter().map(|h| h.chars().count()).collect();
    for row in rows {
        for (i, cell) in row.iter().enumerate() {
            if i < widths.len() {
                widths[i] = widths[i].max(cell.chars().count().min(48));
            }
        }
    }
    let pad = |s: &str, w: usize| -> String {
        let truncated: String = if s.chars().count() > 48 {
            format!("{}…", s.chars().take(47).collect::<String>())
        } else {
            s.to_string()
        };
        let len = truncated.chars().count();
        format!("{truncated}{}", " ".repeat(w.saturating_sub(len)))
    };

    let mut lines = Vec::with_capacity(rows.len() + 2);
    lines.push(
        headers
            .iter()
            .enumerate()
            .map(|(i, h)| pad(h, widths[i]))
            .collect::<Vec<_>>()
            .join("  "),
    );
    lines.push(
        widths
            .iter()
            .map(|&w| "-".repeat(w))
            .collect::<Vec<_>>()
            .join("  "),
    );
    for row in rows {
        lines.push(
            row.iter()
                .enumerate()
                .map(|(i, c)| pad(c, widths.get(i).copied().unwrap_or(0)))
                .collect::<Vec<_>>()
                .join("  "),
        );
    }
    lines.join("\n")
}

fn format_table(cmd_tag: &str, val: &Value) -> String {
    match cmd_tag {
        "list" => {
            let Some(arr) = val.as_array() else {
                return serde_json::to_string_pretty(val).unwrap_or_default();
            };
            let rows: Vec<Vec<String>> = arr
                .iter()
                .map(|m| {
                    let enabled = if m.get("enabled").and_then(|v| v.as_bool()).unwrap_or(false) {
                        "ON"
                    } else {
                        "off"
                    };
                    let order = m.get("order").and_then(|v| v.as_i64()).unwrap_or(0);
                    let id = m.get("id").and_then(|v| v.as_str()).unwrap_or("");
                    let name = m.get("name").and_then(|v| v.as_str()).unwrap_or("");
                    let cat = m.get("category").and_then(|v| v.as_str()).unwrap_or("-");
                    let src_state = m
                        .get("local_source_status")
                        .and_then(|s| s.get("state"))
                        .and_then(|v| v.as_str())
                        .unwrap_or("-");
                    vec![
                        order.to_string(),
                        enabled.to_string(),
                        id.to_string(),
                        name.to_string(),
                        if cat.is_empty() { "-".into() } else { cat.into() },
                        src_state.to_string(),
                    ]
                })
                .collect();
            render_rows(&["ORDER", "STATE", "ID", "NAME", "CATEGORY", "SOURCE"], &rows)
        }
        "diff" => {
            let Some(arr) = val.get("files").and_then(|v| v.as_array()) else {
                return serde_json::to_string_pretty(val).unwrap_or_default();
            };
            let state = val
                .get("diff")
                .and_then(|d| d.get("state"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let rows: Vec<Vec<String>> = arr
                .iter()
                .map(|f| {
                    vec![
                        f.get("target_name").and_then(|v| v.as_str()).unwrap_or("").into(),
                        f.get("mod_id").and_then(|v| v.as_str()).unwrap_or("").into(),
                        f.get("patch_number").and_then(|v| v.as_u64()).unwrap_or(0).to_string(),
                        f.get("size").and_then(|v| v.as_u64()).unwrap_or(0).to_string(),
                    ]
                })
                .collect();
            format!(
                "sync_state: {state} ({} files)\n{}",
                rows.len(),
                render_rows(&["TARGET", "MOD_ID", "PATCH", "BYTES"], &rows)
            )
        }
        "conflicts" => {
            let Some(arr) = val.as_array() else {
                return serde_json::to_string_pretty(val).unwrap_or_default();
            };
            let rows: Vec<Vec<String>> = arr
                .iter()
                .map(|c| {
                    let hash = c.get("archive_hash").and_then(|v| v.as_str()).unwrap_or("");
                    let chain = c
                        .get("entries")
                        .and_then(|v| v.as_array())
                        .map(|es| {
                            es.iter()
                                .map(|e| {
                                    format!(
                                        "{}(p{})",
                                        e.get("mod_id").and_then(|v| v.as_str()).unwrap_or(""),
                                        e.get("patch_number").and_then(|v| v.as_u64()).unwrap_or(0)
                                    )
                                })
                                .collect::<Vec<_>>()
                                .join(" -> ")
                        })
                        .unwrap_or_default();
                    vec![hash.to_string(), chain]
                })
                .collect();
            render_rows(&["ARCHIVE_HASH", "LOAD_CHAIN"], &rows)
        }
        "profile_list" => {
            let Some(arr) = val.as_array() else {
                return serde_json::to_string_pretty(val).unwrap_or_default();
            };
            let rows: Vec<Vec<String>> = arr
                .iter()
                .map(|p| {
                    vec![
                        p.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                        p.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
                        p.get("enabled_count").and_then(|v| v.as_u64()).unwrap_or(0).to_string(),
                        p.get("updated_at").and_then(|v| v.as_str()).unwrap_or("-").into(),
                    ]
                })
                .collect();
            render_rows(&["ID", "NAME", "ENABLED", "UPDATED_AT"], &rows)
        }
        "status" => {
            let diff_state = val
                .get("diff")
                .and_then(|d| d.get("state"))
                .and_then(|v| v.as_str())
                .unwrap_or("unknown");
            let rows = vec![
                vec![
                    "base_dir".into(),
                    val.get("base_dir").and_then(|v| v.as_str()).unwrap_or("-").into(),
                ],
                vec![
                    "install_dir".into(),
                    val.get("install_dir").and_then(|v| v.as_str()).unwrap_or("(unset)").into(),
                ],
                vec!["sync_state".into(), diff_state.into()],
                vec![
                    "mods".into(),
                    format!(
                        "{} enabled / {} total",
                        val.get("enabled_mod_count").and_then(|v| v.as_u64()).unwrap_or(0),
                        val.get("total_mod_count").and_then(|v| v.as_u64()).unwrap_or(0)
                    ),
                ],
                vec![
                    "patches".into(),
                    val.get("total_patch_files").and_then(|v| v.as_u64()).unwrap_or(0).to_string(),
                ],
                vec![
                    "conflicts".into(),
                    val.get("conflict_count").and_then(|v| v.as_u64()).unwrap_or(0).to_string(),
                ],
                vec![
                    "local_updates".into(),
                    val.get("local_updates_available")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        .to_string(),
                ],
            ];
            render_rows(&["KEY", "VALUE"], &rows)
        }
        "group_list" => {
            let Some(arr) = val.as_array() else {
                return serde_json::to_string_pretty(val).unwrap_or_default();
            };
            let rows: Vec<Vec<String>> = arr
                .iter()
                .map(|g| {
                    vec![
                        g.get("order").and_then(|v| v.as_i64()).unwrap_or(0).to_string(),
                        g.get("id").and_then(|v| v.as_str()).unwrap_or("").into(),
                        g.get("name").and_then(|v| v.as_str()).unwrap_or("").into(),
                        g.get("mod_ids")
                            .and_then(|v| v.as_array())
                            .map(|a| a.len())
                            .unwrap_or(0)
                            .to_string(),
                    ]
                })
                .collect();
            render_rows(&["ORDER", "ID", "NAME", "MODS"], &rows)
        }
        "source_check" => {
            let Some(arr) = val.get("items").and_then(|v| v.as_array()) else {
                return serde_json::to_string_pretty(val).unwrap_or_default();
            };
            let rows: Vec<Vec<String>> = arr
                .iter()
                .map(|it| {
                    vec![
                        it.get("mod_id").and_then(|v| v.as_str()).unwrap_or("").into(),
                        it.get("status")
                            .and_then(|s| s.get("state"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("-")
                            .into(),
                        it.get("status")
                            .and_then(|s| s.get("resolved_name"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("-")
                            .into(),
                        it.get("local_source")
                            .and_then(|s| s.get("auto_sync"))
                            .and_then(|v| v.as_bool())
                            .map(|b| if b { "auto" } else { "manual" })
                            .unwrap_or("-")
                            .into(),
                    ]
                })
                .collect();
            render_rows(&["MOD_ID", "STATUS", "CANDIDATE", "MODE"], &rows)
        }
        _ => serde_json::to_string_pretty(val).unwrap_or_default(),
    }
}
