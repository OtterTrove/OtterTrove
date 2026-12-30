// Run against the workbench preview via playwright-cli run-code --filename.
// The simulated stream and API responses use only isolated fixtures.
async (page) => {
  page.setDefaultTimeout(8000);
  const assert = (condition, message) => {
    if (!condition) throw Error(message);
  };
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));

  await page.addInitScript(() => {
    const fetch = window.fetch.bind(window);
    window.fetch = (input, options) => {
      if (!String(input).endsWith("/api/v1/playground"))
        return fetch(input, options);

      const [name] = JSON.parse(options.body).filenames;
      const id = "DEMO-001";
      window.simulationRequests = (window.simulationRequests || 0) + 1;
      const body = new ReadableStream({
        start(controller) {
          const encoder = new TextEncoder();
          const send = (event) =>
            controller.enqueue(encoder.encode(JSON.stringify(event) + "\n"));
          options.signal.addEventListener(
            "abort",
            () => controller.error(options.signal.reason),
            { once: true },
          );
          send({
            type: "files",
            files: [{ name, kind: "video", identifier: id }],
            identifiers: [id],
          });
          window.finishSimulation = () => {
            send({
              type: "source",
              id,
              source: "fixture",
              status: "succeeded",
            });
            send({
              type: "metadata",
              id,
              data: { title: "隔离测试结果" },
              origins: { title: "fixture" },
            });
            send({
              type: "output",
              id,
              output: {
                mode: "metadata_only",
                targets: [{ kind: "nfo", target: "DEMO-001.nfo" }],
                nfo: null,
                warnings: [],
                conflicts: [],
              },
            });
            send({ type: "artwork", id, thumbnail: null, attempted: false });
            send({ type: "done" });
            controller.close();
          };
        },
      });
      return Promise.resolve(new Response(body));
    };
  });

  let authenticated = true;
  await page.route("**/api/v1/**", (route) => {
    const path = new URL(route.request().url()).pathname.slice(7);
    if (path === "/auth/logout") authenticated = false;
    if (path === "/auth/login") authenticated = true;
    if (path === "/events")
      return route.fulfill({
        contentType: "text/event-stream",
        body: ": ready\n\n",
      });
    const fixtures = {
      "/health": { version: "test" },
      "/auth/status": {
        initialized: true,
        authenticated,
        has_password: true,
        desktop: false,
        automatic: false,
        local_available: true,
      },
      "/auth/logout": {},
      "/auth/login": {},
      "/workbench": { media_counts: {}, job_counts: {}, attention: [] },
      "/jobs": { items: [], total: 0 },
    };
    return route.fulfill({
      json: fixtures[path] || {},
      status: path in fixtures ? 200 : 404,
    });
  });

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("http://127.0.0.1:15174/#/playground");
  const main = page.locator("#main");
  const nav = page.getByRole("navigation", { name: "主导航" });
  const input = page.getByLabel(/^文件名/);
  const start = page.getByRole("button", { name: "开始模拟" });
  const stop = page.getByRole("button", { name: "停止模拟" });
  const files = main.getByRole("region", { name: "文件识别" });
  const results = main.getByRole("region", { name: "刮削结果" });
  const visit = async (name) => {
    const menu = page.getByRole("button", { name: "展开主导航" });
    if (await menu.isVisible()) await menu.click();
    await nav.getByRole("link", { name, exact: true }).click();
    const heading = name === "工作台" ? "整理工作台" : name;
    await main
      .getByRole("heading", { name: heading, level: 1, exact: true })
      .waitFor();
  };

  const name = "DEMO-001-带较长中文名称的虚构影片样本.mkv";
  const file = files.getByRole("cell", { name });
  await input.fill(name);
  await start.click();
  await file.waitFor();
  await visit("工作台");
  assert((await input.count()) === 0, "切页后模拟表单仍留在页面中");
  await visit("模拟刮削");
  await stop.waitFor();
  assert((await input.inputValue()) === name, "进行中的模拟丢失输入");

  await visit("工作台");
  const reconnect = page.waitForResponse("**/api/v1/auth/status");
  await page.evaluate(() =>
    window.dispatchEvent(new Event("access-policy-changed")),
  );
  await reconnect;
  await page.evaluate(() => window.finishSimulation());
  await visit("模拟刮削");
  await results.getByText("隔离测试结果").waitFor();
  await results.getByText("DEMO-001.nfo", { exact: true }).waitFor();
  await start.waitFor();
  assert(await start.isEnabled(), "完成后仍处于运行状态");
  assert(
    (await page.evaluate(() => window.simulationRequests)) === 1,
    "切页重复提交",
  );

  const evidence = results.locator("details");
  await evidence.locator("summary").click();
  await page.setViewportSize({ width: 390, height: 844 });
  await visit("工作台");
  await visit("模拟刮削");
  assert((await input.inputValue()) === name, "窄屏切页丢失输入");
  await results.getByText("隔离测试结果").waitFor();
  assert(await evidence.evaluate((el) => el.open), "已展开的来源结果被收起");
  assert(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= innerWidth,
    ),
    "页面横向溢出",
  );

  await start.click();
  await file.waitFor();
  await stop.click();
  await page.getByText("已停止模拟", { exact: true }).waitFor();
  await visit("工作台");
  await visit("模拟刮削");
  await page.getByText("已停止模拟", { exact: true }).waitFor();
  await file.waitFor();

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.getByRole("button", { name: "退出登录", exact: true }).click();
  await page.getByLabel("管理员密码").fill("fixture");
  await page.getByRole("button", { name: "登录", exact: true }).click();
  await input.waitFor();
  assert((await input.inputValue()) === "", "退出后仍保留上一会话的输入");
  assert((await files.count()) === 0, "退出后仍保留上一会话的结果");
  assert(!errors.length, errors.join("\n"));
  return "模拟刮削状态回归通过";
}
