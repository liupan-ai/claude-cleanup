//! 检测逻辑：逐条移植 Check-ClaudeCleanup.ps1 的只读检查项，并新增 Chrome 浏览器数据检测。
//! 约定：绝不输出任何密钥、token、环境变量值；环境变量只列名。
//!
//! 结构：all_checks() 返回全部检查项的（元数据, 执行函数）注册表。
//! - list_check_items() 只取元数据，供前端启动时渲染骨架列表（含动态项的廉价枚举：Chrome profile、MSIX 包名）
//! - run_check(id) 逐项执行，供前端做逐项检测动画
//! - run_all() 一次跑完（测试与兼容用）

use serde::Serialize;
use std::env;
use std::fs;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use winreg::enums::*;
use winreg::RegKey;

const CREATE_NO_WINDOW: u32 = 0x08000000;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub id: String,
    pub section: String,
    pub item: String,
    pub status: String, // OK / WARN / INFO / SKIP
    pub detail: String,
    pub cleanable: bool,
    /// 涉及的文件/目录绝对路径或注册表路径文本；环境变量类为 None
    pub path: Option<String>,
}

/// 检查项静态元数据：启动时即可展示骨架列表
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CheckItemMeta {
    pub id: String,
    pub section: String,
    pub item: String,
    /// 该类检查项是否支持清理（结果状态为 WARN 时才真正可勾选）
    pub cleanable: bool,
    pub path: Option<String>,
}

/// 检查执行函数：返回 (status, detail)
type CheckFn = Box<dyn Fn() -> (String, String) + Send>;

/// 隐藏控制台窗口地运行外部命令
pub fn run_cmd(program: &str, args: &[&str]) -> std::io::Result<Output> {
    Command::new(program)
        .args(args)
        .creation_flags(CREATE_NO_WINDOW)
        .output()
}

pub fn is_admin() -> bool {
    unsafe { windows_sys::Win32::UI::Shell::IsUserAnAdmin() != 0 }
}

fn env_path(name: &str) -> PathBuf {
    PathBuf::from(env::var(name).unwrap_or_default())
}

fn m(id: &str, section: &str, item: &str, cleanable: bool, path: Option<String>) -> CheckItemMeta {
    CheckItemMeta {
        id: id.to_string(),
        section: section.to_string(),
        item: item.to_string(),
        cleanable,
        path,
    }
}

fn ps(s: &str) -> Option<String> {
    Some(s.to_string())
}

fn pb(p: PathBuf) -> Option<String> {
    Some(p.to_string_lossy().to_string())
}

// ---------------- 全部检查项注册表 ----------------

