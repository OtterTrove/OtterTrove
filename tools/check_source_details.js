// Run against the Vite preview with playwright-cli run-code --filename tools/check_source_details.js.
async (page) => {
  const assert = (value, message) => {
    if (!value) throw Error(message);
  };
  const items = ["alpha", "beta"].map((id) => ({
    id,
    enabled: true,
    status: "unverified",
    cooldown_until: 0,
    capabilities: {
      identifier_types: ["normal"],
      fields: ["标题", "发行商"],
      acceptance: "unverified",
      probe: id + "-001",
    },
  }));
  let posts = 0;
  await page.route("**/api/v1/**", (route) => {
    const path = new URL(route.request().url()).pathname.split("/").pop();
    if (path === "jobs" && route.request().method() === "POST") {
      posts++;
      items[0].probe_status = "queued";
      return route.fulfill({ json: { job_id: "test-probe" } });
    }
    const json = {
      status: { initialized: true, authenticated: true },
      health: { version: "test" },
      sources: { items },
      settings:{revision:1,settings:{sources:["alpha","beta"],source_orders:{},source_options:{}}},
      workbench: { total: 0, media_counts: {}, job_counts: {}, attention: [] },
    }[path];
    return json ? route.fulfill({ json }) : route.fulfill({ status: 204 });
  });
  for (const width of [1440, 390]) {
    items[0].probe_status = null;
    await page.emulateMedia({ colorScheme: width === 390 ? "dark" : "light" });
    await page.setViewportSize({ width, height: 900 });
    await page.goto("http://127.0.0.1:15174/#/sources");
    const toggle = (id) => page.locator("#source-toggle-" + id);
    const detail = (id) => page.locator("#source-detail-" + id);
    await toggle("alpha").click();
    await detail("alpha").waitFor();
    assert(
      (await toggle("alpha").getAttribute("aria-expanded")) === "true",
      "expanded state",
    );
    assert(
      await detail("alpha").evaluate((row) =>
        row.previousElementSibling.contains(
          document.querySelector("#source-toggle-alpha"),
        ),
      ),
      "detail row position",
    );
    await detail("alpha").getByRole("textbox").fill("custom");
    await toggle("beta").click();
    assert(!(await detail("alpha").count()), "previous details still visible");
    assert(
      (await detail("beta").getByRole("textbox").inputValue()) === "beta-001",
      "sample mismatch",
    );
    assert(!(await page.locator('[data-source-row="beta"] .source-name').getByText("普通标识", { exact: true }).count()), "filter type repeated in source rows");
    await detail("beta").getByText("普通标识", { exact: true }).waitFor();
    const box = await detail("beta")
      .getByRole("button", { name: "提交此样本检测" })
      .boundingBox();
    assert(
      box && box.x >= 0 && box.x + box.width <= width + 1,
      "button outside viewport at " + width,
    );
    await detail("beta").getByRole("button", { name: "关闭来源详情" }).click();
    assert(
      await toggle("beta").evaluate((el) => el === document.activeElement),
      "focus after close",
    );
    await toggle("beta").press("Enter");
    await detail("beta").waitFor();
    await toggle("beta").press("Enter");
    await detail("beta").waitFor({ state: "detached" });
    const row = page.getByRole("row").filter({ has: toggle("alpha") });
    const result = row.getByRole("cell").nth(1);
    await row.getByRole("button", { name: "检测样本" }).click();
    await result.getByText("等待检测", { exact: true }).waitFor();
    items[0].probe_status = "running";
    await result.getByText("检测中", { exact: true }).waitFor();
    assert(
      await row.getByRole("button", { name: "检测中" }).isDisabled(),
      "duplicate probe button enabled",
    );
    if (width === 390) {
      Object.assign(items[0], { probe_status: null, status: "ok", error: null, observed_at: Math.floor(Date.now() / 1000) });
      await result.getByText("该次结果可用", { exact: true }).waitFor();
      assert(!(await result.getByText(/HTTP 451/).count()), "old error persisted after a successful probe");
      continue;
    }
    Object.assign(items[0], {
      probe_status: null,
      status: "blocked",
      error: "HTTP 451 Unavailable For Legal Reasons",
      observed_at: Math.floor(Date.now() / 1000),
      cooldown_until: Math.floor(Date.now() / 1000) + 30,
    });
    await result.getByText("HTTP 451 Unavailable For Legal Reasons").waitFor();
    assert(
      await result.getByText("访问受限", { exact: true }).isVisible(),
      "cooldown hid the probe outcome",
    );
    assert(
      await result.getByText(/秒后可再检测/).isVisible(),
      "missing cooldown",
    );
    items[0].cooldown_until = 0;
  }
  assert(posts === 2, "expected one submission per click");
}
