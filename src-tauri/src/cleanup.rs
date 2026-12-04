//! 清理动作：对检测出的可清理项执行删除/清除。
//! 单项失败不中断整体，逐项返回 CleanResult。

use crate::checks::{chrome_running, chrome_user_data_dir, is_admin, run_cmd, tpm_claude_containers, AUTH_VARS};
use serde::Serialize;
use std::env;
use std::fs;
use std::path::PathBuf;
use winreg::enums::*;
use winreg::RegKey;

#[derive(Serialize, Clone, Debug)]
pub struct CleanResult {
    pub id: String,
    pub item: String,
    pub success: bool,
    pub message: String,
}

fn ok(id: &str, item: &str, message: impl Into<String>) -> CleanResult {
    CleanResult {
        id: id.to_string(),
        item: item.to_string(),
        success: true,
        message: message.into(),
    }
}

fn fail(id: &str, item: &str, message: impl Into<String>) -> CleanResult {
    CleanResult {
        id: id.to_string(),
        item: item.to_string(),
        success: false,
        message: message.into(),
    }
}

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(env::var(name).unwrap_or_default())
}

fn remove_dir(id: &str, item: &str, path: &PathBuf) -> CleanResult {
    if !path.exists() {
        return ok(id, item, "不存在，无需清理");
    }
    match fs::remove_dir_all(path) {
        Ok(_) => ok(id, item, format!("已删除目录 {}", path.display())),
        Err(e) => fail(id, item, format!("删除失败：{e}（请确认相关进程已退出）")),
    }
}

fn remove_file(id: &str, item: &str, path: &PathBuf) -> CleanResult {
    if !path.exists() {
        return ok(id, item, "不存在，无需清理");
    }
    match fs::remove_file(path) {
        Ok(_) => ok(id, item, format!("已删除文件 {}", path.display())),
        Err(e) => fail(id, item, format!("删除失败：{e}")),
    }
}

/// 删除 Run 键中含 Claude 的自启值，返回命中的值名
fn clean_run_entries() -> Result<Vec<String>, String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let run = hkcu
        .open_subkey_with_flags(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Run",
            KEY_READ | KEY_SET_VALUE,
        )
        .map_err(|e| format!("打开 Run 键失败：{e}"))?;
    let hits: Vec<String> = run
        .enum_values()
        .flatten()
        .filter(|(name, val)| {
            name.to_lowercase().contains("claude")
                || val.to_string().to_lowercase().contains("claude")
        })
        .map(|(name, _)| name)
        .collect();
    for name in &hits {
        run.delete_value(name).map_err(|e| format!("删除值 {name} 失败：{e}"))?;
    }
    Ok(hits)
}

/// 删除卸载注册表中 DisplayName 含 Claude 的子键
fn clean_uninstall_entries() -> Result<Vec<String>, String> {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let base_path = "Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall";
    let un = hkcu
        .open_subkey_with_flags(base_path, KEY_READ | KEY_WRITE)
        .map_err(|e| format!("打开卸载注册表失败：{e}"))?;
    let mut removed: Vec<String> = Vec::new();
    let subs: Vec<String> = un.enum_keys().flatten().collect();
    for sub in subs {
        let hit = un
            .open_subkey(&sub)
            .ok()
            .and_then(|k| k.get_value::<String, _>("DisplayName").ok())
            .map(|dn| dn.to_lowercase().contains("claude"))
            .unwrap_or(false);
        if hit {
            un.delete_subkey_all(&sub)
                .map_err(|e| format!("删除子键 {sub} 失败：{e}"))?;
            removed.push(sub);
        }
    }
    Ok(removed)
}