pub fn all_checks() -> Vec<(CheckItemMeta, CheckFn)> {
    let mut v: Vec<(CheckItemMeta, CheckFn)> = Vec::new();
    let appdata_claude = env_path("APPDATA").join("Claude");
    let local_claude = env_path("LOCALAPPDATA").join("Claude");
    let claude_data = env_path("LOCALAPPDATA").join("Claude-Data");
    let userprofile = env_path("USERPROFILE");

    // ===== 前置 =====
    v.push((
        m("pre.admin", "前置", "管理员权限", false, None),
        Box::new(|| {
            if is_admin() {
                ("INFO".into(), "以管理员运行，覆盖机器级检查".into())
            } else {
                (
                    "INFO".into(),
                    "普通用户运行，机器级 TPM 密钥等项可能显示 SKIP".into(),
                )
            }
        }),
    ));
    v.push((
        m("pre.processes", "前置", "Claude 相关进程", false, None),
        Box::new(check_processes),
    ));

    // ===== 本机清理 =====
    let absent_items: Vec<(&str, &str, PathBuf, &str)> = vec![
        (
            "local.appdata-claude",
            "应用数据 %APPDATA%\\Claude",
            appdata_claude.clone(),
            "如已重装，此为新安装目录，请核对创建时间",
        ),
        (
            "local.local-claude",
            "应用数据 %LOCALAPPDATA%\\Claude",
            local_claude.clone(),
            "如已重装，此为新安装目录，请核对创建时间",
        ),
        (
            "local.claude-data",
            "应用数据 %LOCALAPPDATA%\\Claude-Data",
            claude_data.clone(),
            "如已重装，此为新安装目录，请核对创建时间",
        ),
        (
            "local.user-claude",
            "用户配置 %USERPROFILE%\\.claude",
            userprofile.join(".claude"),
            "如已重装使用，此为新配置，请逐项核对内容，不要整目录沿用旧配置",
        ),
        (
            "local.user-claude-json",
            "用户配置 %USERPROFILE%\\.claude.json",
            userprofile.join(".claude.json"),
            "",
        ),
        (
            "local.projects",
            "会话转录 %USERPROFILE%\\.claude\\projects",
            userprofile.join(".claude").join("projects"),
            "",
        ),
    ];
    for (id, item, path, note) in absent_items {
        let p = path.clone();
        let n = note.to_string();
        v.push((
            m(id, "本机清理", item, true, pb(path)),
            Box::new(move || test_absent(&p, &n)),
        ));
    }

    {
        let ant_did = claude_data.join("ant-did");
        let p = ant_did.clone();
        v.push((
            m("local.ant-did", "本机清理", "ant-did 安装标识", true, pb(ant_did)),
            Box::new(move || {
                if p.exists() {
                    let ct = fs::metadata(&p)
                        .and_then(|md| md.created())
                        .map(fmt_systemtime)
                        .unwrap_or_else(|_| "未知".to_string());
                    (
                        "WARN".into(),
                        format!("仍存在，创建时间：{ct}；清理后重装前应不存在，重装后应为新日期"),
                    )
                } else {
                    ("OK".into(), "不存在".into())
                }
            }),
        ));
    }
    {
        let dir = appdata_claude.clone();
        v.push((
            m(
                "local.userdata-children",
                "本机清理",
                "userData 子项一览（仅列名）",
                false,
                pb(appdata_claude.clone()),
            ),
            Box::new(move || {
                if !dir.exists() {
                    return ("OK".into(), "目录不存在".into());
                }
                let kids: Vec<String> = fs::read_dir(&dir)
                    .map(|rd| {
                        rd.flatten()
                            .take(25)
                            .map(|e| e.file_name().to_string_lossy().to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                ("INFO".into(), kids.join("，"))
            }),
        ));
    }
    {
        let log = appdata_claude.join("logs").join("main.log");
        let p = log.clone();
        v.push((
            m("local.main-log", "本机清理", "main.log", false, pb(log)),
            Box::new(move || {
                if !p.exists() {
                    return ("OK".into(), "不存在".into());
                }
                let lw = fs::metadata(&p)
                    .and_then(|md| md.modified())
                    .map(fmt_systemtime)
                    .unwrap_or_else(|_| "未知".to_string());
                (
                    "INFO".into(),
                    format!("存在，最后写入：{lw}（可用它核对 [bootPreconnect] 代理行是否全部走代理）"),
                )
            }),
        ));
    }
    {
        let dir = appdata_claude.clone();
        v.push((
            m(
                "local.config-corrupt",
                "本机清理",
                "config.json.corrupt-* 残留",
                true,
                pb(appdata_claude.clone()),
            ),
            Box::new(move || {
                let corrupt: Vec<_> = fs::read_dir(&dir)
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| {
                                e.file_name()
                                    .to_string_lossy()
                                    .starts_with("config.json.corrupt-")
                            })
                            .collect()
                    })
                    .unwrap_or_default();
                if corrupt.is_empty() {
                    ("OK".into(), "无残留".into())
                } else {
                    ("WARN".into(), format!("发现 {} 个", corrupt.len()))
                }
            }),
        ));
    }
    {
        let ws = appdata_claude.join("window-state.json");
        let p = ws.clone();
        v.push((
            m("local.window-state", "本机清理", "window-state.json", true, pb(ws)),
            Box::new(move || test_absent(&p, "")),
        ));
    }

    // MSIX 包目录：枚举是廉价操作，骨架列表与执行结果保持一致
    let pkg_root = env_path("LOCALAPPDATA").join("Packages");
    let pkgs = msix_claude_packages(&pkg_root);
    if pkgs.is_empty() {
        let root = pkg_root.clone();
        let exists = pkg_root.exists();
        v.push((
            m("local.msix", "本机清理", "MSIX 包目录", false, pb(pkg_root)),
            Box::new(move || {
                if exists {
                    ("OK".into(), "未发现 *Claude* 包目录".into())
                } else {
                    let _ = &root;
                    ("SKIP".into(), "Packages 目录不存在".into())
                }
            }),
        ));
    } else {
        for pkg in pkgs {
            let name = pkg
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let p = pkg.clone();
            v.push((
                m(
                    &format!("local.msix.{name}"),
                    "本机清理",
                    &format!("MSIX 包目录 {name}"),
                    true,
                    pb(pkg),
                ),
                Box::new(move || {
                    if !p.exists() {
                        return ("OK".into(), "不存在".into());
                    }
                    let mut detail = "仍存在".to_string();
                    // LocalCache / LocalState 内递归找第二个 ant-did（install_id）
                    for sub in ["LocalCache", "LocalState"] {
                        let sp = p.join(sub);
                        if sp.exists() && find_ant_did(&sp, 8) {
                            detail.push_str(&format!("；{sub} 内发现 ant-did（第二安装标识）"));
                        }
                    }
                    ("WARN".into(), detail)
                }),
            ));
        }
    }

    v.push((
        m("local.cowork-service", "本机清理", "CoworkVMService 服务", true, None),
        Box::new(check_cowork_service),
    ));
    v.push((
        m("local.startup-task", "本机清理", "ClaudeStartup 计划任务", true, None),
        Box::new(check_startup_task),
    ));
    v.push((
        m(
            "local.policy-hkcu",
            "本机清理",
            "注册表策略 HKCU:\\Software\\Policies\\Claude",
            true,
            ps("HKCU:\\Software\\Policies\\Claude"),
        ),
        Box::new(|| {
            if RegKey::predef(HKEY_CURRENT_USER)
                .open_subkey("Software\\Policies\\Claude")
                .is_ok()
            {
                ("WARN".into(), "仍存在".into())
            } else {
                ("OK".into(), "不存在".into())
            }
        }),
    ));
    v.push((
        m(
            "local.policy-hklm",
            "本机清理",
            "注册表策略 HKLM:\\SOFTWARE\\Policies\\Claude",
            true,
            ps("HKLM:\\SOFTWARE\\Policies\\Claude"),
        ),
        Box::new(|| {
            if RegKey::predef(HKEY_LOCAL_MACHINE)
                .open_subkey("SOFTWARE\\Policies\\Claude")
                .is_ok()
            {
                ("WARN".into(), "仍存在".into())
            } else {
                ("OK".into(), "不存在".into())
            }
        }),
    ));
    v.push((
        m(
            "local.run-autostart",
            "本机清理",
            "Run 自启项",
            true,
            ps("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Run"),
        ),
        Box::new(check_run_autostart),
    ));
    v.push((
        m(
            "local.uninstall-entries",
            "本机清理",
            "卸载注册表项（Squirrel 路线）",
            true,
            ps("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall"),
        ),
        Box::new(check_uninstall_entries),
    ));

    // ===== 身份凭据 =====
    v.push((
        m("id.computername", "身份凭据", "计算机名", false, None),
        Box::new(|| {
            let n = env::var("COMPUTERNAME").unwrap_or_else(|_| "未知".into());
            ("INFO".into(), format!("{n}（注册时会带上，宜为中性名）"))
        }),
    ));
    v.push((
        m("id.username", "身份凭据", "Windows 用户名", false, None),
        Box::new(|| {
            let n = env::var("USERNAME").unwrap_or_else(|_| "未知".into());
            (
                "INFO".into(),
                format!("{n}（会出现在工具调用路径里，含真实信息需换中性账户）"),
            )
        }),
    ));
    {
        let ssh = userprofile.join(".ssh");
        let p = ssh.clone();
        v.push((
            m("id.ssh-files", "身份凭据", ".ssh 目录文件（仅列名）", false, pb(ssh)),
            Box::new(move || {
                if !p.exists() {
                    return ("OK".into(), "不存在".into());
                }
                let keys: Vec<String> = fs::read_dir(&p)
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| e.path().is_file())
                            .map(|e| e.file_name().to_string_lossy().to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                ("INFO".into(), keys.join("，"))
            }),
        ));
    }
    {
        let kh = userprofile.join(".ssh").join("known_hosts");
        let p = kh.clone();
        v.push((
            m("id.known-hosts", "身份凭据", "known_hosts", false, pb(kh)),
            Box::new(move || {
                if !p.exists() {
                    return ("OK".into(), "不存在".into());
                }
                let lines = fs::read_to_string(&p).map(|s| s.lines().count()).unwrap_or(0);
                (
                    "INFO".into(),
                    format!("共 {lines} 行，请确认无旧 Claude 连过的主机"),
                )
            }),
        ));
    }
    v.push((
        m("id.git-identity", "身份凭据", "git 全局身份", false, None),
        Box::new(check_git_identity),
    ));
    v.push((
        m("id.tpm-machine", "身份凭据", "TPM 密钥容器（机器级）", true, None),
        Box::new(|| check_tpm(false)),
    ));
    v.push((
        m("id.tpm-user", "身份凭据", "TPM 密钥容器（用户级）", true, None),
        Box::new(|| check_tpm(true)),
    ));
    {
        let prot = env_path("APPDATA").join("Microsoft").join("Protect");
        let p = prot.clone();
        v.push((
            m("id.dpapi", "身份凭据", "DPAPI 主密钥目录", false, pb(prot)),
            Box::new(move || {
                if p.exists() {
                    (
                        "INFO".into(),
                        "存在是正常的，切勿删除（会影响其他应用）".into(),
                    )
                } else {
                    ("OK".into(), "不存在".into())
                }
            }),
        ));
    }

    // ===== 终端浏览器 =====
    {
        let hist = env_path("APPDATA")
            .join("Microsoft\\Windows\\PowerShell\\PSReadLine\\ConsoleHost_history.txt");
        let p = hist.clone();
        v.push((
            m("term.psreadline", "终端浏览器", "PSReadLine 历史", true, pb(hist)),
            Box::new(move || {
                if p.exists() {
                    let sz = fs::metadata(&p)
                        .map(|md| format!("{:.1}", md.len() as f64 / 1024.0))
                        .unwrap_or_else(|_| "?".into());
                    (
                        "WARN".into(),
                        format!("存在（约 {sz} KB，只报大小，不读内容；含 token 须清）"),
                    )
                } else {
                    ("OK".into(), "不存在".into())
                }
            }),
        ));
    }
    {
        let profile = userprofile
            .join("Documents\\WindowsPowerShell\\Microsoft.PowerShell_profile.ps1");
        let p = profile.clone();
        v.push((
            m("term.profile", "终端浏览器", "PowerShell profile", false, pb(profile)),
            Box::new(move || {
                if p.exists() {
                    (
                        "INFO".into(),
                        "存在，请确认无 Claude shell 集成残留".into(),
                    )
                } else {
                    ("OK".into(), "不存在".into())
                }
            }),
        ));
    }
    v.push((
        m(
            "term.clipboard",
            "终端浏览器",
            "剪贴板历史开关",
            false,
            ps("HKCU:\\Software\\Microsoft\\Clipboard"),
        ),
        Box::new(check_clipboard),
    ));
    {
        let dl = userprofile.join("Downloads");
        let p = dl.clone();
        v.push((
            m(
                "term.downloads",
                "终端浏览器",
                "Downloads 内含 claude 的文件",
                false,
                pb(dl),
            ),
            Box::new(move || {
                if !p.exists() {
                    return ("OK".into(), "目录不存在".into());
                }
                let hits: Vec<String> = fs::read_dir(&p)
                    .map(|rd| {
                        rd.flatten()
                            .filter(|e| {
                                e.path().is_file()
                                    && e.file_name()
                                        .to_string_lossy()
                                        .to_lowercase()
                                        .contains("claude")
                            })
                            .map(|e| e.file_name().to_string_lossy().to_string())
                            .collect()
                    })
                    .unwrap_or_default();
                if hits.is_empty() {
                    ("OK".into(), "无".into())
                } else {
                    ("INFO".into(), hits.join("，"))
                }
            }),
        ));
    }

    // ===== 浏览器数据（Chrome site data） =====
    let chrome_ud = chrome_user_data_dir();
    v.push((
        m("chrome.running", "浏览器数据", "Chrome 运行状态", false, None),
        Box::new(|| {
            if chrome_running() {
                (
                    "INFO".into(),
                    "chrome.exe 正在运行，清理浏览器数据前需先关闭 Chrome".into(),
                )
            } else {
                ("OK".into(), "未运行".into())
            }
        }),
    ));
    let profiles = chrome_profiles(&chrome_ud);
    if profiles.is_empty() {
        v.push((
            m("chrome.profiles", "浏览器数据", "Chrome 用户配置", false, pb(chrome_ud)),
            Box::new(|| ("SKIP".into(), "未安装 Chrome 或无用户配置文件".into())),
        ));
    } else {
        for prof_dir in profiles {
            let prof = prof_dir
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .to_string();
            let pd = prof_dir.clone();
            let prof_c = prof.clone();
            v.push((
                m(
                    &format!("chrome.cookies.{prof}"),
                    "浏览器数据",
                    &format!("Cookies（{prof}）"),
                    true,
                    pb(prof_dir.join("Network").join("Cookies")),
                ),
                Box::new(move || check_chrome_cookies(&prof_c, &pd)),
            ));
            let pd = prof_dir.clone();
            v.push((
                m(
                    &format!("chrome.localstorage.{prof}"),
                    "浏览器数据",
                    &format!("Local Storage（{prof}）"),
                    true,
                    pb(prof_dir.join("Local Storage").join("leveldb")),
                ),
                Box::new(move || check_chrome_local_storage(&pd)),
            ));
            let pd = prof_dir.clone();
            v.push((
                m(
                    &format!("chrome.sessionstorage.{prof}"),
                    "浏览器数据",
                    &format!("Session Storage（{prof}）"),
                    true,
                    pb(prof_dir.join("Session Storage")),
                ),
                Box::new(move || check_chrome_session_storage(&pd)),
            ));
            let pd = prof_dir.clone();
            v.push((
                m(
                    &format!("chrome.indexeddb.{prof}"),
                    "浏览器数据",
                    &format!("IndexedDB（{prof}）"),
                    true,
                    pb(prof_dir.join("IndexedDB")),
                ),
                Box::new(move || check_chrome_indexeddb(&pd)),
            ));
            let pd = prof_dir.clone();
            v.push((
                m(
                    &format!("chrome.serviceworker.{prof}"),
                    "浏览器数据",
                    &format!("Service Worker（{prof}）"),
                    false,
                    pb(prof_dir.join("Service Worker")),
                ),
                Box::new(move || check_chrome_service_worker(&pd)),
            ));
        }
    }

    // ===== WSL =====
    v.push((
        m("wsl.distros", "WSL", "已安装发行版", false, None),
        Box::new(check_wsl),
    ));

    // ===== 系统网络残留 =====
    {
        let hosts = env_path("SystemRoot").join("System32\\drivers\\etc\\hosts");
        let p = hosts.clone();
        v.push((
            m("net.hosts", "系统网络残留", "hosts 含 anthropic/claude", true, pb(hosts)),
            Box::new(move || check_hosts(&p)),
        ));
    }
    v.push((
        m(
            "net.proxy",
            "系统网络残留",
            "系统代理",
            false,
            ps("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings"),
        ),
        Box::new(check_system_proxy),
    ));
    v.push((
        m(
            "net.proxy-server",
            "系统网络残留",
            "系统代理服务器",
            false,
            ps("HKCU:\\Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings"),
        ),
        Box::new(check_proxy_server),
    ));
    v.push((
        m("net.adapters", "系统网络残留", "虚拟/代理网卡", false, None),
        Box::new(check_adapters),
    ));
    v.push((
        m(
            "net.timezone",
            "系统网络残留",
            "系统时区",
            false,
            ps("HKLM:\\SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation"),
        ),
        Box::new(|| {
            let tz = reg_read_string(
                &RegKey::predef(HKEY_LOCAL_MACHINE),
                "SYSTEM\\CurrentControlSet\\Control\\TimeZoneInformation",
                "TimeZoneKeyName",
            )
            .unwrap_or_else(|| "未知".into());
            ("INFO".into(), format!("{tz}（应与代理 IP 所在地一致）"))
        }),
    ));
    v.push((
        m(
            "net.locale",
            "系统网络残留",
            "区域语言与日历",
            false,
            ps("HKCU:\\Control Panel\\International"),
        ),
        Box::new(|| {
            let locale = reg_read_string(
                &RegKey::predef(HKEY_CURRENT_USER),
                "Control Panel\\International",
                "LocaleName",
            )
            .unwrap_or_else(|| "未知".into());
            (
                "INFO".into(),
                format!("{locale}（三者应与 IP 所在地一致）"),
            )
        }),
    ));
    v.push((
        m(
            "net.location",
            "系统网络残留",
            "位置服务总开关",
            false,
            ps("HKLM:\\SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location"),
        ),
        Box::new(|| {
            match reg_read_string(
                &RegKey::predef(HKEY_LOCAL_MACHINE),
                "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\CapabilityAccessManager\\ConsentStore\\location",
                "Value",
            ) {
                Some(val) => ("INFO".into(), format!("{val}（Deny 更稳妥）")),
                None => ("SKIP".into(), "读取失败".into()),
            }
        }),
    ));

    // ===== 环境变量（用户级注册表 + 机器级注册表 + 进程，三处并查；只列名不列值） =====
    v.push((
        m("env.auth", "环境变量", "身份/端点变量", true, None),
        Box::new(|| {
            let scopes = collect_env_scopes();
            let set = scopes.names_in(AUTH_VARS);
            if set.is_empty() {
                ("OK".into(), "均未设置".into())
            } else {
                (
                    "WARN".into(),
                    format!("仍设置（仅列名，值已隐藏）：{}，须清除", set.join("，")),
                )
            }
        }),
    ));
    v.push((
        m("env.ca", "环境变量", "证书变量", false, None),
        Box::new(|| {
            let scopes = collect_env_scopes();
            let set = scopes.names_in(CA_VARS);
            if set.is_empty() {
                ("OK".into(), "均未设置".into())
            } else {
                ("INFO".into(), format!("已设置（仅列名）：{}", set.join("，")))
            }
        }),
    ));
    v.push((
        m("env.otel", "环境变量", "OTel 变量", false, None),
        Box::new(|| {
            let scopes = collect_env_scopes();
            let set = scopes.names_in(OTEL_VARS);
            if set.is_empty() {
                ("OK".into(), "均未设置".into())
            } else {
                ("INFO".into(), format!("已设置（仅列名）：{}", set.join("，")))
            }
        }),
    ));
    v.push((
        m(
            "env.extra",
            "环境变量",
            "其他 ANTHROPIC_/CLAUDE_CODE_ 变量",
            false,
            None,
        ),
        Box::new(|| {
            let scopes = collect_env_scopes();
            let mut all: Vec<String> = Vec::new();
            for n in scopes
                .user
                .iter()
                .chain(scopes.machine.iter())
                .chain(scopes.process.iter())
            {
                let u = n.to_uppercase();
                if (u.starts_with("ANTHROPIC_") || u.starts_with("CLAUDE_CODE_"))
                    && !PROXY_VARS.iter().any(|x| x.eq_ignore_ascii_case(&u))
                    && !AUTH_VARS.iter().any(|x| x.eq_ignore_ascii_case(&u))
                    && !CA_VARS.iter().any(|x| x.eq_ignore_ascii_case(&u))
                    && !all.contains(&u)
                {
                    all.push(u);
                }
            }
            if all.is_empty() {
                ("OK".into(), "无".into())
            } else {
                ("INFO".into(), format!("仅列名：{}", all.join("，")))
            }
        }),
    ));
    v.push((
        m("env.noproxy", "环境变量", "NO_PROXY", true, None),
        Box::new(check_noproxy),
    ));

    v
}

