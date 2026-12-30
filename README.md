# 片獭 · OtterTrove

> 面向电脑和 NAS 的影片整理工作台。把下载目录里的编号、分碟视频和字幕识别成可审阅的影片资料，再按自己的规则写入媒体库。

[![许可证：GPL-3.0-only](https://img.shields.io/badge/license-GPL--3.0--only-4c1.svg)](LICENSE)
[![主分支最近提交](https://img.shields.io/github/last-commit/OtterTrove/OtterTrove/main.svg)](https://github.com/OtterTrove/OtterTrove/commits/main/)

[获取 Windows 安装包](https://github.com/OtterTrove/OtterTrove/releases) · [Linux 和 NAS 部署](packaging/linux/README.md) · [开发指南](docs/development.md)

![片獭工作台](docs/images/workbench.png)

## 片獭解决什么问题

下载目录里的文件名常常只有番号、分碟标记和字幕后缀。片獭把这些文件登记为工作目录，扫描后识别影片和文件分组，从多个来源取得标题、封面、简介及其他字段。你可以在写入文件前审阅识别结果、修正分组和字段，再确认一份清晰的整理计划。

整理完成后，媒体库可以读取已有目录、NFO 和海报，按标题、番号、演员、标签或系列检索。为 Jellyfin、Emby、Kodi 或 Plex 准备资料时，可以沿用同一套命名、输出规则和元数据流程。

## 能力概览

| 场景 | 片獭提供的能力 |
| --- | --- |
| 扫描与识别 | 扫描一个或多个工作目录，识别番号、FC2 编号和 CID，归并多碟视频及对应字幕。 |
| 多来源刮削 | 内置 JavDB、JavBus、FANZA 等来源。按来源优先级查询，检测单个样本，比较来源结果，按字段保留人工修改。完整来源和字段见 [`contracts/sources.json`](contracts/sources.json)。 |
| 计划式整理 | 在执行前预览新文件名、目标路径、NFO、海报、冲突和警告。支持复制、移动、硬链接和仅写入资料四种模式，也可以用输出规则分流到已登记的媒体库。移动模式会在文件成功转移后删除源文件。 |
| 媒体库维护 | 索引已有目录中的视频、NFO 和海报，搜索或筛选影片，重新获取海报和 NFO，编辑类别与标签。 |
| 自动化接入 | 在工作台开启后，通过独立的 `8766` 端口提供 HTTP API 和 MCP Streamable HTTP。入口默认关闭，启用时默认要求 API 密钥，接口定义见 [`docs/external-api.md`](docs/external-api.md)。 |
| 桌面与服务部署 | Windows 使用 Tauri x64 安装包。Linux、NAS 可运行服务包或 Docker Compose，工作台通过浏览器访问。 |

## 从文件到媒体库

1. 在设置中登记待处理文件所在的工作目录，再添加归档用的媒体库。
2. 在「文件整理」扫描目录，选择影片获取资料，并在审阅页核对番号、分碟、封面和字段。
3. 创建整理计划，检查目标路径、命名、NFO、海报、冲突和警告。
4. 确认计划并在任务中心查看执行结果，再到目标媒体库检查索引。

计划中的移动操作会移走源文件。需要保留源文件时选择复制，或先使用仅写入资料模式验证结果。

## 组件与数据流

| 组件 | 作用 |
| --- | --- |
| [`engine/`](engine/) | Rust 引擎和 HTTP 服务，负责扫描、识别、刮削、整理计划、任务调度、媒体库索引及 API。 |
| [`ui/`](ui/) | Vue 3 + Vite 工作台，构建产物由桌面应用或服务端提供。 |
| [`worker/`](worker/) | Python 来源适配器和媒体信息处理，使用锁定的 `uv` 环境由引擎调用。 |
| [`desktop/`](desktop/) | Tauri 2 桌面入口，当前配置生成 Windows NSIS 安装包。 |
| [`contracts/`](contracts/) | 工作台 OpenAPI、外部 API 和 worker 契约，以及来源注册表。 |
| [`docker/`](docker/) | 多阶段 Docker 构建和 Compose 配置，组合 Rust 引擎、Vue 工作台和 Python worker。 |

典型请求路径是「工作目录 → 扫描与分组 → 来源查询 → 审阅 → 整理计划 → 确认执行 → 媒体库索引」。来源适配器由 Python worker 执行，桌面与网页通过引擎接口访问处理结果。

## 开始使用

### Windows 桌面版

从 [Releases](https://github.com/OtterTrove/OtterTrove/releases) 获取已发布的 x64 NSIS 安装包。安装后打开片獭，在设置中登记工作目录和目标媒体库。Windows 发布工作流和签名配置见 [`docs/development.md`](docs/development.md#打包和签名发布)。

### Docker Compose

在仓库根目录编辑 [`docker/compose.yml`](docker/compose.yml)，把 `./media:/media` 左侧的路径换成宿主机媒体目录，保留容器内的 `/media`：

```sh
docker compose -f docker/compose.yml up -d --build
```

打开 `http://localhost:8765`。首次进入工作台时读取初始化令牌：

```sh
docker compose -f docker/compose.yml exec ottertrove cat /var/lib/ottertrove/setup-token
```

在工作台中使用容器路径，例如 `/media/inbox` 和 `/media/library`。Compose 默认将工作台和外部接口绑定到宿主机的 `127.0.0.1`，外部接口使用 `8766` 端口。只需要网页工作台时，可以移除 Compose 中的第二条端口映射。

### Linux 和 NAS 服务包

解压 Linux x86-64 服务包，进入目录运行 `./start.sh`，再打开 `http://localhost:8765`。首次打开时输入数据目录中的 `setup-token`。默认数据目录为 `${XDG_DATA_HOME:-$HOME/.local/share}/OtterTrove`，也可以使用 `./start.sh --data-dir /path/to/data` 指定位置。完整说明见 [Linux 和 NAS 部署](packaging/linux/README.md)。

## 外部应用

在「设置 → 服务与管理 → 外部应用」按需启用入口并创建 API 密钥。工作台端口是 `8765`，外部接口独立使用 `8766`：

| 入口 | 默认地址 |
| --- | --- |
| HTTP API | `http://127.0.0.1:8766/v1` |
| OpenAPI 3.1 | `http://127.0.0.1:8766/v1/openapi.json` |
| MCP Streamable HTTP | `http://127.0.0.1:8766/mcp` |

两个入口默认关闭。启用密钥验证后，客户端使用 `Authorization: Bearer <API_KEY>` 或 `X-API-Key: <API_KEY>`。需要反向代理或脚本接入时，先阅读 [外部应用指南](docs/external-api.md) 的访问控制、任务幂等和事件续传说明。

## 从源码运行

需要 Rust 1.92、Python 3.12、Node.js 22、pnpm 11.18.0 和 uv。以下命令在仓库根目录执行：

```powershell
uv sync --project worker --frozen --python 3.12 --extra ai
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui build
cargo run --locked -p ottertrove-engine -- serve --data-dir .local/dev --worker-python worker/.venv/Scripts/python.exe
```

Linux 将最后一条命令中的解释器改为 `worker/.venv/bin/python`。首次运行请使用空的数据目录，在 `http://localhost:8765` 打开工作台，并用 `.local/dev/setup-token` 初始化。调试前端时保持引擎运行，另开终端执行 `pnpm --dir ui dev`。

## 验证与打包

```sh
cargo test --locked
uv run --project worker --frozen --extra ai pytest worker/tests
```

Windows 安装包可运行 `python tools/build_windows.py`，Linux 服务包和更多回归步骤见 [`docs/development.md`](docs/development.md) 与 [`packaging/linux/README.md`](packaging/linux/README.md)。

## 项目资料

- [开发指南](docs/development.md)
- [数据来源与适配器测试](docs/crawler-sources.md)
- [外部 HTTP API 与 MCP](docs/external-api.md)
- [Linux 和 NAS 部署](packaging/linux/README.md)
- [Windows 原生窗口验收](docs/windows-ui-validation.md)
- [问题反馈](https://github.com/OtterTrove/OtterTrove/issues) · [发布页](https://github.com/OtterTrove/OtterTrove/releases)

片獭采用 [GPL-3.0-only](LICENSE)。历史编号测试语料、演员别名及部分来源标签映射来自 [JavSP 及其分支](docs/crawler-sources.md#资料来源)，用于回归验证和标签归一化。
