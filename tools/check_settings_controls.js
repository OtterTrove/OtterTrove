// Run with playwright-cli run-code --filename tools/check_settings_controls.js against the Vite preview.
async (page) => {
  const assert = (ok, message) => {
    if (!ok) throw Error(message);
  };
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  let saved,
    revision = 1,
    writes = 0,
    proxyTests = [],
    localAvailable = true,
    pickedCertificate = null;
  const settings = {
    concurrency: 2,
    timeout_seconds: 30,
    retries: 2,
    minimum_size: 243269632,
    mode: "copy",
    scanner: {
      extensions: ["mp4", "mkv"],
      ignored_directories: ["^\\."],
      ignored_identifier_patterns: [],
    },
    source_options: {},
    source_orders: {},
    output: { custom_genres: [], custom_tags: [] },
    sources: [],
  };
  await page.route("**/api/v1/**", async (route) => {
    const path = new URL(route.request().url()).pathname.slice(7);
    let body;
    if (path === "/settings") {
      if (route.request().method() === "PUT") {
        saved = route.request().postDataJSON().settings;
        revision++;
        writes++;
      }
      body = { settings: saved || settings, revision };
    } else if (path === "/settings/pick-ca") {
      assert(
        localAvailable && route.request().method() === "POST",
        "unexpected native picker request",
      );
      return route.fulfill({
        contentType: "application/json",
        body: JSON.stringify(pickedCertificate),
      });
    } else if (path === "/settings/test-proxy") {
      proxyTests.push(route.request().postDataJSON());
      body = { ok: true, message: "已通过代理连接测试站点。" };
    } else if (path === "/auth/status")
      body = {
        initialized: true,
        authenticated: true,
        has_password: true,
        allow_local: true,
        local_available: localAvailable,
      };
    else if (path === "/health") body = { version: "test" };
    else if (path === "/workbench")
      body = { total: 0, media_counts: {}, job_counts: {}, attention: [] };
    else if (path === "/events")
      return route.fulfill({
        status: 200,
        contentType: "text/event-stream",
        body: ": test\n\n",
      });
    else {
      assert(route.request().method() === "GET", "Unexpected write " + path);
      body = { items: [], total: 0 };
    }
    await route.fulfill({ json: body });
  });
  const btn = (name) => page.getByRole("button", { name, exact: true }),
    combo = (name) => page.getByRole("combobox", { name, exact: true }),
    opt = (name) => page.getByRole("option", { name, exact: true });
  async function selectSection(name) {
    const selector = combo("设置分区");
    if (await selector.isVisible()) {
      await selector.press("Enter");
      await opt(name).click();
    } else {
      await page.getByRole("link", { name, exact: true }).click();
    }
  }
  const breadcrumb = page
    .getByRole("navigation", { name: "路径导航" })
    .locator("[aria-current=page]");
  const size = page.getByRole("spinbutton", { name: "最小影片大小" }),
    unit = combo("影片大小单位"),
    bar = page.locator(".settings-save-bar"),
    ext = page.getByRole("textbox", { name: "视频扩展名" }),
    regex = page.getByRole("textbox", { name: "忽略目录正则" });
  for (const [width, theme] of [
    [1440, "light"],
    [390, "dark"],
  ]) {
    await page.goto("about:blank");
    saved = undefined;
    await page.setViewportSize({ width, height: 800 });
    await page.emulateMedia({ colorScheme: theme });
    await page.goto("http://127.0.0.1:15174/#/settings/scanner");
    await ext.waitFor();
    assert(
      (await size.inputValue()) === "232" && !(await bar.count()),
      "initial " + (await size.inputValue()) + " bar " + (await bar.count()),
    );
    await unit.focus();
    await unit.press("Enter");
    await page.waitForFunction(
      () => document.activeElement?.getAttribute("role") === "option",
    );
    await page.keyboard.press("End");
    await page.waitForFunction(
      () => document.activeElement?.textContent?.trim() === "GB",
    );
    await page.keyboard.press("Enter");
    await page.getByRole("listbox").waitFor({ state: "hidden" });
    assert(
      (await size.inputValue()) === "0.2265625" && !(await bar.count()),
      "unit conversion changed bytes",
    );
    await unit.click();
    await page.keyboard.press("Escape");
    assert(
      await unit.evaluate((el) => el === document.activeElement),
      "Escape focus",
    );
    await ext.fill(".AVI, mp4");
    await ext.press("Enter");
    await btn("移除 avi").waitFor();
    assert((await btn("移除 mp4").count()) === 1, "duplicate extension");
    await regex.fill("^片段[0-9]{2,4}$");
    await regex.press("Enter");
    await btn("移除 ^片段[0-9]{2,4}$").waitFor();
    await btn("编辑 ^片段[0-9]{2,4}$").click();
    assert((await regex.inputValue()) === "^片段[0-9]{2,4}$", "edit regex");
    await regex.fill("^修改{1,3}$");
    await regex.press("Escape");
    await btn("编辑 ^片段[0-9]{2,4}$").waitFor();
    await btn("编辑 avi").click();
    await ext.fill("avi2");
    await ext.press("Enter");
    assert(!(await btn("移除 avi").count()), "replace chip");
    await btn("编辑 avi2").click();
    await ext.fill("avi");
    await ext.press("Enter");
    const noise = page.getByRole("textbox", { name: "忽略标识噪声正则" });
    await noise.fill("^draft$");
    await size.fill("0.125");
    await bar.waitFor();
    for (const scroll of [0, 100000]) {
      await page.evaluate((y) => window.scrollTo(0, y), scroll);
      const box = await bar.boundingBox();
      const panel = await page.locator(".settings-body").boundingBox();
      assert(
        box &&
          panel &&
          box.x >= 0 &&
          box.x + box.width <= width + 1 &&
          Math.abs(box.x - panel.x) <= 1 &&
          Math.abs(box.width - panel.width) <= 1 &&
          box.y + box.height <= 800 &&
          box.y + box.height > 765,
        "floating bar outside viewport",
      );
    }
    await btn("保存设置").click();
    await bar.waitFor({ state: "detached" });
    assert(
      saved.minimum_size === 134217728 &&
        saved.scanner.ignored_identifier_patterns.includes("^draft$") &&
        saved.scanner.ignored_directories.includes("^片段[0-9]{2,4}$"),
      "saved payload",
    );
    await btn("移除 avi").click();
    await btn("放弃修改").click();
    await btn("移除 avi").waitFor();
    await ext.fill("a!");
    await ext.press("Enter");
    await page.getByRole("alert").filter({ hasText: "英文字母" }).waitFor();
    await btn("放弃修改").click();
    await selectSection("登录与访问");
    const allow = page.getByRole("checkbox", { name: "允许本机免密访问" });
    await allow.uncheck();
    await bar.waitFor();
    await btn("放弃修改").click();
    assert(await allow.isChecked(), "access discard");
    await selectSection("网络与任务");
    await page.waitForFunction(
      () =>
        document.querySelector(".settings-breadcrumbs [aria-current=page]")
          ?.textContent === "网络与任务",
    );
    await page.setViewportSize({ width, height: 550 });
    await page.evaluate(() => window.scrollTo(0, 5000));
    const crumbBox = await breadcrumb.boundingBox();
    assert(
      crumbBox?.y >= 0 && crumbBox.y < 60,
      "path navigation scrolled out of view",
    );
    await page.setViewportSize({ width, height: 800 });
    const disableTls = page.getByRole("checkbox", {
      name: "关闭 HTTPS 证书校验",
    });
    const warning = page.locator("#https-verification-warning");
    await disableTls.waitFor();
    assert(
      !(await disableTls.isChecked()) && !(await warning.count()),
      "TLS default",
    );
    const ca = page.getByRole("textbox", { name: "自定义 CA 证书" });
    const pick = btn("选择证书文件…");
    await ca.fill("D:/fixtures/previous-ca.pem");
    pickedCertificate = null;
    await pick.click();
    await pick.waitFor();
    assert(
      (await ca.inputValue()) === "D:/fixtures/previous-ca.pem",
      "cancel changed the certificate draft",
    );
    pickedCertificate = "D:/fixtures/corporate-ca.pem";
    await pick.click();
    await page.waitForFunction(
      (value) => document.querySelector("#network-ca")?.value === value,
      pickedCertificate,
    );
    const proxy = page.getByRole("textbox", { name: "网络代理" });
    await proxy.fill("http://long-proxy-name-for-settings-test.example:7890");
    await btn("测试代理").click();
    await btn("测试代理").waitFor();
    assert(
      proxyTests.at(-1)?.disable_tls_verification === false &&
        proxyTests.at(-1)?.ca_bundle === "D:/fixtures/corporate-ca.pem",
      "default proxy test",
    );
    await disableTls.focus();
    await disableTls.press("Space");
    await warning.waitFor();
    await page
      .getByText("重新开启证书校验后才会使用此证书。", { exact: true })
      .waitFor();
    await btn("测试代理").click();
    await btn("测试代理").waitFor();
    assert(
      proxyTests.at(-1)?.disable_tls_verification === true,
      "draft proxy test",
    );
    assert(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
      "network form overflows the viewport",
    );
    await btn("保存设置").click();
    await bar.waitFor({ state: "detached" });
    assert(saved.disable_tls_verification === true, "TLS saved");
    assert(
      saved.ca_bundle === "D:/fixtures/corporate-ca.pem",
      "custom CA was not saved",
    );
    await page.reload();
    await disableTls.waitFor();
    assert(await disableTls.isChecked(), "TLS checked after reload");
    await disableTls.uncheck();
    await btn("放弃修改").click();
    assert(await disableTls.isChecked(), "TLS discard");
    await disableTls.uncheck();
    await btn("保存设置").click();
    await bar.waitFor({ state: "detached" });
    assert(saved.disable_tls_verification === false, "TLS re-enabled");
    await page.goto("http://127.0.0.1:15174/#/sources");
    const filter = combo("显示范围");
    await filter.click();
    await opt("需要关注").click();
    await page.waitForURL("**/*state=attention");
    await filter.click();
    await opt("此类型全部来源").click();
    assert(!page.url().includes("state=attention"), "empty filter");
  }
  await page.setViewportSize({ width: 390, height: 720 });
  await page.goto("http://127.0.0.1:15174/#/settings/translation");
  await page.getByRole("checkbox", { name: "启用翻译", exact: true }).check();
  await combo("设置分区").focus();
  for (let i = 0; i < 13; i++) {
    await page.keyboard.press("Tab");
    assert(
      await page.evaluate(() => {
        const active = document.activeElement;
        const toolbar = document.querySelector(".settings-save-bar");
        if (!active?.closest(".settings-body") || !toolbar) return true;
        const field = active.getBoundingClientRect();
        const saveBar = toolbar.getBoundingClientRect();
        return (
          field.bottom <= saveBar.top + 1 || field.top >= saveBar.bottom - 1
        );
      }),
      "save bar covers a field reached by Tab",
    );
  }
  await btn("放弃修改").click();
  const sections = {
    "work-directories": "工作目录",
    libraries: "媒体库",
    scanner: "扫描与识别",
    suffix: "后缀识别",
    output: "输出与命名",
    "output-rules": "输出规则",
    compatibility: "媒体服务器兼容",
    network: "网络与任务",
    translation: "翻译",
    access: "登录与访问",
    system: "更新、备份与诊断",
  };
  for (const [id, name] of Object.entries(sections)) {
    await page.goto("http://127.0.0.1:15174/#/settings/" + id);
    await page.waitForFunction(
      (title) =>
        document.querySelector(".settings-breadcrumbs [aria-current=page]")
          ?.textContent === title,
      name,
    );
  }
  localAvailable = false;
  await page.goto("http://127.0.0.1:15174/#/settings/network");
  await page.reload();
  await page.getByRole("textbox", { name: "自定义 CA 证书" }).waitFor();
  assert(
    !(await btn("选择证书文件…").count()),
    "remote sessions can open a host window",
  );
  assert(
    !errors.length && writes === 6 && proxyTests.length === 4,
    "unexpected writes or browser errors " + errors,
  );
  return "Passed desktop/light and mobile/dark, keyboard, TLS settings and proxy preview, scanner payload and route filter checks.";
}
