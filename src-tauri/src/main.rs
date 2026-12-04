// release 构建使用 Windows GUI 子系统，启动时不弹出控制台黑窗口；debug 保留控制台方便看日志
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod checks;
mod cleanup;

use std::os::windows::process::CommandExt;
use std::process::Command;

const CREATE_NO_WINDOW: u32 = 0x08000000;

// 检测与清理均在工作线程执行，避免阻塞 UI
#[tauri::command]
async fn run_checks() -> Vec<checks::CheckResult> {
    tauri::async_runtime::spawn_blocking(checks::run_all)
        .await
        .unwrap_or_default()
}

/// 全部检查项的静态元数据（启动时渲染骨架列表）
#[tauri::command]
async fn list_check_items() -> Vec<checks::CheckItemMeta> {
    tauri::async_runtime::spawn_blocking(checks::list_check_items)
        .await
        .unwrap_or_default()
}

/// 逐项执行单个检查，供前端做逐项检测动画
#[tauri::command]
async fn run_check(id: String) -> Option<checks::CheckResult> {
    tauri::async_runtime::spawn_blocking(move || checks::run_check(&id))
        .await
        .unwrap_or_default()
}

#[tauri::command]
async fn run_cleanup(ids: Vec<String>) -> Vec<cleanup::CleanResult> {
    tauri::async_runtime::spawn_blocking(move || cleanup::run(ids))
        .await
        .unwrap_or_default()
}

/// 在资源管理器中打开路径：目录直接打开，文件用 /select 定位。
/// explorer 即使成功也常返回非零退出码，因此只按 spawn 是否成功判断。
#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    let p = std::path::Path::new(&path);
    if !p.exists() {
        return Err(format!("路径不存在：{path}"));
    }
    let mut cmd = Command::new("explorer.exe");
    if p.is_dir() {
        cmd.arg(&path);
    } else {
        cmd.arg(format!("/select,{path}"));
    }
    cmd.creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("打开资源管理器失败：{e}"))?;
    Ok(())
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![
            run_checks,
            run_check,
            list_check_items,
            run_cleanup,
            open_path
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
