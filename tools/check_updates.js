// playwright-cli run-code --filename tools/check_updates.js against the UI on port 15174.
async (page) => {
  page.setDefaultTimeout(6000);
  const assert = (ok, message) => {
    if (!ok) throw Error(message);
  };
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const current = "1.0.0-beta2";
  const tag = "v1.0.0-beta10";
  const url = "https://github.com/OtterTrove/OtterTrove/releases/tag/" + tag;
  const release = { tag, url, version: tag.slice(1), update_available: true };
  const failure = "GitHub 仓库尚未公开或不存在。请稍后重试或联系服务器管理员确认网络连接。";
  let desktop = false, result, count = 0;
  await page.route("**/api/v1/**", async (route) => {
    const path = new URL(route.request().url()).pathname.slice(8);
    if (path === "updates/check") {
      count++;
      assert(route.request().method() === "POST", "unexpected method");
      if (result === "error")
        return route.fulfill({ status: 502, json: { error: { message: failure } } });
      return route.fulfill({ json: { current_version: current, latest: await result } });
    }
    if (path === "events")
      return route.fulfill({ contentType: "text/event-stream", body: ": test\n\n" });
    const data = {
      "auth/status": { initialized: true, authenticated: true, desktop },
      health: { version: current },
      settings: {
        revision: 1,
        settings: {
          minimum_size: 1024, sources: [], source_orders: {}, source_options: {},
          scanner: { extensions: [], ignored_directories: [], ignored_identifier_patterns: [] },
          output: { custom_genres: [], custom_tags: [] },
        },
      },
      workbench: { total: 0, media_counts: {}, job_counts: {}, attention: [] },
      libraries: [],
    };
    return route.fulfill({ json: data[path] || { items: [], total: 0 } });
  });
  const go = () => page.goto("http://127.0.0.1:15174/#/settings/system");
  const button = page.getByRole("button", { name: "检查更新", exact: true });
  const link = page.getByRole("link", { name: "在 GitHub 查看发布说明和下载" });
  const install = page.getByRole("button", { name: /下载并安装/ });
  const fits = async () => assert(
    await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth &&
      [...document.querySelectorAll(".settings-system-row, .settings-system-detail")]
        .every((el) => el.scrollWidth <= el.clientWidth + 1)),
    "horizontal overflow",
  );
  for (const [width, colorScheme] of [[1440, "light"], [390, "dark"]]) {
    await page.goto("about:blank");
    await page.setViewportSize({ width, height: 820 });
    await page.emulateMedia({ colorScheme });
    const before = count;
    await go();
    await page.getByText("当前版本 " + current, { exact: false }).waitFor();
    assert(count === before, "unexpected automatic request");
    let finish;
    result = new Promise((resolve) => { finish = resolve; });
    await button.press("Enter");
    await page.getByText("正在检查…", { exact: true }).waitFor();
    finish(release);
    await link.waitFor();
    assert((await link.getAttribute("href")) === url && !(await install.count()), "unsafe install");
    await fits();
    result = "error";
    await button.click();
    await page.getByText(failure).waitFor();
    assert(!(await link.count()), "stale release");
    await fits();
    result = null;
    await button.click();
    await page.getByText("GitHub 暂无适用的发布版本。").waitFor();
    result = { ...release, version: current, update_available: false };
    await button.click();
    await page.getByText("GitHub 暂无更新版本。").waitFor();
    assert(count === before + 4, "duplicate checks");
  }
  desktop = true;
  result = release;
  await page.addInitScript(() => {
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" } },
      transformCallback: () => 1,
      invoke: async (command, args) => {
        if (command === "connection") return { address: location.origin, token: "test" };
        if (command === "check_update") return window.signed || { configured: false };
        if (command === "open_release") window.openedTag = args.tag;
        if (command === "install_update") throw Error("unexpected install");
        return false;
      },
    };
  });
  await page.setViewportSize({ width: 1280, height: 800 });
  await page.reload();
  await button.click();
  await page.getByText("此构建未配置自动更新。").waitFor();
  assert(!(await install.count()), "unsigned install offered");
  await link.click();
  assert(await page.evaluate(() => window.openedTag) === tag, "wrong desktop release");
  await page.evaluate(() => { window.signed = { configured: true, version: "1.0.0-beta9" }; });
  await button.click();
  await page.getByText("下载并安装 1.0.0-beta9").waitFor();
  await fits();
  assert(!errors.length, errors.join("\n"));
  return "Passed web, narrow layout, retry, empty, current, signed and unsigned desktop checks";
}