/// 全部检查项元数据（含 Chrome profile / MSIX 包等动态项的廉价枚举）
pub fn list_check_items() -> Vec<CheckItemMeta> {
    all_checks().into_iter().map(|(meta, _)| meta).collect()
}

/// 执行单个检查项；结果中的 cleanable = 元数据支持清理 && 状态为 WARN
pub fn run_check(id: &str) -> Option<CheckResult> {
    all_checks()
        .into_iter()
        .find(|(meta, _)| meta.id == id)
        .map(|(meta, f)| {
            let (status, detail) = f();
            CheckResult {
                cleanable: meta.cleanable && status == "WARN",
                id: meta.id,
                section: meta.section,
                item: meta.item,
                status,
                detail,
                path: meta.path,
            }
        })
}

/// 一次跑完全部检查（测试与兼容用）
pub fn run_all() -> Vec<CheckResult> {
    all_checks()
        .into_iter()
        .map(|(meta, f)| {
            let (status, detail) = f();
            CheckResult {
                cleanable: meta.cleanable && status == "WARN",
                id: meta.id,
                section: meta.section,
                item: meta.item,
                status,
                detail,
                path: meta.path,
            }
        })
        .collect()
}

// ---------------- 各检查项实现 ----------------

/// 对应脚本中的 Test-Absent
fn test_absent(path: &Path, note: &str) -> (String, String) {
    if path.exists() {
        let mut d = "仍存在".to_string();
        if !note.is_empty() {
            d.push_str("；");
            d.push_str(note);
        }
        ("WARN".into(), d)
    } else {
        ("OK".into(), "不存在".into())
    }
}