/// 从注册表删除指定环境变量名（用户级必做；管理员时同时清机器级）
fn clean_env_vars(id: &str, names: &[&str], label: &str) -> CleanResult {
    let mut removed: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();

    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    if let Ok(user_env) = hkcu.open_subkey_with_flags("Environment", KEY_READ | KEY_SET_VALUE) {
        for name in names {
            // 值名大小写需匹配，先枚举找到实际名字
            let actual: Option<String> = user_env
                .enum_values()
                .flatten()
                .map(|(n, _)| n)
                .find(|n| n.eq_ignore_ascii_case(name));
            if let Some(actual) = actual {
                match user_env.delete_value(&actual) {
                    Ok(_) => removed.push(format!("{actual}（用户级）")),
                    Err(e) => errors.push(format!("删除用户级 {actual} 失败：{e}")),
                }
            }
        }
    }

    if is_admin() {
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        const HKLM_ENV: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";
        if let Ok(machine_env) = hklm.open_subkey_with_flags(HKLM_ENV, KEY_READ | KEY_SET_VALUE) {
            for name in names {
                let actual: Option<String> = machine_env
                    .enum_values()
                    .flatten()
                    .map(|(n, _)| n)
                    .find(|n| n.eq_ignore_ascii_case(name));
                if let Some(actual) = actual {
                    match machine_env.delete_value(&actual) {
                        Ok(_) => removed.push(format!("{actual}（机器级）")),
                        Err(e) => errors.push(format!("删除机器级 {actual} 失败：{e}")),
                    }
                }
            }
        }
    }

    // 广播 WM_SETTINGCHANGE，通知系统环境变量已变更
    broadcast_env_change();

    if removed.is_empty() && errors.is_empty() {
        return ok(id, label, "注册表中未找到对应变量，无需清理（进程内的需重启程序后消失）");
    }
    let mut msg = String::new();
    if !removed.is_empty() {
        msg.push_str(&format!("已删除：{}", removed.join("，")));
    }
    if !errors.is_empty() {
        msg.push_str(&format!("；失败：{}", errors.join("，")));
    }
    msg.push_str("。已广播环境变更，已打开的程序需重启生效");
    if errors.is_empty() {
        ok(id, label, msg)
    } else {
        fail(id, label, msg)
    }
}

/// SendMessageTimeoutW 广播 WM_SETTINGCHANGE "Environment"
fn broadcast_env_change() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SendMessageTimeoutW, HWND_BROADCAST, SMTO_ABORTIFHUNG, WM_SETTINGCHANGE,
    };
    let env_wide: Vec<u16> = "Environment\0".encode_utf16().collect();
    unsafe {
        let mut result: usize = 0;
        SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            0,
            env_wide.as_ptr() as isize,
            SMTO_ABORTIFHUNG,
            5000,
            &mut result,
        );
    }
}

/// hosts：备份后移除含 anthropic/claude 的行
fn clean_hosts() -> Result<String, String> {
    let hosts = env_path("SystemRoot").join("System32\\drivers\\etc\\hosts");
    let content = fs::read_to_string(&hosts).map_err(|e| format!("读取 hosts 失败：{e}"))?;
    let backup = hosts.with_file_name("hosts.bak-claude-cleanup");
    fs::copy(&hosts, &backup).map_err(|e| format!("备份 hosts 失败（需管理员权限）：{e}"))?;
    let mut removed = 0usize;
    let kept: Vec<&str> = content
        .lines()
        .filter(|l| {
            let t = l.trim();
            let drop = !t.starts_with('#')
                && (t.to_lowercase().contains("anthropic") || t.to_lowercase().contains("claude"));
            if drop {
                removed += 1;
            }
            !drop
        })
        .collect();
    let mut new_content = kept.join("\r\n");
    new_content.push_str("\r\n");
    fs::write(&hosts, new_content).map_err(|e| format!("写回 hosts 失败（需管理员权限）：{e}"))?;
    Ok(format!(
        "已移除 {removed} 行，原文件已备份为 {}",
        backup.display()
    ))
}

