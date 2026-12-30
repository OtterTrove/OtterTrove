// Run with playwright-cli run-code --filename tools/check_source_settings.js against Vite on 15174.
// All settings and credentials in this scenario are isolated in memory.
async (page) => {
  const assert = (v, m) => {
    if (!v) throw Error(m);
  };
  let settings,
    revision = 1,
    conflict = false,
    credential;
  const items = ["alpha", "beta", "gamma"].map((id, i) => ({
    id,
    enabled: true,
    status: "ok",
    cooldown_until: 0,
    capabilities: {
      identifier_types: i === 1 ? ["normal"] : ["normal", "fc2"],
      fields: [],
      extra_requests: i === 0,
      probe: "TEST-001",
      acceptance: "unverified",
    },
  }));
  await page.route("**/api/v1/**", async (route) => {
    const req = route.request(),
      path = new URL(req.url()).pathname.slice(7);
    if (path === "/settings") {
      if (req.method() === "PUT") {
        if (conflict) {
          conflict = false;
          revision++;
          return route.fulfill({
            status: 409,
            json: { error: { message: "revision" } },
          });
        }
        const body = req.postDataJSON();
        assert(body.revision === revision, "stale revision");
        revision++;
        settings = body.settings;
      }
      return route.fulfill({ json: { settings, revision } });
    }
    if (path === "/sources/alpha/credentials") {
      credential = req.postDataJSON();
      return route.fulfill({ json: {} });
    }
    const json = {
      "/sources": { items },
      "/auth/status": { initialized: true, authenticated: true },
      "/health": { version: "test" },
      "/workbench": {
        total: 0,
        media_counts: {},
        job_counts: {},
        attention: [],
      },
    }[path];
    return json ? route.fulfill({ json }) : route.fulfill({ status: 204 });
  });
  for (const width of [1440, 390]) {
    settings = {
      sources: ["beta", "alpha"],
      source_orders: { cid: [], fc2: ["gamma"], gyutto: [], getchu: [] },
      source_options: {},
      concurrency: 3,
    };
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: width === 390 ? "dark" : "light", reducedMotion: width === 390 ? "reduce" : "no-preference" });
    await page.goto("http://127.0.0.1:15174/#/sources");
    await page.reload();
    const row = (id) => page.locator('[data-source-row="' + id + '"]'),
      handle = (id) => row(id).locator(".rank-handle");
    const first = async (id) => {
      await page.waitForFunction(
        (id) =>
          document.querySelector("[data-source-row]")?.dataset.sourceRow === id,
        id,
      );
    };
    await first("beta");
    const switches=page.getByRole("switch");
    const edges=await switches.evaluateAll(nodes=>nodes.map(el=>el.getBoundingClientRect().left));
    assert(Math.max(...edges)-Math.min(...edges)<1,"source switches misaligned");
    if(width===390) assert(await switches.first().evaluate(el=>parseFloat(getComputedStyle(el.firstElementChild,"::before").transitionDuration) < 0.001),"reduced motion");
    assert(new URL(page.url()).hash === "#/sources", "source route");
    await handle("alpha").dragTo(handle("beta"));
    await first("alpha");
    assert(settings.sources.join() === "alpha,beta", "drag did not persist");
    await handle("alpha").press("ArrowDown");
    await first("beta");
    await row("gamma").getByRole("switch").click();
    await handle("gamma").waitFor();
    assert(settings.sources.join() === "beta,alpha,gamma", "new source last");
    await row("beta").getByRole("switch").click();
    await first("alpha");
    await page.getByRole("button", { name: "FC2", exact: true }).click();
    await first("gamma");
    assert(
      (await row("alpha").getByRole("switch").getAttribute("aria-checked")) ===
        "false",
      "group state leaked",
    );
    await page.getByRole("button", { name: "CID", exact: true }).click();
    await row("beta").waitFor();
    await row("beta").getByRole("switch").click();
    await handle("beta").waitFor();
    assert(
      settings.source_orders.cid.join() === "beta",
      "CID fallback not configurable",
    );
    await page.getByRole("button", { name: "普通标识", exact: true }).click();
    const open = () =>
        row("alpha").getByRole("button", { name: "alpha 设置" }).click(),
      dialog = page.getByRole("dialog");
    const interval = dialog.getByRole("spinbutton");
    await open();
    await interval.fill("500");
    await dialog.getByRole("button", { name: "关闭", exact: true }).click();
    await open();
    assert((await interval.inputValue()) === "0", "cancel saved settings");
    await interval.fill("750");
    await dialog.getByRole("checkbox").check();
    await dialog.getByRole("button", { name: "保存请求策略" }).click();
    await dialog.waitFor({ state: "detached" });
    assert(
      settings.source_options.alpha.minimum_interval_ms === 750 &&
        settings.source_options.alpha.extra_requests,
      "missing options",
    );
    await open();
    await dialog.getByRole("textbox").fill('{"key":"fixture"}');
    await dialog.getByRole("button", { name: "保存该来源凭据" }).click();
    await page.waitForFunction(
      () => document.querySelector("dialog[open] textarea")?.value === "",
    );
    assert(
      credential.cookies.key === "fixture" &&
        !JSON.stringify(settings).includes("fixture"),
      "credential scope",
    );
    await dialog.getByRole("button", { name: "关闭", exact: true }).click();
    await row("beta").getByRole("button", { name: "beta 设置" }).click();
    assert(
      (await dialog.getByRole("checkbox").count()) === 0,
      "unsupported extra requests",
    );
    await dialog.getByRole("button", { name: "关闭", exact: true }).click();
    conflict = true;
    await row("alpha").getByRole("switch").click();
    await page
      .locator(".toast-item")
      .filter({ hasText: "设置已在其他位置更新" })
      .first()
      .waitFor();
    assert(
      settings.sources.join() === "alpha,gamma" && settings.concurrency === 3,
      "conflict clobbered settings",
    );
    await page.reload();
    await first("alpha");
    const box = await row("alpha")
      .getByRole("button", { name: "alpha 设置" })
      .boundingBox();
    assert(
      box && box.x + box.width <= width + 1,
      "settings button outside viewport",
    );
  }
}