fn check_processes() -> (String, String) {
    match run_cmd("tasklist.exe", &["/FO", "CSV", "/NH"]) {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            let mut names: Vec<String> = Vec::new();
            for line in text.lines() {
                let name = line.split('"').nth(1).unwrap_or("").to_lowercase();
                // 排除本工具自身进程（claude-cleanup / claude_cleanup）
                if (name.starts_with("claude") || name == "cowork-svc.exe")
                    && !name.starts_with("claude-cleanup")
                    && !name.starts_with("claude_cleanup")
                    && !names.contains(&name)
                {
                    names.push(name);
                }
            }
            if names.is_empty() {
                ("OK".into(), "未运行".into())
            } else {
                (
                    "WARN".into(),
                    format!("正在运行：{}，清理前请先退出", names.join("，")),
                )
            }
        }
        Err(_) => ("SKIP".into(), "tasklist 枚举失败".into()),
    }
}

fn msix_claude_packages(pkg_root: &Path) -> Vec<PathBuf> {
    let mut pkgs: Vec<PathBuf> = fs::read_dir(pkg_root)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_dir()
                        && p.file_name()
                            .map(|n| n.to_string_lossy().to_lowercase().contains("claude"))
                            .unwrap_or(false)
                })
                .collect()
        })
        .unwrap_or_default();
    pkgs.sort();
    pkgs
}

