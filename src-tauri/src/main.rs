#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn attach_parent_console_if_needed() {
    // Allow interactive `--cli` output to appear in cmd/PowerShell even under `windows_subsystem = "windows"`.
    // When stdout is redirected to a pipe (e.g. MCP stdio or `| jq`), inherited handles already work cleanly.
    extern "system" {
        fn AttachConsole(dw_process_id: u32) -> i32;
    }
    const ATTACH_PARENT_PROCESS: u32 = u32::MAX;
    unsafe {
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

#[cfg(not(windows))]
fn attach_parent_console_if_needed() {}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(first) = args.first().map(String::as_str) {
        if first == "--mcp" {
            let paths = hd2mm_lib::core::paths::AppPaths::resolve_default();
            let _ = paths.ensure_runtime_dirs();
            hd2mm_lib::core::agent::run_mcp_server(&paths);
            return;
        }
        if first == "--cli" {
            attach_parent_console_if_needed();
            let paths = hd2mm_lib::core::paths::AppPaths::resolve_default();
            let _ = paths.ensure_runtime_dirs();
            let code = hd2mm_lib::core::agent::run_cli(&paths, &args[1..]);
            std::process::exit(code);
        }
    }
    hd2mm_lib::run()
}