/// TPM：删除全部 Claude-HwKey-* 容器
fn clean_tpm(user_scope: bool) -> Result<String, String> {
    let containers = tpm_claude_containers(user_scope)?;
    if containers.is_empty() {
        return Ok("未发现 Claude-HwKey-* 容器，无需清理".to_string());
    }
    let mut deleted: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    for c in &containers {
        let mut args: Vec<&str> = Vec::new();
        if user_scope {
            args.push("-user");
        }
        args.extend(["-csp", "Microsoft Platform Crypto Provider", "-delkey", c.as_str()]);
        match run_cmd("certutil.exe", &args) {
            Ok(out) => {
                let text = format!(
                    "{}{}",
                    String::from_utf8_lossy(&out.stdout),
                    String::from_utf8_lossy(&out.stderr)
                );
                if text.contains("completed successfully") {
                    deleted.push(c.clone());
                } else {
                    errors.push(format!("{c}（certutil 未成功，可能需管理员）"));
                }
            }
            Err(e) => errors.push(format!("{c}（{e}）")),
        }
    }
    let mut msg = String::new();
    if !deleted.is_empty() {
        msg.push_str(&format!("已删除容器：{}", deleted.join("，")));
    }
    if !errors.is_empty() {
        msg.push_str(&format!("；失败：{}", errors.join("，")));
    }
    if errors.is_empty() {
        Ok(msg)
    } else {
        Err(msg)
    }
}

/// 浏览器数据清理的前置闸门：Chrome 运行中时直接失败
fn ensure_chrome_closed(id: &str, item: &str) -> Result<(), CleanResult> {
    if chrome_running() {
        Err(fail(id, item, "检测到 chrome.exe 正在运行，请先关闭 Chrome 再清理浏览器数据"))
    } else {
        Ok(())
    }
}

/// 删除 profile 下指定目录（Chrome 已关闭的前提下）
fn remove_chrome_dir(id: &str, item: &str, path: &PathBuf) -> CleanResult {
    if !path.exists() {
        return ok(id, item, "目录不存在，无需清理");
    }
    match fs::remove_dir_all(path) {
        Ok(_) => ok(id, item, format!("已删除目录 {}", path.display())),
        Err(e) => fail(id, item, format!("删除失败（请确认 Chrome 已完全退出）：{e}")),
    }
}

/// 从 Cookies 库中删除 claude/anthropic 相关记录
fn clean_chrome_cookies(id: &str, item: &str, prof: &str) -> CleanResult {
    let db = chrome_user_data_dir().join(prof).join("Network").join("Cookies");
    if !db.exists() {
        return ok(id, item, "Cookies 数据库不存在，无需清理");
    }
    let conn = match rusqlite::Connection::open(&db) {
        Ok(c) => c,
        Err(e) => return fail(id, item, format!("打开 Cookies 数据库失败（文件可能被占用，请确认 Chrome 已关闭）：{e}")),
    };
    match conn.execute(
        "DELETE FROM cookies WHERE host_key LIKE '%claude%' OR host_key LIKE '%anthropic%'",
        [],
    ) {
        Ok(n) => {
            let _ = conn.execute_batch("VACUUM");
            ok(id, item, format!("已删除 {n} 条 claude/anthropic 相关 Cookie"))
        }
        Err(e) => fail(id, item, format!("删除失败（文件可能被占用）：{e}")),
    }
}

/// 删除 IndexedDB 下匹配 origin 的目录
fn clean_chrome_indexeddb(id: &str, item: &str, prof: &str) -> CleanResult {
    let dir = chrome_user_data_dir().join(prof).join("IndexedDB");
    if !dir.exists() {
        return ok(id, item, "目录不存在，无需清理");
    }
    let mut removed: Vec<String> = Vec::new();
    let mut errors: Vec<String> = Vec::new();
    if let Ok(rd) = fs::read_dir(&dir) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            let l = name.to_lowercase();
            if e.path().is_dir() && (l.contains("claude") || l.contains("anthropic")) {
                match fs::remove_dir_all(e.path()) {
                    Ok(_) => removed.push(name),
                    Err(err) => errors.push(format!("{name}（{err}）")),
                }
            }
        }
    }
    if removed.is_empty() && errors.is_empty() {
        ok(id, item, "无相关 origin 目录，无需清理")
    } else if errors.is_empty() {
        ok(id, item, format!("已删除 origin 目录：{}", removed.join("，")))
    } else {
        fail(id, item, format!(
            "已删除：{}；失败：{}",
            removed.join("，"),
            errors.join("，")
        ))
    }
}