fn check_cowork_service() -> (String, String) {
    match run_cmd("sc.exe", &["query", "CoworkVMService"]) {
        Ok(out) => {
            let text = String::from_utf8_lossy(&out.stdout);
            if text.contains("SERVICE_NAME") || text.contains("STATE") {
                let state = text
                    .lines()
                    .find(|l| l.contains("STATE"))
                    .map(|l| l.trim().to_string())
                    .unwrap_or_else(|| "未知".to_string());
                (
                    "WARN".into(),
                    format!("仍存在，{state}（清理应 sc delete 掉）"),
                )
            } else {
                ("OK".into(), "不存在".into())
            }
        }
        Err(_) => ("SKIP".into(), "sc query 执行失败".into()),
    }
}

fn check_startup_task() -> (String, String) {
    match run_cmd("schtasks.exe", &["/query", "/tn", "ClaudeStartup"]) {
        Ok(out) if out.status.success() => ("WARN".into(), "仍存在".into()),
        Ok(_) => ("OK".into(), "不存在".into()),
        Err(_) => ("SKIP".into(), "schtasks 执行失败".into()),
    }
}

fn check_run_autostart() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Run") {
        Ok(run) => {
            let hits: Vec<String> = run
                .enum_values()
                .flatten()
                .filter(|(name, val)| {
                    name.to_lowercase().contains("claude")
                        || val.to_string().to_lowercase().contains("claude")
                })
                .map(|(name, _)| name)
                .collect();
            if hits.is_empty() {
                ("OK".into(), "无 Claude 相关".into())
            } else {
                (
                    "WARN".into(),
                    format!("含 Claude：{}", hits.join("，")),
                )
            }
        }
        Err(_) => ("SKIP".into(), "读取失败".into()),
    }
}

fn check_uninstall_entries() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall") {
        Ok(un) => {
            let mut names: Vec<String> = Vec::new();
            for sub in un.enum_keys().flatten() {
                if let Ok(k) = un.open_subkey(&sub) {
                    if let Ok(dn) = k.get_value::<String, _>("DisplayName") {
                        if dn.to_lowercase().contains("claude") {
                            names.push(dn);
                        }
                    }
                }
            }
            if names.is_empty() {
                ("OK".into(), "无".into())
            } else {
                ("WARN".into(), format!("仍存在：{}", names.join("，")))
            }
        }
        Err(_) => ("SKIP".into(), "读取失败".into()),
    }
}

fn check_git_identity() -> (String, String) {
    match run_cmd("git.exe", &["config", "--global", "user.name"]) {
        Ok(_) => {
            let gn = git_global("user.name");
            let ge = git_global("user.email");
            (
                "INFO".into(),
                format!("user.name={gn}，user.email={ge}（应为新/中性身份）"),
            )
        }
        Err(_) => ("SKIP".into(), "未安装 git".into()),
    }
}

fn check_tpm(user_scope: bool) -> (String, String) {
    match tpm_claude_containers(user_scope) {
        Ok(hw) if hw.is_empty() => ("OK".into(), "未发现 Claude-HwKey-* 容器".into()),
        Ok(hw) => (
            "WARN".into(),
            format!("发现 Claude-HwKey-* 容器：{}（可用本工具删除）", hw.join("；")),
        ),
        Err(e) => ("SKIP".into(), e),
    }
}

fn check_clipboard() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match reg_read_dword(&hkcu, "Software\\Microsoft\\Clipboard", "EnableClipboardHistory") {
        Some(1) => ("INFO".into(), "已开启（Win+V → 全部清除）".into()),
        Some(_) => ("OK".into(), "未开启".into()),
        None => {
            if hkcu.open_subkey("Software\\Microsoft\\Clipboard").is_ok() {
                ("OK".into(), "未开启".into())
            } else {
                ("SKIP".into(), "读取失败".into())
            }
        }
    }
}

fn check_wsl() -> (String, String) {
    match run_cmd("wsl.exe", &["-l", "-v"]) {
        Ok(out) => {
            // wsl.exe 输出为 UTF-16LE，直接按 UTF-16 解码
            let bytes = &out.stdout;
            let wide: Vec<u16> = bytes
                .chunks_exact(2)
                .map(|c| u16::from_le_bytes([c[0], c[1]]))
                .collect();
            let text = String::from_utf16_lossy(&wide).replace('\0', "");
            let no_distros = text.contains("no installed distributions")
                || text.contains("没有已安装的分发")
                // 无发行版时部分版本会打印用法帮助
                || (text.contains("--install") && text.contains("--list"));
            if no_distros || text.trim().is_empty() {
                ("OK".into(), "无发行版".into())
            } else {
                let lines: Vec<&str> = text
                    .lines()
                    .map(|l| l.trim())
                    .filter(|l| !l.is_empty())
                    .skip(1)
                    .collect();
                if lines.is_empty() {
                    ("OK".into(), "无发行版".into())
                } else {
                    ("INFO".into(), lines.join(" | "))
                }
            }
        }
        Err(_) => ("SKIP".into(), "未安装 wsl".into()),
    }
}

fn check_hosts(hosts: &Path) -> (String, String) {
    if !hosts.exists() {
        return ("SKIP".into(), "不存在".into());
    }
    let content = fs::read_to_string(hosts).unwrap_or_default();
    let hits: Vec<String> = content
        .lines()
        .map(|l| l.trim())
        .filter(|l| {
            !l.starts_with('#')
                && (l.to_lowercase().contains("anthropic") || l.to_lowercase().contains("claude"))
        })
        .take(20)
        .map(|l| l.to_string())
        .collect();
    if hits.is_empty() {
        ("OK".into(), "无".into())
    } else {
        ("WARN".into(), hits.join("；"))
    }
}

fn check_system_proxy() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings") {
        Ok(ips) => {
            let enable: u32 = ips.get_value("ProxyEnable").unwrap_or(0);
            if enable == 1 {
                let pac = if ips.get_value::<String, _>("AutoConfigURL").is_ok() {
                    "已设置 PAC"
                } else {
                    "未设置 PAC"
                };
                ("INFO".into(), format!("已开启，{pac}"))
            } else {
                ("INFO".into(), "未开启".into())
            }
        }
        Err(_) => ("SKIP".into(), "读取失败".into()),
    }
}

