# 片獭 · Linux 和 NAS 部署

## 使用服务包

解压 Linux x86-64 服务包，进入解压目录并运行 `./start.sh`。服务包自带引擎、网页和来源适配器所需的运行环境。

在运行服务的机器上，用浏览器打开 `http://localhost:8765`。如果片獭运行在远程主机上，可通过 HTTPS 反向代理或 SSH 端口转发访问。开放远程访问前，先设置管理员密码并关闭本机免密。

首次打开时，输入数据目录中 `setup-token` 的内容。默认数据目录是 `${XDG_DATA_HOME:-$HOME/.local/share}/OtterTrove`。要把应用数据存到其他位置，可用 `./start.sh --data-dir /path/to/data` 启动。

服务包在 Ubuntu 24.04 的 WSL2 环境构建并验证。不同 glibc 版本、Alpine/musl 或其他 CPU 架构可使用 Docker 在目标平台构建。

## 使用 Docker Compose

在仓库根目录打开 `docker/compose.yml`。把 `./media:/media` 左侧的 `./media` 改成宿主机上存放影片的绝对路径，保留右侧的 `/media`。保存后启动服务。

```sh
docker compose -f docker/compose.yml up -d --build
```

在 Docker 宿主机上打开 `http://localhost:8765`。首次进入工作台时，用下面的命令读取初始化令牌。

```sh
docker compose -f docker/compose.yml exec ottertrove cat /var/lib/ottertrove/setup-token
```

添加工作目录和媒体库时，使用容器里的路径，例如 `/media/inbox` 和 `/media/library`。

## 让脚本访问片獭

如果需要 HTTP API 或 MCP，在「设置 → 服务与管理 → 外部应用」按需启用。两个入口共用工作台之外的 `8766` 端口，默认只接受本机直连并要求密钥。HTTP API 使用 `/v1`，接口定义在 `/v1/openapi.json`，MCP 使用 `/mcp`。请在创建密钥时保存它，客户端可用它移动文件和修改规则。

如果脚本经反向代理访问外部接口，请打开「允许远程访问」，并保留密钥验证和本机验证。让代理通过 HTTPS 接受请求，后端明文端口只对代理开放。代理将 Host 指向后端实际的 IP 和端口，设置 X-Forwarded-For，并关闭 SSE 缓冲。接入配置保存在数据目录中的 `secrets/external-access.json`。请让这份文件仅对运行账户开放，并单独备份。

## 从源码构建服务包

在目标架构的 Linux 上，从仓库根目录运行。工具链版本见 [开发指南](https://github.com/OtterTrove/OtterTrove/blob/main/docs/development.md#从源码运行)。

```sh
uv sync --project worker --frozen --python 3.12 --extra ai
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui build
cargo build --release --locked -p ottertrove-engine

uv run --project worker --frozen --extra ai pyinstaller --noconfirm \
  --distpath .local/linux-bundles --workpath .local/pyinstaller worker/worker.spec
python3 tools/verify_worker_bundle.py .local/linux-bundles/ottertrove-worker/ottertrove-worker
python3 tools/package_linux.py --engine target/release/ottertrove-engine \
  --worker-dir .local/linux-bundles/ottertrove-worker \
  --output target/release/bundle/OtterTrove-linux.tar.gz
```
