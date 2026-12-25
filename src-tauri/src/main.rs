#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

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
            let paths = hd2mm_lib::core::paths::AppPaths::resolve_default();
            let _ = paths.ensure_runtime_dirs();
            let code = hd2mm_lib::core::agent::run_cli(&paths, &args[1..]);
            std::process::exit(code);
        }
    }
    hd2mm_lib::run()
}