fn check_proxy_server() -> (String, String) {
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    match hkcu.open_subkey("Software\\Microsoft\\Windows\\CurrentVersion\\Internet Settings") {
        Ok(ips) => {
            let enable: u32 = ips.get_value("ProxyEnable").unwrap_or(0);
            if enable != 1 {
                return ("OK".into(), "系统代理未开启".into());
            }
            match ips.get_value::<String, _>("ProxyServer") {
                Ok(server) => {
                    // 抹去 @ 前可能存在的凭据
                    let masked = match server.split_once('@') {
                        Some((_, rest)) => format!("***@{rest}"),
                        None => server,
                    };
                    ("INFO".into(), format!("{masked}（已抹去可能凭据）"))
                }
                Err(_) => ("OK".into(), "未设置代理服务器".into()),
            }
        }
        Err(_) => ("SKIP".into(), "读取失败".into()),
    }
}

fn check_adapters() -> (String, String) {
    match run_cmd(
        "powershell.exe",
        &[
            "-NoProfile",
            "-Command",
            "Get-NetAdapter | Where-Object { $_.InterfaceDescription -match 'TUN|TAP|VPN|WireGuard|Mihomo|Clash|OpenVPN|ZeroTier|Tailscale' } | Select-Object -ExpandProperty Name",
        ],
    ) {
        Ok(out) if out.status.success() => {
            let text = String::from_utf8_lossy(&out.stdout);
            let names: Vec<&str> = text
                .lines()
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect();
            if names.is_empty() {
                ("OK".into(), "未发现常见虚拟/代理网卡".into())
            } else {
                ("INFO".into(), names.join("；"))
            }
        }
        _ => ("SKIP".into(), "枚举失败（可能需管理员）".into()),
    }
}

fn check_noproxy() -> (String, String) {
    // 需看值是否含 anthropic/claude，但值绝不外显
    let np_user = env_value("user", "NO_PROXY");
    let np_machine = env_value("machine", "NO_PROXY");
    let np_process = env_value("process", "NO_PROXY");
    let has_np = np_user.is_some() || np_machine.is_some() || np_process.is_some();
    if !has_np {
        return ("OK".into(), "未设置".into());
    }
    let hit = [&np_user, &np_machine, &np_process].iter().any(|v| {
        v.as_deref()
            .map(|s| {
                let l = s.to_lowercase();
                l.contains("anthropic") || l.contains("claude")
            })
            .unwrap_or(false)
    });
    if hit {
        (
            "WARN".into(),
            "含 anthropic/claude 域名，会直连，必须删（值已隐藏不显示）".into(),
        )
    } else {
        (
            "INFO".into(),
            "已设置且未含 anthropic/claude，请人工确认无其他直连例外".into(),
        )
    }
}

// ---------------- Chrome 浏览器数据 ----------------

/// 检测目标域名关键字（小写，字节比较不区分大小写）
const CHROME_KEYWORDS: &[&[u8]] = &[b"claude.ai", b"anthropic"];

pub(crate) fn chrome_user_data_dir() -> PathBuf {
    env_path("LOCALAPPDATA").join("Google\\Chrome\\User Data")
}

/// chrome.exe 是否在运行（供检测与清理闸门共用）
pub(crate) fn chrome_running() -> bool {
    match run_cmd("tasklist.exe", &["/FO", "CSV", "/NH", "/FI", "imagename eq chrome.exe"]) {
        Ok(out) => String::from_utf8_lossy(&out.stdout)
            .to_lowercase()
            .contains("chrome.exe"),
        Err(_) => false,
    }
}

/// 枚举 Chrome 各 profile 目录（Default 与 Profile *）
fn chrome_profiles(user_data: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = Vec::new();
    let default = user_data.join("Default");
    if default.is_dir() {
        out.push(default);
    }
    if let Ok(rd) = fs::read_dir(user_data) {
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if name.starts_with("Profile ") && e.path().is_dir() {
                out.push(e.path());
            }
        }
    }
    out.sort();
    out
}

/// 数据是否为关键字命中（不区分大小写）
fn bytes_contain_keyword(data: &[u8]) -> bool {
    let lower = data.to_ascii_lowercase();
    CHROME_KEYWORDS
        .iter()
        .any(|k| lower.windows(k.len()).any(|w| w == *k))
}

/// 扫描目录下（递归、限深度）文件内容是否含关键字
fn dir_contains_keyword(dir: &Path, depth: u32, max_file_size: u64) -> bool {
    if depth == 0 {
        return false;
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_dir() {
                if dir_contains_keyword(&p, depth - 1, max_file_size) {
                    return true;
                }
            } else if fs::metadata(&p).map(|m| m.len()).unwrap_or(u64::MAX) <= max_file_size {
                if fs::read(&p).map(|d| bytes_contain_keyword(&d)).unwrap_or(false) {
                    return true;
                }
            }
        }
    }
    false
}

/// 复制 Cookies 库到临时文件后统计 claude/anthropic 相关条数
fn count_chrome_cookies(db: &Path, prof: &str) -> Result<u64, String> {
    let tmp = env::temp_dir().join(format!(
        "claude-cleanup-cookies-{}-{prof}.db",
        std::process::id()
    ));
    fs::copy(db, &tmp)
        .map_err(|e| format!("复制 Cookies 数据库失败（Chrome 运行时文件被占用）：{e}"))?;
    // WAL/SHM 一并复制，避免漏掉未合并的写入
    for suffix in ["-wal", "-shm"] {
        let src = PathBuf::from(format!("{}{suffix}", db.display()));
        if src.exists() {
            let _ = fs::copy(&src, PathBuf::from(format!("{}{suffix}", tmp.display())));
        }
    }
    let result = (|| {
        let conn = rusqlite::Connection::open(&tmp).map_err(|e| format!("打开数据库失败：{e}"))?;
        conn.query_row(
            "SELECT count(*) FROM cookies WHERE host_key LIKE '%claude%' OR host_key LIKE '%anthropic%'",
            [],
            |row| row.get::<_, u64>(0),
        )
        .map_err(|e| format!("查询失败：{e}"))
    })();
    // 临时文件用完清理
    let _ = fs::remove_file(&tmp);
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(PathBuf::from(format!("{}{suffix}", tmp.display())));
    }
    result
}

fn check_chrome_cookies(prof: &str, prof_dir: &Path) -> (String, String) {
    let db = prof_dir.join("Network").join("Cookies");
    if !db.exists() {
        return ("OK".into(), "无 Cookies 数据库".into());
    }
    match count_chrome_cookies(&db, prof) {
        Ok(0) => ("OK".into(), "无 claude/anthropic 相关 Cookie".into()),
        Ok(n) => (
            "WARN".into(),
            format!("发现 {n} 条 claude/anthropic 相关 Cookie（按 host_key 匹配）"),
        ),
        Err(e) => ("SKIP".into(), e),
    }
}

