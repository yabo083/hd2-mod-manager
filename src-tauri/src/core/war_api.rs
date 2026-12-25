use std::collections::HashMap;

use chrono::{DateTime, Local};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::core::paths::AppPaths;

const API_BASE: &str = "https://api.helldivers2.dev/api/v1";

#[derive(Debug, Serialize, Deserialize)]
struct WarCache {
    text: String,
    updated_at: String,
}

fn faction_zh(raw: &str) -> &'static str {
    match raw {
        "Humans" => "超级地球",
        "Automaton" => "机器人",
        "Terminids" => "虫族",
        "Illuminate" => "光能者",
        _ => "未知",
    }
}

pub fn load_cached_text(paths: &AppPaths) -> String {
    let Ok(raw) = std::fs::read_to_string(paths.war_status_cache_file()) else {
        return "正在获取超级地球战况...".to_string();
    };
    serde_json::from_str::<WarCache>(&raw)
        .ok()
        .map(|c| c.text)
        .filter(|s| !s.trim().is_empty())
        .unwrap_or_else(|| "暂无本地战况缓存".to_string())
}

pub async fn fetch_and_cache(paths: &AppPaths) -> Result<String, String> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?;

    let assignments: Value = client
        .get(format!("{API_BASE}/assignments"))
        .header("X-Super-Client", "HD2MM")
        .header("X-Super-Contact", "local-client")
        .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .error_for_status()
        .map_err(|e| e.to_string())?
        .json()
        .await
        .map_err(|e| e.to_string())?;

    let planets: Value = client
        .get(format!("{API_BASE}/planets"))
        .header("X-Super-Client", "HD2MM")
        .header("X-Super-Contact", "local-client")
        .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
        .send()
        .await
        .map_err(|e| e.to_string())?
        .json()
        .await
        .unwrap_or(Value::Array(Vec::new()));

    let mut planet_map: HashMap<i64, &Value> = HashMap::new();
    if let Some(arr) = planets.as_array() {
        for p in arr {
            if let Some(idx) = p.get("index").and_then(|v| v.as_i64()) {
                planet_map.insert(idx, p);
            }
        }
    }

    let text = format_assignments(assignments.as_array().map(Vec::as_slice).unwrap_or(&[]), &planet_map);
    let _ = std::fs::create_dir_all(&paths.base_dir);
    let cache = WarCache {
        text: text.clone(),
        updated_at: Local::now().to_rfc3339(),
    };
    if let Ok(json) = serde_json::to_string_pretty(&cache) {
        let _ = std::fs::write(paths.war_status_cache_file(), json);
    }
    Ok(text)
}

fn format_assignments(assignments: &[Value], planet_map: &HashMap<i64, &Value>) -> String {
    if assignments.is_empty() {
        return "暂无重要指令\n战况服务连接正常，当前未发布重要指令（MO）。".to_string();
    }

    let mut lines = Vec::new();
    for mo in assignments.iter().take(2) {
        let title = mo
            .get("title")
            .and_then(|v| v.as_str())
            .unwrap_or("重要指令")
            .trim();
        lines.push(title.to_string());
        if let Some(briefing) = mo.get("briefing").and_then(|v| v.as_str()) {
            let b = briefing.trim();
            if !b.is_empty() {
                lines.push(b.to_string());
            }
        }
        if let Some(tasks) = mo.get("tasks").and_then(|v| v.as_array()) {
            for task in tasks {
                let values = task.get("values").and_then(|v| v.as_array());
                let vtypes = task.get("valueTypes").and_then(|v| v.as_array());
                if let (Some(vs), Some(ts)) = (values, vtypes) {
                    for (v, t) in vs.iter().zip(ts.iter()) {
                        if t.as_i64() == Some(12) {
                            if let Some(pid) = v.as_i64() {
                                if let Some(p) = planet_map.get(&pid) {
                                    let pname = p
                                        .get("name")
                                        .and_then(|s| s.as_str())
                                        .unwrap_or("未知行星");
                                    if let Some(ev) = p.get("event").and_then(|e| e.as_object()) {
                                        let max_hp = ev
                                            .get("maxHealth")
                                            .and_then(|x| x.as_f64())
                                            .unwrap_or(1.0)
                                            .max(1.0);
                                        let hp = ev.get("health").and_then(|x| x.as_f64()).unwrap_or(0.0);
                                        let pct = ((1.0 - hp / max_hp) * 100.0).clamp(0.0, 100.0);
                                        let fac = faction_zh(
                                            ev.get("faction").and_then(|s| s.as_str()).unwrap_or(""),
                                        );
                                        lines.push(format!("{pname}：防守进度 {pct:.1}%，{fac}"));
                                    } else {
                                        let max_hp = p
                                            .get("maxHealth")
                                            .and_then(|x| x.as_f64())
                                            .unwrap_or(1.0)
                                            .max(1.0);
                                        let hp = p.get("health").and_then(|x| x.as_f64()).unwrap_or(0.0);
                                        let pct = ((1.0 - hp / max_hp) * 100.0).clamp(0.0, 100.0);
                                        let owner = faction_zh(
                                            p.get("currentOwner").and_then(|s| s.as_str()).unwrap_or(""),
                                        );
                                        if owner == "超级地球" {
                                            lines.push(format!("{pname}：已解放"));
                                        } else {
                                            lines.push(format!("{pname}：解放进度 {pct:.1}%，{owner}"));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if let Some(amt) = mo
            .get("reward")
            .and_then(|r| r.get("amount"))
            .and_then(|a| a.as_i64())
        {
            lines.push(format!("奖励：{amt} 枚奖章"));
        }
        if let Some(exp) = mo.get("expiration").and_then(|v| v.as_str()) {
            if let Ok(dt) = DateTime::parse_from_rfc3339(exp) {
                let local: DateTime<Local> = dt.with_timezone(&Local);
                lines.push(format!("截止：{}", local.format("%m-%d %H:%M")));
            }
        }
    }
    lines.join("\n")
}