/// 单个 id 的清理分发
fn clean_one(id: &str) -> CleanResult {
    let userprofile = env_path("USERPROFILE");
    let appdata_claude = env_path("APPDATA").join("Claude");

    match id {
        "local.appdata-claude" => {
            remove_dir(id, "应用数据 %APPDATA%\\Claude", &appdata_claude)
        }
        "local.local-claude" => remove_dir(
            id,
            "应用数据 %LOCALAPPDATA%\\Claude",
            &env_path("LOCALAPPDATA").join("Claude"),
        ),
        "local.claude-data" => remove_dir(
            id,
            "应用数据 %LOCALAPPDATA%\\Claude-Data",
            &env_path("LOCALAPPDATA").join("Claude-Data"),
        ),
        "local.user-claude" => {
            remove_dir(id, "用户配置 %USERPROFILE%\\.claude", &userprofile.join(".claude"))
        }
        "local.user-claude-json" => remove_file(
            id,
            "用户配置 %USERPROFILE%\\.claude.json",
            &userprofile.join(".claude.json"),
        ),
        "local.projects" => remove_dir(
            id,
            "会话转录 %USERPROFILE%\\.claude\\projects",
            &userprofile.join(".claude").join("projects"),
        ),
        "local.ant-did" => remove_file(
            id,
            "ant-did 安装标识",
            &env_path("LOCALAPPDATA").join("Claude-Data").join("ant-did"),
        ),
        "local.config-corrupt" => {
            let mut removed = 0usize;
            let mut errors: Vec<String> = Vec::new();
            if let Ok(rd) = fs::read_dir(&appdata_claude) {
                for e in rd.flatten() {
                    if e.file_name().to_string_lossy().starts_with("config.json.corrupt-") {
                        match fs::remove_file(e.path()) {
                            Ok(_) => removed += 1,
                            Err(err) => errors.push(err.to_string()),
                        }
                    }
                }
            }
            if errors.is_empty() {
                ok(id, "config.json.corrupt-* 残留", format!("已删除 {removed} 个残留文件"))
            } else {
                fail(id, "config.json.corrupt-* 残留",
                    format!("已删除 {removed} 个；失败：{}", errors.join("，")))
            }
        }
        "local.window-state" => remove_file(
            id,
            "window-state.json",
            &appdata_claude.join("window-state.json"),
        ),
        "local.cowork-service" => {
            // 先 stop 再 delete；stop 失败（服务未运行）不视为致命
            let _ = run_cmd("sc.exe", &["stop", "CoworkVMService"]);
            match run_cmd("sc.exe", &["delete", "CoworkVMService"]) {
                Ok(out) if out.status.success() => {
                    ok(id, "CoworkVMService 服务", "已执行 sc stop + sc delete")
                }
                Ok(out) => fail(id, "CoworkVMService 服务", format!(
                    "sc delete 失败（可能需管理员）：{}",
                    String::from_utf8_lossy(&out.stdout).trim()
                )),
                Err(e) => fail(id, "CoworkVMService 服务", format!("sc 执行失败：{e}")),
            }
        }
        "local.startup-task" => match run_cmd("schtasks.exe", &["/delete", "/tn", "ClaudeStartup", "/f"]) {
            Ok(out) if out.status.success() => {
                ok(id, "ClaudeStartup 计划任务", "已删除计划任务")
            }
            Ok(out) => fail(id, "ClaudeStartup 计划任务", format!(
                "删除失败：{}",
                String::from_utf8_lossy(&out.stdout).trim()
            )),
            Err(e) => fail(id, "ClaudeStartup 计划任务", format!("schtasks 执行失败：{e}")),
        },
        "local.policy-hkcu" => {
            let hkcu = RegKey::predef(HKEY_CURRENT_USER);
            match hkcu.delete_subkey_all("Software\\Policies\\Claude") {
                Ok(_) => ok(id, "注册表策略 HKCU:\\Software\\Policies\\Claude", "已删除"),
                Err(e) => fail(id, "注册表策略 HKCU:\\Software\\Policies\\Claude",
                    format!("删除失败：{e}")),
            }
        }
        "local.policy-hklm" => {
            let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
            match hklm.delete_subkey_all("SOFTWARE\\Policies\\Claude") {
                Ok(_) => ok(id, "注册表策略 HKLM:\\SOFTWARE\\Policies\\Claude", "已删除"),
                Err(e) => fail(id, "注册表策略 HKLM:\\SOFTWARE\\Policies\\Claude",
                    format!("删除失败（需管理员权限）：{e}")),
            }
        }
        "local.run-autostart" => match clean_run_entries() {
            Ok(hits) if hits.is_empty() => ok(id, "Run 自启项", "无 Claude 相关项，无需清理"),
            Ok(hits) => ok(id, "Run 自启项", format!("已删除自启值：{}", hits.join("，"))),
            Err(e) => fail(id, "Run 自启项", e),
        },
        "local.uninstall-entries" => match clean_uninstall_entries() {
            Ok(subs) if subs.is_empty() => {
                ok(id, "卸载注册表项（Squirrel 路线）", "无 Claude 相关项，无需清理")
            }
            Ok(subs) => ok(id, "卸载注册表项（Squirrel 路线）",
                format!("已删除注册表子键：{}", subs.join("，"))),
            Err(e) => fail(id, "卸载注册表项（Squirrel 路线）", e),
        },
        "id.tpm-machine" => match clean_tpm(false) {
            Ok(m) => ok(id, "TPM 密钥容器（机器级）", m),
            Err(m) => fail(id, "TPM 密钥容器（机器级）", m),
        },
        "id.tpm-user" => match clean_tpm(true) {
            Ok(m) => ok(id, "TPM 密钥容器（用户级）", m),
            Err(m) => fail(id, "TPM 密钥容器（用户级）", m),
        },
        "term.psreadline" => remove_file(
            id,
            "PSReadLine 历史",
            &env_path("APPDATA")
                .join("Microsoft\\Windows\\PowerShell\\PSReadLine\\ConsoleHost_history.txt"),
        ),
        "net.hosts" => match clean_hosts() {
            Ok(m) => ok(id, "hosts 含 anthropic/claude", m),
            Err(m) => fail(id, "hosts 含 anthropic/claude", m),
        },
        "env.auth" => clean_env_vars("env.auth", AUTH_VARS, "身份/端点变量"),
        "env.noproxy" => clean_env_vars("env.noproxy", &["NO_PROXY"], "NO_PROXY"),
        _ if id.starts_with("chrome.cookies.") => {
            let prof = id.trim_start_matches("chrome.cookies.");
            let item = format!("Cookies（{prof}）");
            if let Err(f) = ensure_chrome_closed(id, &item) {
                return f;
            }
            clean_chrome_cookies(id, &item, prof)
        }
        _ if id.starts_with("chrome.localstorage.") => {
            let prof = id.trim_start_matches("chrome.localstorage.");
            let item = format!("Local Storage（{prof}）");
            if let Err(f) = ensure_chrome_closed(id, &item) {
                return f;
            }
            let dir = chrome_user_data_dir().join(prof).join("Local Storage").join("leveldb");
            remove_chrome_dir(id, &item, &dir)
        }
        _ if id.starts_with("chrome.sessionstorage.") => {
            let prof = id.trim_start_matches("chrome.sessionstorage.");
            let item = format!("Session Storage（{prof}）");
            if let Err(f) = ensure_chrome_closed(id, &item) {
                return f;
            }
            let dir = chrome_user_data_dir().join(prof).join("Session Storage");
            remove_chrome_dir(id, &item, &dir)
        }
        _ if id.starts_with("chrome.indexeddb.") => {
            let prof = id.trim_start_matches("chrome.indexeddb.");
            let item = format!("IndexedDB（{prof}）");
            if let Err(f) = ensure_chrome_closed(id, &item) {
                return f;
            }
            clean_chrome_indexeddb(id, &item, prof)
        }
        _ if id.starts_with("local.msix.") => {
            // id 形如 local.msix.<包目录名>
            let name = id.trim_start_matches("local.msix.");
            let path = env_path("LOCALAPPDATA").join("Packages").join(name);
            remove_dir(id, &format!("MSIX 包目录 {name}"), &path)
        }
        _ => fail(id, id, "未知的清理项 id"),
    }
}

pub fn run(ids: Vec<String>) -> Vec<CleanResult> {
    ids.iter().map(|id| clean_one(id)).collect()
}