fn check_chrome_local_storage(prof_dir: &Path) -> (String, String) {
    let dir = prof_dir.join("Local Storage").join("leveldb");
    if !dir.exists() {
        return ("OK".into(), "目录不存在".into());
    }
    // .log / .ldb 文件字节扫描
    let hit = fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten().any(|e| {
                let name = e.file_name().to_string_lossy().to_lowercase();
                (name.ends_with(".log") || name.ends_with(".ldb"))
                    && fs::read(e.path())
                        .map(|d| bytes_contain_keyword(&d))
                        .unwrap_or(false)
            })
        })
        .unwrap_or(false);
    if hit {
        (
            "WARN".into(),
            "发现 claude.ai/anthropic 数据；注意：清理将删除整个 leveldb，即清空该 profile 所有网站的 localStorage（不止 claude.ai）".into(),
        )
    } else {
        ("OK".into(), "未发现 claude.ai/anthropic 数据".into())
    }
}

fn check_chrome_session_storage(prof_dir: &Path) -> (String, String) {
    let dir = prof_dir.join("Session Storage");
    if !dir.exists() {
        return ("OK".into(), "目录不存在".into());
    }
    if dir_contains_keyword(&dir, 3, 32 * 1024 * 1024) {
        (
            "WARN".into(),
            "发现 claude.ai/anthropic 数据；注意：清理将清空该 profile 所有网站的 Session Storage（会话数据，关标签页即失效，影响较小）".into(),
        )
    } else {
        ("OK".into(), "未发现 claude.ai/anthropic 数据".into())
    }
}

fn check_chrome_indexeddb(prof_dir: &Path) -> (String, String) {
    let dir = prof_dir.join("IndexedDB");
    if !dir.exists() {
        return ("OK".into(), "目录不存在".into());
    }
    // 目录按 origin 命名，如 https_claude.ai_0.indexeddb.leveldb
    let hits: Vec<String> = fs::read_dir(&dir)
        .map(|rd| {
            rd.flatten()
                .filter(|e| e.path().is_dir())
                .map(|e| e.file_name().to_string_lossy().to_string())
                .filter(|n| {
                    let l = n.to_lowercase();
                    l.contains("claude") || l.contains("anthropic")
                })
                .collect()
        })
        .unwrap_or_default();
    if hits.is_empty() {
        ("OK".into(), "未发现 claude/anthropic 相关 origin".into())
    } else {
        (
            "WARN".into(),
            format!("发现相关 origin 目录：{}", hits.join("，")),
        )
    }
}

fn check_chrome_service_worker(prof_dir: &Path) -> (String, String) {
    let dir = prof_dir.join("Service Worker");
    if !dir.exists() {
        return ("OK".into(), "目录不存在".into());
    }
    // CacheStorage 子目录是 GUID、ScriptCache 文件名是哈希，无法按 origin 归属，
    // 只能字节扫描判断是否含目标站点数据，命中时标 INFO 由人工处理
    let hit = ["CacheStorage", "ScriptCache"].iter().any(|sub| {
        let p = dir.join(sub);
        p.exists() && dir_contains_keyword(&p, 4, 32 * 1024 * 1024)
    });
    if hit {
        (
            "INFO".into(),
            "缓存中发现 claude.ai/anthropic 关键字；缓存目录无法按站点归属，不提供自动清理，请在 Chrome 设置中按站点清除".into(),
        )
    } else {
        ("OK".into(), "未发现 claude.ai/anthropic 数据".into())
    }
}

// ---------------- 时间格式化（SYSTEMTIME -> "yyyy-MM-dd HH:mm"，本地时区） ----------------

fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    // Howard Hinnant 的 civil 算法
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (m + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

fn civil_from_days(z: i64) -> (i64, i64, i64) {
    let z = z + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}

fn st_minutes(st: &windows_sys::Win32::Foundation::SYSTEMTIME) -> i64 {
    days_from_civil(st.wYear as i64, st.wMonth as i64, st.wDay as i64) * 1440
        + st.wHour as i64 * 60
        + st.wMinute as i64
}

/// 本地时区相对 UTC 的偏移（分钟）
fn local_offset_minutes() -> i64 {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::SystemInformation::{GetLocalTime, GetSystemTime};
    unsafe {
        let mut utc: SYSTEMTIME = std::mem::zeroed();
        let mut loc: SYSTEMTIME = std::mem::zeroed();
        GetSystemTime(&mut utc);
        GetLocalTime(&mut loc);
        st_minutes(&loc) - st_minutes(&utc)
    }
}

fn fmt_systemtime(t: std::time::SystemTime) -> String {
    let secs = t
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
        + local_offset_minutes() * 60;
    let days = secs.div_euclid(86400);
    let tod = secs.rem_euclid(86400);
    let (y, m, d) = civil_from_days(days);
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        y,
        m,
        d,
        tod / 3600,
        (tod % 3600) / 60
    )
}

// ---------------- 注册表辅助 ----------------

fn reg_read_string(root: &RegKey, path: &str, name: &str) -> Option<String> {
    let k = root.open_subkey(path).ok()?;
    let v: String = k.get_value(name).ok()?;
    Some(v)
}

fn reg_read_dword(root: &RegKey, path: &str, name: &str) -> Option<u32> {
    let k = root.open_subkey(path).ok()?;
    let v: u32 = k.get_value(name).ok()?;
    Some(v)
}

fn reg_value_names(root: &RegKey, path: &str) -> Vec<String> {
    match root.open_subkey(path) {
        Ok(k) => k.enum_values().flatten().map(|(n, _)| n).collect(),
        Err(_) => Vec::new(),
    }
}

// ---------------- 环境变量 ----------------

