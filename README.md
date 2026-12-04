<p align="center">
  <img src="doc/icon.svg" width="128" alt="Claude 清理助手图标">
</p>

<h1 align="center">Claude 清理助手 (Claude Cleanup)</h1>

一个 Windows 桌面小工具，用于**全面检测并清理本机残留的 Claude 桌面端 / Claude Code 相关数据**：应用数据目录、身份凭据、浏览器站点数据、注册表项、环境变量、系统网络残留等。

适用于卸载重装、更换账号、排查"为什么新装的 Claude 还记得我"这类场景。

基于 **Tauri 2 + Vue 3 + Rust**，单文件 exe 约 10 MB，安装包不到 4 MB。

![应用截图](doc/screenshot.png)

## 功能

点击「开始检测」后逐项扫描，按分组展示结果（OK / WARN / INFO / SKIP），勾选可清理项后一键清理，清理前弹窗确认，清理后自动复检。

| 分组 | 检测内容 |
| --- | --- |
| 前置 | 管理员权限、Claude 相关进程是否还在运行 |
| 本机清理 | `%APPDATA%\Claude`、`%LOCALAPPDATA%\Claude(-Data)`、`~/.claude(.json)`、ant-did 安装标识、MSIX 包目录、CoworkVMService 服务、计划任务、注册表策略 / 自启项 / 卸载残留 |
| 身份凭据 | 计算机名 / 用户名提示、`.ssh` 文件清单、git 全局身份、TPM 密钥容器（`Claude-HwKey-*`，可清理）、DPAPI 目录提示 |
| 终端浏览器 | PSReadLine 历史、PowerShell profile、剪贴板历史开关、Downloads 中的 claude 相关文件 |
| 浏览器数据 | Chrome 各 profile 的 Cookies（SQLite 精确计数）、Local / Session Storage、IndexedDB、Service Worker 中的 claude.ai / anthropic 数据 |
| WSL | 已安装的 WSL 发行版列表 |
| 系统网络残留 | hosts 中的 anthropic/claude 条目、系统代理、虚拟/代理网卡、时区、区域语言、位置服务开关 |
| 环境变量 | `ANTHROPIC_*` / `CLAUDE_CODE_*` / OTel / 证书变量（用户、机器、进程三处并查）、含直连域名的 `NO_PROXY` |

### 安全约定

- **绝不显示任何敏感值**：环境变量只列变量名不列值；Cookies 只统计条数不读内容；代理服务器地址会抹去凭据部分；PSReadLine 历史只报文件大小。
- **只删该删的**：Chrome Local Storage 清理会明确提示"将清空该 profile 所有网站的 localStorage"；无法按站点归属的 Service Worker 缓存只提示、不提供自动清理。
- **危险操作有闸门**：清理前必须显式勾选 + 确认弹窗；清理 Chrome 数据前会检查 Chrome 是否已关闭；DPAPI 主密钥等"存在即正常"的目录只做提示，绝不动它。
- 无法自动判定的项目（OAuth 授权撤销、手机端配对、IP 隐私标记等）在界面底部列出人工核对清单。

## 下载安装

到 [Releases](../../releases) 页面下载：

- `Claude 清理助手_x.x.x_x64-setup.exe`（NSIS 安装包，推荐）
- `Claude 清理助手_x.x.x_x64_zh-CN.msi`（MSI 安装包）

也可以直接使用 `src-tauri/target/release/claude-cleanup.exe` 绿色运行。

> 部分检查项（机器级 TPM 密钥、HKLM 注册表、网卡枚举）需要以**管理员身份运行**才能覆盖；普通用户运行时这些项会显示 SKIP。

## 开发

环境要求：Node.js 18+、Rust stable、[Tauri 前置依赖](https://v2.tauri.app/start/prerequisites/)（WebView2、VS C++ Build Tools）。

```bash
npm install          # 安装前端依赖
npm run tauri dev    # 开发模式（热更新）
npm run tauri build  # 构建 release 并打包 MSI / NSIS
```

运行 Rust 侧测试（会真实执行一遍全部检测项的冒烟测试）：

```bash
cd src-tauri && cargo test
```

## 技术栈与结构

- **前端**：Vue 3 + TypeScript + Vite（`src/`）
- **后端**：Rust + Tauri 2（`src-tauri/`），检测与清理在阻塞线程池中执行，不卡 UI
  - `src-tauri/src/checks.rs` — 全部检测项的注册表与实现
  - `src-tauri/src/cleanup.rs` — 清理动作实现，单项失败不中断整体
- 主要依赖：`winreg`（注册表）、`rusqlite`（Chrome Cookies 库）、`windows-sys`（管理员判定 / TPM）

```
src/                 前端（App.vue 为唯一页面）
src-tauri/
  src/checks.rs      检测逻辑（逐项注册表）
  src/cleanup.rs     清理逻辑
  icons/             由 icon.svg 生成（npx tauri icon icon.svg）
scripts/             辅助脚本
```

更换应用图标：修改根目录 `icon.svg` 后执行 `npx tauri icon icon.svg`。

## 免责声明

本工具会**不可逆地删除**文件、目录和注册表项。所有清理操作均需手动勾选并二次确认，但请在清理前自行备份重要数据。本项目与 Anthropic 无任何隶属或授权关系，"Claude" 相关商标归其各自所有者。使用本工具产生的一切后果由使用者自行承担。

## License

[MIT](LICENSE)
