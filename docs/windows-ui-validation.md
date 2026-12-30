# Windows 原生窗口验收

## 窗口与缩放

本机浏览器的目录及证书选择器由引擎创建，Tauri 客户端由桌面宿主打开自己的系统对话框。分别核对各入口的真实 HWND、DPI 感知模式和有效 DPI。 [引擎选择器](../engine/src/directories.rs)

## 文件夹与证书选择器

在已登录的交互式 Windows 桌面，从项目根目录运行。检查会短暂弹出真实对话框并自动取消；请等待它自行关闭。无需启动 Web 预览。已有开发引擎在使用时，可通过 `--engine` 指定另一个已构建的待验收二进制。

```powershell
$env:TEMP = $env:TMP = $env:TMPDIR = 'D:\CodexWorkspace\RuntimeTemp'
cargo build --locked
python -B tools/check_windows_picker_dpi.py
```

脚本启动独立引擎，在随机回环端口和临时数据库上分别请求文件夹和 CA 文件选择器。它按测试进程 PID、窗口类和标题定位 HWND，检查 `GetWindowDpiAwarenessContext` 与 PMv2 是否相等，输出 `GetDpiForWindow`，并验证取消返回空值。结束时关闭测试引擎并清理临时目录。

已知弹窗所在屏幕缩放时，加上 `--expected-dpi 144` 可断言 150% 的结果。100% 对应 96，125% 对应 120，200% 对应 192。不要在未知屏幕上写死 144。无交互桌面的 CI 继续运行常规回归，并将原生窗口列为未验收。

## 交互验收

1. 在「工作目录」和「媒体库」设置中分别打开选择器。通过地址栏或键盘选择带空格和中文的目录，取消时核对表单是否保留原输入。
2. 在高缩放屏幕查看文字、图标和焦点框，检查底部按钮有无裁切。如果有两块不同缩放的屏幕，把打开的窗口移到另一块再移回，检查缩放是否跟随。
3. 如果改动涉及 Tauri 的窗口或打包配置，使用实际桌面客户端重复对应操作。记录客户端类型、Windows 缩放、实际 DPI、确认和取消结果；没有条件进行的检查明确写为未测。

## 来源登录窗口

运行 `tools/check_source_login_windows.py` 时，测试将使用独立数据库、编译期隔离的测试窗口、一台回环 HTTPS 服务和真实 Python worker。WebView2 的测试网页不会连接第三方站点，测试 CA 只在测试 worker 内使用。需要本机 .NET SDK、.NET Framework 4.8 开发包、WebView2 Runtime 和 OpenSSL。使用 worker 虚拟环境运行：

```powershell
$env:TEMP = $env:TMP = $env:TMPDIR = 'D:\CodexWorkspace\RuntimeTemp'
cargo build --locked --release
& ./worker/.venv/Scripts/python.exe tools/check_source_login_windows.py
```

该测试覆盖首次及再次登录、第三方登录页与挑战页不得保存、取消和清除、PMv2、账号凭据加密，以及受保护样本从 401 变为可用后再次遇到 403 的诊断。另有 `tools/check_source_login_clients.py` 可操作真实浏览器和 Tauri 调试客户端；要求本地 Vite 预览、调试桌面宿主及 Node 能解析的 playwright-core（可用 PLAYWRIGHT_CORE 指定模块目录）。测试客户端不读取用户的真实媒体库。