// 代理变量不再检测、不再清理；此清单仅用于在「其他 ANTHROPIC_/CLAUDE_CODE_ 变量」中排除，
// 避免 CLAUDE_CODE_HTTP_PROXY 这类变量在"其他变量"项里重复出现
const PROXY_VARS: &[&str] = &[
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "CLAUDE_CODE_HTTP_PROXY",
    "CLAUDE_CODE_HTTPS_PROXY",
    "GLOBAL_AGENT_HTTP_PROXY",
    "GLOBAL_AGENT_HTTPS_PROXY",
    "GLOBAL_AGENT_NO_PROXY",
    "NPM_CONFIG_PROXY",
    "NPM_CONFIG_HTTPS_PROXY",
];
pub(crate) const AUTH_VARS: &[&str] = &[
    "ANTHROPIC_API_KEY",
    "ANTHROPIC_AUTH_TOKEN",
    "ANTHROPIC_BASE_URL",
    "ANTHROPIC_BEDROCK_BASE_URL",
    "CLAUDE_CODE_API_KEY",
    "CLAUDE_CODE_CUSTOM_OAUTH_URL",
    "CLAUDE_CODE_HOST_CREDS_FILE",
];
const CA_VARS: &[&str] = &[
    "NODE_EXTRA_CA_CERTS",
    "CLAUDE_CODE_CERT_STORE",
    "CLAUDE_CODE_CLIENT_CERT",
    "CLAUDE_CODE_CLIENT_KEY",
    "CLAUDE_CODE_CLIENT_PASSPHRASE",
    "DE_USE_SYSTEM_CA",
];
const OTEL_VARS: &[&str] = &[
    "OTEL_EXPORTER_OTLP_ENDPOINT",
    "OTEL_EXPORTER_OTLP_HEADERS",
    "OTEL_EXPORTER_OTLP_PROTOCOL",
];
const HKLM_ENV: &str = "SYSTEM\\CurrentControlSet\\Control\\Session Manager\\Environment";

/// 三处来源的环境变量名集合：用户级注册表 / 机器级注册表 / 当前进程
struct EnvScopes {
    user: Vec<String>,
    machine: Vec<String>,
    process: Vec<String>,
}

fn collect_env_scopes() -> EnvScopes {
    EnvScopes {
        user: reg_value_names(&RegKey::predef(HKEY_CURRENT_USER), "Environment"),
        machine: reg_value_names(&RegKey::predef(HKEY_LOCAL_MACHINE), HKLM_ENV),
        process: env::vars().map(|(n, _)| n).collect(),
    }
}

impl EnvScopes {
    /// 返回在任一作用域中出现的变量名，标注来源（只列名，不列值）
    fn names_in(&self, list: &[&str]) -> Vec<String> {
        let mut found: Vec<String> = Vec::new();
        for name in list {
            let mut scopes: Vec<&str> = Vec::new();
            if self.user.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                scopes.push("用户");
            }
            if self.machine.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                scopes.push("机器");
            }
            if self.process.iter().any(|n| n.eq_ignore_ascii_case(name)) {
                scopes.push("进程");
            }
            if !scopes.is_empty() {
                found.push(format!("{}（{}）", name.to_uppercase(), scopes.join("/")));
            }
        }
        found
    }
}

/// 读取某作用域中变量的值（仅内部判断用，绝不外显）
fn env_value(scope: &str, name: &str) -> Option<String> {
    match scope {
        "user" => reg_read_string(&RegKey::predef(HKEY_CURRENT_USER), "Environment", name),
        "machine" => reg_read_string(&RegKey::predef(HKEY_LOCAL_MACHINE), HKLM_ENV, name),
        _ => env::var(name).ok(),
    }
}

// ---------------- TPM ----------------

/// 枚举 TPM（Platform Crypto Provider）密钥容器，返回含 Claude-HwKey 的行
pub fn tpm_claude_containers(user_scope: bool) -> Result<Vec<String>, String> {
    let mut args: Vec<&str> = Vec::new();
    if user_scope {
        args.push("-user");
    }
    args.extend(["-csp", "Microsoft Platform Crypto Provider", "-key"]);
    let out = run_cmd("certutil.exe", &args).map_err(|e| format!("certutil 启动失败：{e}"))?;
    let mut text = String::from_utf8_lossy(&out.stdout).to_string();
    text.push_str(&String::from_utf8_lossy(&out.stderr));
    if !text.contains("completed successfully") {
        return Err("未能枚举（可能无 TPM 或需管理员）".to_string());
    }
    Ok(text
        .lines()
        .filter(|l| l.contains("Claude-HwKey"))
        .map(|l| l.trim().trim_matches('"').to_string())
        .collect())
}

/// 递归查找 ant-did 文件（限制深度，找到即返回）
fn find_ant_did(dir: &Path, depth: u32) -> bool {
    if depth == 0 {
        return false;
    }
    if let Ok(rd) = fs::read_dir(dir) {
        for e in rd.flatten() {
            let p = e.path();
            if p.is_file() && e.file_name() == "ant-did" {
                return true;
            }
            if p.is_dir() && find_ant_did(&p, depth - 1) {
                return true;
            }
        }
    }
    false
}

fn git_global(key: &str) -> String {
    match run_cmd("git.exe", &["config", "--global", key]) {
        Ok(out) => {
            let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if v.is_empty() {
                "(未设置)".into()
            } else {
                v
            }
        }
        Err(_) => "(未设置)".into(),
    }
}

#[cfg(test)]
mod tests {
    /// 冒烟测试：真实逐项跑一遍全部检测（与前端逐项调用同一接口），打印结果并校验结构
    #[test]
    fn run_all_smoke() {
        let metas = super::list_check_items();
        assert!(!metas.is_empty());
        // 元数据 id 必须唯一（清理映射与前端渲染依赖）
        let mut meta_ids: Vec<&str> = metas.iter().map(|r| r.id.as_str()).collect();
        meta_ids.sort();
        meta_ids.dedup();
        assert_eq!(meta_ids.len(), metas.len(), "元数据存在重复 id");

        let mut results = Vec::new();
        for meta in &metas {
            // 逐项调用 run_check，与前端行为一致
            let r = super::run_check(&meta.id).expect("run_check 找不到元数据中的 id");
            assert!(["OK", "WARN", "INFO", "SKIP"].contains(&r.status.as_str()));
            assert_eq!(r.id, meta.id);
            println!(
                "[{}] {} / {}：{} {:?}",
                r.status,
                r.section,
                r.item,
                r.detail,
                r.path.as_deref().unwrap_or("")
            );
            results.push(r);
        }
        // 路径类检查项必须带有 path（文件系统路径或注册表路径文本）
        for id in [
            "local.appdata-claude",
            "local.user-claude",
            "local.user-claude-json",
            "local.ant-did",
            "local.window-state",
            "local.policy-hkcu",
            "local.run-autostart",
            "term.psreadline",
            "net.hosts",
        ] {
            if let Some(r) = results.iter().find(|r| r.id == id) {
                assert!(r.path.is_some(), "{id} 缺少 path 字段");
            }
        }
        // 浏览器数据项（chrome.running 除外）都必须带 path
        for r in results
            .iter()
            .filter(|r| r.id.starts_with("chrome.") && r.id != "chrome.running")
        {
            assert!(r.path.is_some(), "{} 缺少 path 字段", r.id);
        }
        // run_all 与逐项结果数一致
        assert_eq!(super::run_all().len(), results.len());
        let warns = results.iter().filter(|r| r.status == "WARN").count();
        println!("汇总：共 {} 项，WARN {} 项", results.len(), warns);
    }
}
