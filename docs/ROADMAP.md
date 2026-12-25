# HD2MM v2.0 Roadmap & Architecture Specification

> 目标：将 **HD2MM** 打造成 2026 年最轻量、最优雅、**Agent-Native** 的《绝地潜兵2》桌面 Mod 工作台。

---

## 设计哲学

1. **零妥协的原生视觉质感**：基于 Windows 11 原生 WebView2（DirectWrite + DirectComposition GPU 合成）与可控半透明材质（Mica / Mica Alt / Acrylic / Solid），坚持 **曜石黑 / 象牙白单色极简 + 超级地球战术琥珀金（Super Earth Gold）** 视觉语言，克制动效与留白。
2. **两段式零拷贝架构**：导入完整复制到本地 `mods/` 隔离存储；部署到游戏 `data/` 优先采用 **NTFS 硬链接 + 增量 Diff**（0 字节写入、0 额外空间、毫秒级切换）。
3. **Human + Agent 双一等公民**：人类通过极简图形界面与 `Ctrl+K` 命令面板丝滑操作；AI Agent（Claude / Gemini / OMP / Cursor）通过原生 `--cli` JSON 接口与内置 Stdio `--mcp` Server 直接协作排障、排序与管理配装。
4. **完全向后兼容**：100% 兼容既有 `HD2MM` 目录数据结构（`config.yml`, `mod.yml`, `options.yml`, `mod_locks.yml`, `war_status_cache.json`），零迁移成本。

---

## v2.0 里程碑规划（Issues & PRs）

| Issue | 分支 | 主题 | 核心交付物 |
| :--- | :--- | :--- | :--- |
| **#1** | `docs/v2-roadmap` | 规划文档与架构契约 | `docs/ROADMAP.md` |
| **#2** | `feat/translucent-frontend-polish` | 半透明材质与前端质感精修 | Win11 Mica / Mica Alt / Acrylic / Solid 实时切换、表面透明度滑块、选中 Mod 封面氛围微光、`Ctrl+K` Raycast 全局命令面板、Mod 库列表/画廊双视图 |
| **#3** | `feat/profiles-and-crash-bisect` | 多配装秒切、声明式导出与二分法排错 | `profiles.json` 多套配装秒切、声明式 `loadout.json` 导出/导入、引导式二分法崩溃排查向导（`log₂(N)` 轮精准定位损坏 Mod） |
| **#4** | `feat/agent-native-cli-mcp` | Agent-Native CLI 与内置 MCP Server | 无头 `--cli` JSON 命令行、`hd2mm --mcp` 标准 JSON-RPC 2.0 Stdio MCP Server、设置页一键复制 MCP 客户端接入配置 |
| **#5** | `feat/github-auto-updater-ci` | GitHub CI/CD 与应用内自动更新 | `.github/workflows/ci.yml` + `release.yml` 自动构建发布、应用内 SemVer 更新检查、TitleBar 更新徽章与 Release Notes 弹窗 |

---

## 核心契约

### 1. 前端组件解耦契约
- 所有顶层页面必须使用统一的 `<PageShell>`（`src/components/layout/PageShell.tsx`）保持 `52px` 顶栏高度与一致边距；
- 禁用原生 `<select>` 与 `window.confirm()`，统一使用 Radix UI 原语与弹簧 `<Modal>`；
- 半透明材质必须响应 `prefers-reduced-transparency` 并在 `settings.yml` 持久化 `window_material` 与 `surface_opacity`。

### 2. Agent CLI / MCP 契约
- **CLI**：`hd2mm --cli <command>` 全部向 `stdout` 输出严格 JSON，错误写入 `stderr` 并以非 0 退出码结束，不拉起 GUI 窗口。
- **MCP**：`hd2mm --mcp` 在 `stdin/stdout` 运行标准 MCP JSON-RPC 2.0 服务（`protocolVersion: "2024-11-05"`），暴露工具：
  - `hd2mm_get_status`
  - `hd2mm_list_mods`
  - `hd2mm_get_conflicts`
  - `hd2mm_toggle_mods`
  - `hd2mm_reorder_mods`
  - `hd2mm_deploy`
  - `hd2mm_purge`
  - `hd2mm_list_profiles` / `hd2mm_switch_profile`
  - `hd2mm_export_loadout`

### 3. 自动更新契约
- 仅请求官方公开 GitHub Releases API（`repos/yabo083/hd2-mod-manager/releases/latest`），无任何遥测或私有追踪。
