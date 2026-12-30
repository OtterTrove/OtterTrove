// Playwright CLI against Vite. Check visible labels and the internal links separately.
async page => {
  const assert = (value, message) => { if (!value) throw Error(message); };
  const ids = ["f394c235", "beafface", "badc0ffe", "aabbccdd", "decafbad", "deadc0de"]
    .map(prefix => prefix + "-fa12-4ead-8a63-46b3872c2231");
  const [job, plan, media, scrape, other, scan] = ids;
  const digest = "cafe1412".repeat(8);
  const file = "DEMO-012-长文件名-" + "Video".repeat(21) + ".mkv";
  const names = { [media]: file, [other]: "DEMO-013" };
  const jobs = [
    { id: job, kind: "organize", payload: { plan_id: plan }, target_names: { [plan]: file } },
    { id: scrape, kind: "scrape", payload: { media_ids: [media, other, "missing"] }, target_names: names,
      result: { failures: [{ media_id: other, error: "未能读取文件" }] } },
    { id: scan, kind: "scan", payload: { library_id: "dir" }, target_names: { dir: "工作目录", [media]: file },
      result: { warnings: [{ media_id: media, error: "需要检查文件" }] } },
  ].map(row => ({ status: "running", created_at: 1, updated_at: 2, ...row }));
  const steps = [
    { name: media + ":javdb", status: "running", detail: { media_id: media, source: "javdb" } },
    { name: other, status: "failed", detail: { error: "未能读取文件" } },
    { name: "missing:translation", status: "failed", detail: {} },
  ];
  const errors = [];
  page.on("pageerror", error => errors.push(error.message));
  await page.route("**/api/v1/**", route => {
    const url = new URL(route.request().url());
    const path = url.pathname.slice(7);
    const send = json => route.fulfill({ json });
    if (path === "/events") return;
    if (path === "/auth/status") return send({ authenticated: true, initialized: true });
    if (path === "/health") return send({ version: "test" });
    if (path === "/settings") return send({ revision: 1, settings: {} });
    if (path === "/work-directories") return send([{ id: "dir", name: "工作目录", path: "/in" }]);
    if (path === "/workbench") return send({ total: 1, attention: [], media_counts: {}, job_counts: { running: 1 },
      active: { [job]: { phase: "move", size: 100, bytes: 77, completed: 0, total: 1 } } });
    if (path === "/jobs") return send({ items: url.searchParams.has("plan_id") ? [jobs[0]] : jobs, total: 3 });
    if (path === "/jobs/mapping") return send({ job: { id: "mapping", kind: "preview_nfo_mappings", status: "succeeded",
      payload: { selection: { movie_ids: [other] } }, target_names: names }, steps: [] });
    if (path === "/nfo-mappings/previews/mapping") return send({
      summary: { libraries: { dir: "示例库" }, files: 1, changed: 0, errors: 1 }, rules: [], processed: 1,
      items: [{ movie_id: other, title: other, error: "无法读取影片", library: "示例库" }],
    });
    if (path.startsWith("/jobs/")) {
      const id = path.split("/").pop();
      return send({ job: jobs.find(row => row.id === id), steps: id === scrape ? steps : [] });
    }
    if (path === "/plans/" + plan) return send({ id: plan, media_id: media, mode: "move", status: "executing",
      operations: [{ kind: "media", source: "/in/" + file, target: "/out/DEMO-012.mkv" }], conflicts: [] });
    if (path.endsWith("/journal")) return send({ operations: [{ position: 0, status: "prepared", digest,
      detail: { sha256: digest, source_sha256: digest, path: "/staging/" + plan, size: 9 } }], restore_checks: [] });
    if (path === "/media") return send({ items: [], total: 0 });
    if (path === "/media/" + media) return send({
      media: { id: media, identifier: "DEMO-012", library_id: "dir", metadata: {}, reviewed: {}, identification: {}, origins: {}, revision: 1 },
      plans: [{ id: plan, mode: "move", created_at: 1, status: "executing" }], files: [], sources: [],
    });
    return send({});
  });
  page.setDefaultTimeout(5000);
  const visit = hash => page.evaluate(h => location.hash = h, hash);
  const check = async where => {
    const contents = await page.locator("body").textContent();
    for (const token of [...ids, digest]) assert(!contents.includes(token.slice(0, 8)), where + " leaked " + token);
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), where + " page overflow");
    assert(!errors.length, errors.join(", "));
  };
  await page.goto("http://127.0.0.1:15174/#/jobs");
  for (const width of [1376, 390]) {
    await page.setViewportSize({ width, height: 880 });
    await page.emulateMedia({ colorScheme: width === 390 ? "dark" : "light", reducedMotion: "reduce" });
    await visit("#/jobs");
    const row = page.getByRole("row").filter({ hasText: "整理文件" });
    await row.getByText(file, { exact: true }).waitFor();
    await row.getByText("77%").waitFor();
    await page.getByText("DEMO-013 等 3 个媒体条目", { exact: false }).waitFor();
    assert(await page.locator(".table-wrap").evaluate(el => el.scrollWidth <= el.clientWidth + 1), "list overflow");
    assert(await row.locator(".status-badge").evaluate(el => el.clientHeight < 32), "status wrapped vertically");
    await check("list");
    await row.getByRole("button", { name: "查看详情" }).click();
    await page.waitForURL("**/#/jobs/" + job);
    await page.getByRole("heading", { name: "移动文件 · " + file }).waitFor();
    await check("detail");
    await page.getByRole("button", { name: "查看整理详情与文件记录" }).click();
    await page.locator(".page-heading").getByText(file, { exact: true }).waitFor();
    await page.getByText("查看记录", { exact: true }).click();
    await page.locator(".plan-history-row").getByText(/移动文件/).waitFor();
    await check("plan");
    await visit("#/jobs/" + scrape);
    await page.getByRole("button", { name: "审阅 " + file }).waitFor();
    await page.getByRole("heading", { name: "DEMO-013", exact: true }).waitFor();
    await page.getByRole("heading", { name: "第 3 个条目 · 翻译" }).waitFor();
    await check("scrape");
    await page.getByRole("button", { name: "审阅 " + file }).click();
    await page.waitForURL("**/#/media/" + media + "/review");
    await visit("#/media/" + media + "/review?section=plans");
    await page.locator(".plan-history-row").getByText(/移动文件/).waitFor();
    await check("history");
    await visit("#/jobs/mapping");
    await page.locator(".report").getByText("影片不可用").waitFor();
    await check("legacy NFO failure");
    await visit("#/jobs/" + scan);
    await page.getByText(file + " · 需要检查文件").waitFor();
    await check("scan");
    await visit("#/workbench");
    await page.locator(".activity-strip").getByText(file, { exact: true }).waitFor();
    await page.locator(".recent-row").getByText("整理文件 · " + file).waitFor();
    await check("workbench");
  }
  return "Job names, links, progress, warnings, journal and workbench passed at 1376 and 390px.";
}
