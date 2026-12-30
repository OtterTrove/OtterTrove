# 开发指南

## 从源码运行

需要 Rust 1.92、Python 3.12、Node.js 22、pnpm 11.18.0 和 uv。在仓库根目录运行以下命令。Linux 上把最后一条命令里的解释器路径改成 `worker/.venv/bin/python`。

```powershell
uv sync --project worker --frozen --python 3.12 --extra ai
pnpm --dir ui install --frozen-lockfile
pnpm --dir ui build
cargo run --locked -p ottertrove-engine -- serve --data-dir .local/dev --worker-python worker/.venv/Scripts/python.exe
```

首次运行请使用空数据目录。在浏览器打开 `http://localhost:8765`，用 `.local/dev/setup-token` 初始化工作台。调试前端时，保持引擎运行，在另一个终端执行 `pnpm --dir ui dev`，再打开 Vite 打印的地址。

如果需要让自己的脚本或 MCP 客户端整理影片，可以在「设置 → 服务与管理 → 外部应用」启用对应入口。密钥可以修改整理规则和操作文件。 [外部应用指南](external-api.md)

## 测试

```sh
cargo test --locked
uv run --project worker --frozen --extra ai pytest worker/tests
```

工作台的交互规则和平台验收步骤见 [开发约定](../AGENTS.md)、[界面设计](../design/DESIGN.md)和 [Windows 原生窗口验收](windows-ui-validation.md)。

## 打包和签名发布

Windows 打包运行 `python tools/build_windows.py`，安装包生成在 `desktop/target/release/bundle/nsis/`。修改 `VERSION` 后，运行 `python tools/sync_version.py` 同步构建清单。 [Linux 打包命令](../packaging/linux/README.md#从源码构建服务包)

Windows 发布工作流会把安装包、Tauri 签名和 `latest.json` 上传到对应的 GitHub Release。如果客户端可以直接访问附件，可在 `release` 环境设置 `OTTERTROVE_UPDATER_GITHUB_RELEASES=true`，为后续 x64 构建启用 GitHub Releases 来源。使用自有更新服务时，设置 `OTTERTROVE_UPDATER_ENDPOINT`。 [Windows 发布工作流](../.github/workflows/release.yml)

稳定版检查稳定发布，预发布版也可以发现更高的预发布版本。客户端下载后先校验签名和签名绑定的版本，再进入安装流程。离线回归可运行 `cargo test --manifest-path desktop/Cargo.toml --locked updates::tests`。
