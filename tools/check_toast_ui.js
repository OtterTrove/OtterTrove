// With a Vite dev server at 15174, run via playwright-cli run-code --filename tools/check_toast_ui.js.
// All /api/v1 requests use isolated in-memory fixtures; no library, credential or file writes.
async (page) => {
  const base = "http://127.0.0.1:15174/";
  const expect = (condition, message) => {
    if (!condition) throw Error(message);
  };
  const failures = [];
  page.on("pageerror", (e) => failures.push(e.message));
  let revision = 1,
    rejectSave = 0,
    authenticated = true,
    scan = 0;
  let finishScan;
  const scanResponse = new Promise(resolve => { finishScan = resolve; });
  let settings = {
    minimum_size: 0,
    output: {},
    scanner: {
      extensions: ["mp4"],
      ignored_directories: [],
      ignored_identifier_patterns: [],
    },
    source_options: {},
    source_orders: {},
    sources: [],
  };
  const library = {
    id: "demo",
    name: "测试库",
    path: "/fixture/in",
  };
  await page.addInitScript(() => {
    const original = window.fetch;
    window.fetch = (input, opts) => {
      if (!String(input).endsWith("/api/v1/events"))
        return original(input, opts);
      window.streamAttempts = (window.streamAttempts || 0) + 1;
      if (window.streamOffline)
        return Promise.reject(new Error("offline fixture"));
      return Promise.resolve(
        new Response(
          new ReadableStream({
            start(c) {
              window.disconnectStream = () => {
                window.streamOffline = true;
                c.close();
              };
              opts.signal.addEventListener(
                "abort",
                () => {
                  try {
                    c.close();
                  } catch {}
                },
                { once: true },
              );
            },
          }),
        ),
      );
    };
  });
  await page.route("**/api/v1/**", async (route) => {
    const req = route.request(),
      path = new URL(req.url()).pathname.slice(7);
    let json,
      status = 200;
    if (path === "/auth/status")
      json = {
        initialized: true,
        authenticated,
        has_password: true,
        desktop: false,
        automatic: false,
        local_available: true,
      };
    else if (path === "/auth/logout") {
      authenticated = false;
      json = {};
    } else if (path === "/health") json = { version: "test" };
    else if (path === "/work-directories") json = [library];
    else if (path === "/media-libraries") json = [];
    else if (path === "/workbench")
      json = { total: 0, media_counts: {}, job_counts: {}, attention: [] };
    else if (path === "/settings") {
      if (req.method() === "PUT" && rejectSave) {
        status = rejectSave;
        json = { error: { message: "模拟保存错误" } };
      } else {
        if (req.method() === "PUT") {
          revision++;
          settings = req.postDataJSON().settings;
        }
        json = { revision, settings };
      }
    } else if (path === "/jobs" && req.method() === "POST") {
      scan++;
      await scanResponse;
      json = { job_id: "scan-one" };
    } else if (path === "/jobs/missing") {
      status = 404;
      json = { error: { message: "读取任务详情失败" } };
    } else if (path === "/jobs/scan-one")
      json = {
        job: {
          id: "scan-one",
          kind: "scan",
          status: "queued",
          payload: {},
          result: {},
          created_at: 0,
          updated_at: 0,
        },
        steps: [],
      };
    else if (path === "/plans/demo")
      json = {
        id: "demo",
        media_id: "one",
        status: "draft",
        config_revision: revision,
        media_revision: 1,
        conflicts: ["测试目标已存在"],
        warnings: [],
        operations: [],
        mode: "copy",
      };
    else if (path === "/plans/demo/journal")
      json = { operations: [], restore_checks: [] };
    else if (path === "/media/one")
      json = {
        media: { id: "one", revision: 1, identifier: "TEST" },
        files: [],
        sources: [],
        plans: [],
      };
    else if (path === "/sources") json={items:[{id:"javdb",status:"unverified",capabilities:{identifier_types:["normal"],fields:[]}}]};
    else if (["/media", "/jobs"].includes(path))
      json = { items: [], total: 0 };
    else {
      failures.push("Unhandled fixture " + path);
      status = 404;
      json = {};
    }
    await route.fulfill({ status, json });
  });
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.bringToFront();
  await page.goto("about:blank");
  await page.goto(base + "#/settings/scanner");
  const toasts = page.locator(".toast-item"),
    save = page.getByRole("button", { name: "保存设置", exact: true });
  const field = page.getByRole("spinbutton", { name: /最小影片大小/ });
  const closeAll = async () => {
    while (await toasts.count())
      await toasts.first().getByRole("button").click();
  };
  await field.fill("12");
  await save.scrollIntoViewIfNeeded();
  const before = await field.boundingBox();
  await save.click();
  await toasts.filter({ hasText: "设置已保存" }).waitFor();
  await save.waitFor({state:"detached"});
  const after = await field.boundingBox();
  expect(
    JSON.stringify(before) === JSON.stringify(after),
    "Save changed field geometry",
  );
  await closeAll();
  rejectSave = 500;
  await field.fill("13");
  await save.click();
  await page
    .locator('.toast-item[data-tone="error"]')
    .filter({ hasText: "保存设置失败" })
    .waitFor();
  expect(
    (await toasts.count()) === 1 && (await field.inputValue()) === "13",
    "Failed save lost draft or duplicated feedback",
  );
  await closeAll();
  rejectSave = 409;
  await save.click();
  await page.getByText("服务端设置已变化", { exact: false }).waitFor();
  expect((await toasts.count()) === 0, "Conflict duplicated as toast");
  await page.getByRole("button", { name: "放弃整理设置修改并重新加载" }).click();
  rejectSave = 0;
  await page.evaluate(() => {
    location.hash = "/sources";
  });
  await page.getByRole("button",{name:"javdb 设置",exact:true}).click();
  const credential = page.getByRole("textbox", { name: /Cookie 键值 JSON/ });
  await credential.fill("invalid json");
  await page.getByRole("button", { name: "保存该来源凭据" }).click();
  await page.locator("#cookie-error").waitFor();
  expect(
    (await credential.getAttribute("aria-invalid")) === "true" &&
      (await toasts.count()) === 0,
    "Field validation is not inline",
  );
  await credential.fill("");
  await page.getByRole("dialog").getByRole("button",{name:"关闭",exact:true}).click();
  await page.evaluate(() => {
    location.hash = "/media?library=demo";
  });
  await page.getByRole("button", { name: "扫描目录" }).click();
  const startScan = page.waitForRequest(req =>
    req.method() === "POST" && new URL(req.url()).pathname === "/api/v1/jobs",
  );
  await page.getByRole("button", { name: "扫描 1 个目录", exact: true }).click();
  await startScan;
  await page.evaluate(() => { location.hash = "/jobs/scan-one"; });
  await page.waitForURL("**/#/jobs/scan-one");
  finishScan();
  await toasts.filter({ hasText: "已提交 1 个工作目录的扫描任务" }).waitFor();
  expect(
    scan === 1 && (await toasts.count()) === 1,
    "Scan duplicated or lost on navigation",
  );
  await closeAll();
  await page.evaluate(() => {
    window.disconnectStream();
  });
  await toasts.filter({ hasText: "实时更新暂停" }).waitFor();
  await page.getByRole("button", { name: /实时更新暂停，重新读取/ }).click();
  expect(
    (await page
      .locator("main")
      .getByText(/实时更新暂停/)
      .count()) === 0,
    "Reconnect banner in main",
  );
  await closeAll();
  await page.waitForFunction(() => window.streamAttempts >= 3);
  expect((await toasts.count()) === 0, "Duplicate reconnect toast");
  await page.evaluate(() => {
    window.streamOffline = false;
  });
  await page
    .getByRole("button", { name: /实时更新暂停，重新读取/ })
    .waitFor({ state: "detached", timeout: 15000 });
  await page.evaluate(() => {
    location.hash = "/plans/demo";
  });
  await page.getByText("测试目标已存在", { exact: false }).waitFor();
  await page.evaluate(() => {
    location.hash = "/jobs/missing";
  });
  await page
    .getByText("读取任务详情失败", { exact: true })
    .waitFor({ timeout: 15000 });
  await page.getByRole("button", { name: "刷新状态" }).waitFor();
  expect((await toasts.count()) === 0, "Read error duplicated as toast");
  await page.evaluate(() => {
    location.hash = "/plans/demo";
  });
  await page.getByText("测试目标已存在", { exact: false }).waitFor();
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
  // Use the module already loaded by Vite, including its HMR version.
  await page.evaluate(async () => {
    const module = performance.getEntriesByType("resource").find(r => new URL(r.name).pathname === "/src/toast.ts");
    if (!module) throw Error("Active toast module missing");
    window.qaToast = (await import(module.name)).useToast();
  });
  await page.evaluate(async () => {
    const t = window.qaToast;
    t.info("中文长消息".repeat(24));
    t.success("第二条");
    t.success("第二条");
    t.warning("第三条");
    t.error("第四条");
  });
  await toasts.nth(2).waitFor();
  expect((await toasts.count()) === 3, "Queue cap");
  const rect = await toasts.first().boundingBox();
  expect(
    rect.x >= 0 && rect.x + rect.width <= 390 && rect.y >= 50,
    "Mobile placement",
  );
  expect(
    await page.evaluate(
      () =>
        document.documentElement.scrollWidth <= innerWidth &&
        document.documentElement.dataset.theme === "dark",
    ),
    "Mobile overflow or theme",
  );
  await toasts.first().getByRole("button").focus();
  await page.keyboard.press("Enter");
  await toasts.filter({ hasText: "第四条" }).waitFor();
  expect((await toasts.count()) === 3, "Queue did not promote");
  await closeAll();
  await page.evaluate(async () => {
    const t = window.qaToast;
    t.success("计时检查");
    t.error("稍后过期");
  });
  await toasts.first().hover();
  await page.waitForTimeout(5300);
  expect((await toasts.count()) === 2, "Hover did not pause the timer");
  await toasts.first().getByRole("button").focus();
  await page.mouse.move(0, 0);
  await page.waitForTimeout(5200);
  expect(
    (await toasts.count()) === 1,
    "Focus did not pause, or error did not expire",
  );
  // Tab from the final toast can focus browser chrome and pause the whole window.
  await page.locator("main button:visible").first().focus();
  await toasts
    .filter({ hasText: "稍后过期" })
    .waitFor({ state: "detached", timeout: 5500 });
  await toasts.first().waitFor({ state: "detached", timeout: 5500 });
  await page.getByText("测试目标已存在", { exact: false }).waitFor();
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.evaluate(async () => {
    window.qaToast.info("旧会话");
  });
  await page.getByRole("button", { name: "退出登录" }).click();
  await page.getByRole("heading", { name: "登录工作台" }).waitFor();
  expect((await toasts.count()) === 0, "Logout left notifications");
  expect(failures.length === 0, failures.join("\n"));
  return "Toast UI regression passed";
}
