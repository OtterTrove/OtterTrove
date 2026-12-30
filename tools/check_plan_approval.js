// Run via Playwright CLI against the local Vite UI. All API traffic is intercepted.
async page => {
  const check = (ok, message) => { if (!ok) throw Error(message); };
  const btn = name => page.getByRole("button", { name, exact: true });
  const dialog = page.getByRole("dialog");
  const title = "测试用长标题".repeat(35);
  const items = ["ok", "retry", "stale", "conflict", "dup1", "dup2", "active", "empty"].map(id => ({
    id, identifier: "DEMO-" + id, library_id: "dir", grouping_state: "ready",
    metadata: id === "empty" ? {} : { title }, reviewed: {}, origins: {}, identification: {}, revision: 3,
    phase: id === "empty" ? "unscraped" : "review", stage: id === "empty" ? "not_scraped" : "scraped", file_count: 1,
  }));
  const processRows = [
    {...items[0], id:"working", identifier:"DEMO-working", phase:"needs_attention", activity:"organizing", activity_job_id:"job-retry"},
    {...items[0], id:"scraping", identifier:"DEMO-scraping", activity:"scraping", activity_job_id:"same-batch"},
    {...items[0], id:"indexed", identifier:"DEMO-indexed", phase:"organized", stage:"in_library"},
  ];
  const plans = new Map(), created = [], confirmed = [], submitted = [], scraped = [], abandoned = [], problems = [];
  const resetTasks = new Map();
  let mode = "move";
  let releaseLastPreview;
  let releaseRetry;
  const lastPreview = new Promise(resolve => { releaseLastPreview = resolve; });
  const retryResponse = new Promise(resolve => { releaseRetry = resolve; });
  page.on("pageerror", e => problems.push(e.message));
  page.setDefaultTimeout(6000);
  await page.route("**/api/v1/**", async route => {
    const req = route.request();
    const path = new URL(req.url()).pathname.slice(7);
    const [, kind, id, action] = path.split("/");
    const item = items.find(row => row.id === id);
    const send = (json, status = 200) => route.fulfill({json, status});
    if (req.method() === "POST") {
      if (kind === "media" && action === "plans") {
        created.push(id);
        if (id === "dup2") await lastPreview;
        const target = id === "dup1" ? "Shared" : id === "dup2" ? "shared" : id;
        const root = id === "retry" ? String.raw`\\?\UNC\sample\Output` : String.raw`\\?\E:\Working\Output`;
        const output = root + "\\" + title + target;
        const planId = mode === "copy" ? id + "-new" : id;
        const plan = {
          id: planId, media_id: id, format_version: 4, status: "draft", mode, media_revision: 3, config_revision: 1,
          operations: [{kind:"media", source:"/in/" + id, target:output, size:512}],
          destination: {root, directory:root + "\\" + target, library_name:"示例媒体库", matched:[]},
          native_move_targets: mode === "move" ? [output] : [],
          required_bytes:512,
          conflicts: id === "conflict" ? ["目标已存在"] : [],
        };
        plans.set(planId, plan);
        return send(plan, 201);
      }
      if (kind === "plans" && action === "confirm") {
        confirmed.push(id);
        if (id === "stale") return send({error:{message:"计划已失效"}}, 400);
        plans.get(id).status = "confirmed";
        return send(plans.get(id));
      }
      if (kind === "plans" && action === "abandon") {
        abandoned.push(id);
        plans.get(id).status = "abandoned";
        return send(plans.get(id));
      }
      if (path === "/jobs") {
        const body = req.postDataJSON();
        if (body.kind === "reset_organize") {
          resetTasks.set("reset-" + body.plan_id, {...body, done:false});
          return send({job_id:"reset-" + body.plan_id}, 202);
        }
        if (body.kind === "scrape") {
          scraped.push(...body.media_ids);
          return send({job_id:"job-scrape"}, 202);
        }
        if (body.kind !== "organize" || plans.get(body.plan_id)?.status !== "confirmed") problems.push("unapproved job");
        submitted.push([body.plan_id, req.headers()["idempotency-key"]]);
        if (body.plan_id === "retry" && submitted.length === 2) return route.abort();
        if (body.plan_id === "retry") await retryResponse;
        return send({job_id: "job-" + body.plan_id}, 202);
      }
      problems.push("unexpected write " + path);
      return route.abort();
    }
    if (path === "/health") return send({version:"2.0.0", platform:"linux"});
    if (path === "/auth/status") return send({authenticated:true, initialized:true});
    if (path === "/workbench") return send({
      job_counts:{running:1}, media_counts:{}, attention:[],
      active:{"job-retry":{kind:"organize",phase:"move",file:"demo.mp4",completed:1,total:3,bytes:512,size:1024,rate:256}},
    });
    if (path === "/work-directories") return send([{name:"示例", id:"dir", path:"/in"}]);
    if (path === "/media-libraries") return send([]);
    if (path === "/settings") return send({revision:1, settings:{}});
    if (path === "/jobs") {
      const planId = new URL(req.url()).searchParams.get("plan_id");
      const tasks = planId === "paused" ? [{id:"cancelled",status:"needs_attention",cancel_requested:true}] : [];
      return send({items:tasks, total:tasks.length});
    }
    if (path === "/jobs/job-scrape") return send({job:{id:"job-scrape", kind:"scrape", status:"succeeded", payload:{media_ids:["empty"]}}, steps:[]});
    if (path === "/jobs/job-paused" || path === "/jobs/job-published") return send({
      job:{id:path.split("/").at(-1),kind:"organize",status:"needs_attention",cancel_requested:true,
        error:"cancelled_at_safe_boundary",payload:{plan_id:path.endsWith("published") ? "published" : "paused-job"},created_at:1,updated_at:1},
      steps:[],
    });
    if (path === "/jobs/job-retry") return send({
      job: {id:"job-retry", kind:"organize", status:"running", payload:{plan_id:"retry"}, target_names:{retry:"DEMO-retry.mkv"}, created_at:1, updated_at:1},
      steps: [{name:"organize:files", status:"running", detail:{phase:"move", file:"demo.mp4", completed:1, total:3, bytes:512, size:1024}}],
    });
    if (kind === "jobs" && resetTasks.has(id)) {
      const task = resetTasks.get(id);
      return send({
        job:{id,kind:"reset_organize",status:task.done ? "succeeded" : "running",payload:{plan_id:task.plan_id},result:task.result,created_at:1,updated_at:1},
        steps:[{name:"organize:files",status:"running",detail:{phase:"reset_verify",file:"fixture.mp4",completed:0,total:1,bytes:512,size:1024}}],
      });
    }
    if (path === "/events") return;
    if (path === "/media") {
      const stage = new URL(req.url()).searchParams.get("stage");
      const rows = stage ? [...items, ...processRows].filter(row => row.stage === stage) : items;
      return send({items:rows, total:rows.length});
    }
    if (kind === "media" && item) {
      const existing = id === "active" ? {id:"busy",status:"confirmed"} : plans.get(id);
      return send({media:item, plans:existing ? [existing] : [], sources:[], files:[]});
    }
    if (kind === "plans") return send(action === "journal"
      ? {operations:["paused","paused-job","published"].includes(id)
        ? [{position:0,status:id === "published" ? "published" : "prepared",digest:"fixture"}] : [], restore_checks:[], live_file_check:false}
      : plans.get(id));
    return send({});
  });
  await page.setViewportSize({width:1376,height:900});
  await page.emulateMedia({colorScheme:"light", reducedMotion:"reduce"});
  await page.goto("http://127.0.0.1:15174/#/media");
  check((await page.getByRole("group",{name:"媒体处理阶段"}).getByRole("button").allTextContents()).map(text => text.trim()).join() === "全部,未刮削,刮削完成,已入库", "wrong stage filters");
  await btn("刮削完成").click();
  const working = page.getByRole("row").filter({hasText:"DEMO-working"});
  await working.getByText("刮削完成",{exact:true}).waitFor();
  await working.getByText("整理中",{exact:true}).waitFor();
  const scraping = page.getByRole("row").filter({hasText:"DEMO-scraping"});
  await scraping.getByText("刮削中",{exact:true}).waitFor();
  check(await scraping.getByText("刮削完成",{exact:true}).count()===0,"current item had conflicting scrape states");
  await page.setViewportSize({width:390,height:844});
  check(await page.locator(".table-wrap").evaluate(el => el.scrollWidth <= el.clientWidth + 1), "narrow stage table overflow");
  await working.getByRole("button",{name:"查看进度",exact:true}).waitFor();
  await page.setViewportSize({width:1376,height:900});
  await btn("已入库").click();
  await page.getByRole("row").filter({hasText:"DEMO-indexed"}).getByText("已入库",{exact:true}).waitFor();
  await btn("全部").click();
  await page.getByRole("row").filter({hasText:"DEMO-empty"}).getByRole("button",{name:"刮削",exact:true}).click();
  await page.waitForURL("**/#/jobs/job-scrape");
  check(scraped.join() === "empty" && !created.length && !submitted.length, "single scrape submitted file operations");
  await page.goto("http://127.0.0.1:15174/#/media");
  const first = page.getByRole("row").filter({hasText:"DEMO-ok"});
  await first.locator(".status-badge.success").filter({hasText:"刮削完成"}).waitFor();
  await first.getByRole("button",{name:"整理…"}).click();
  await btn("移动文件").waitFor();
  check((await dialog.innerText()).includes("删除源文件"), "move consequences missing");
  await dialog.getByText("目标位置 · 示例媒体库",{exact:true}).waitFor();
  await dialog.getByText(String.raw`E:\Working\Output\ok`,{exact:true}).waitFor();
  await dialog.getByText("同卷移动",{exact:false}).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({state:"hidden"});
  await first.getByRole("button",{name:"审阅"}).click();
  await btn("整理文件…").click();
  await btn("移动文件").waitFor();
  await btn("取消").click();
  await btn("返回文件整理").click();
  await btn("卡片视图").click();
  await page.locator(".media-card").first().getByRole("button",{name:"整理…"}).click();
  await btn("移动文件").waitFor();
  await btn("取消").click();
  check(created.join() === "ok" && !confirmed.length && !submitted.length, "cancel executed or regenerated draft");
  await btn("列表视图").click();
  await page.setViewportSize({width:390,height:844});
  await page.emulateMedia({colorScheme:"dark"});
  await page.getByRole("checkbox",{name:"选择当前页全部条目"}).check();
  await btn("批量整理…").click();
  await dialog.getByText("已检查 5 / 8 项 · 正在核对 DEMO-dup2").waitFor();
  check(await page.getByRole("progressbar",{name:"整理预览进度"}).getAttribute("value")==="5", "incorrect preview progress");
  await btn("后台继续预览").click();
  await dialog.waitFor({state:"hidden"});
  await page.getByRole("progressbar",{name:"后台整理进度"}).waitFor();
  await page.getByRole("button",{name:/查看整理预览进度/}).click();
  releaseLastPreview();
  await btn("移动文件（3 项）").waitFor();
  const preview = await dialog.innerText();
  for (const reason of ["目标已存在","本批次目标重名","已有未完成的整理记录","可以刮削标题"]) check(preview.includes(reason), reason);
  check(!created.includes("empty") && !created.includes("active"), "created plan for blocked item");
  check(await dialog.evaluate(el => el.scrollWidth <= el.clientWidth && el.getBoundingClientRect().bottom <= innerHeight), "narrow dialog overflow");
  await btn("移动文件（3 项）").click();
  await btn("重试提交 1 项").waitFor();
  check((await dialog.innerText()).includes("计划已失效"), "stale plan not reported");
  await btn("重试提交 1 项").click();
  await btn("关闭窗口，继续提交").click();
  await dialog.waitFor({state:"hidden"});
  await page.getByText("已选 7 项",{exact:true}).waitFor();
  await page.evaluate(() => { location.hash = "#/jobs/job-retry"; });
  const fileProgress = page.getByRole("progressbar",{name:"当前阶段的文件进度"});
  await fileProgress.waitFor();
  await page.getByRole("heading",{name:"移动文件 · DEMO-retry.mkv",exact:true}).waitFor();
  await page.getByText("移动，目标核对后删除源文件",{exact:true}).waitFor();
  await page.getByText(String.raw`\\sample\Output\retry`,{exact:false}).waitFor();
  check(await fileProgress.getAttribute("value") === "1", "wrong completed file count");
  check(await page.getByRole("progressbar",{name:"当前文件的读取或复制进度"}).getAttribute("value") === "512", "wrong byte count");
  await page.getByText("256 B/秒",{exact:true}).waitFor();
  check(await page.getByRole("progressbar",{name:"后台任务进度"}).getAttribute("value")==="512", "header lost byte progress");
  check(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),"narrow progress overflows");
  releaseRetry();
  await page.getByText("已提交 2 项整理任务，可在任务中心查看进度。",{exact:true}).waitFor();
  check(confirmed.join() === "ok,retry,stale", "wrong or repeated confirmation");
  check(submitted.map(row => row[0]).join() === "ok,retry,retry", "wrong or repeated job");
  check(submitted[1][1] && submitted[1][1] === submitted[2][1] && submitted[0][1] !== submitted[1][1], "retry identity lost");
  check(page.url().endsWith("/jobs/job-retry"), "background submission changed the page");
  const finishReset = async (id, nextId) => {
    await page.waitForURL("**/#/jobs/reset-" + id);
    await dialog.waitFor({state:"hidden"});
    await page.getByRole("heading",{name:"核对源文件和暂存文件",exact:true}).waitFor();
    const task = resetTasks.get("reset-" + id);
    check(task.preview === !!nextId && plans.get(id).status !== "abandoned", "reset ran before the background worker");
    task.done = true;
    task.result = {media_id:plans.get(id).media_id,preview_plan_id:nextId};
    if (nextId) plans.set(nextId, {...plans.get(id),id:nextId,mode,config_revision:1,status:"draft"});
    plans.get(id).status = "abandoned";
    await btn("刷新状态").click();
    await btn(nextId ? "查看新预览" : "返回审阅").click();
  };
  plans.set("old", {...plans.get("ok"), id:"old", config_revision:0, status:"confirmed"});
  mode = "copy";
  await page.evaluate(() => { location.hash = "#/plans/old"; });
  await btn("重置整理").click();
  await btn("重置并预览").click();
  await finishReset("old", "ok-new");
  await page.waitForURL("**/#/plans/ok-new");
  await btn("复制文件").waitFor();
  check(!abandoned.length && submitted.length === 3, "stale-plan preview ran synchronously");
  await page.getByText("本次复制保留源文件。",{exact:true}).waitFor();
  plans.set("paused", {...plans.get("ok-new"), id:"paused", status:"needs_attention"});
  mode = "move";
  await page.evaluate(() => { location.hash = "#/plans/paused"; });
  await page.getByRole("heading",{name:"整理已取消",exact:true}).waitFor();
  await btn("继续复制").waitFor();
  await btn("重置整理").click();
  await btn("重置并预览").click();
  await finishReset("paused", "ok");
  await page.waitForURL("**/#/plans/ok");
  await btn("移动文件").waitFor();
  check(!abandoned.length && submitted.length === 3, "recovery preview started an unexpected task");
  plans.set("paused-job", {...plans.get("ok-new"), id:"paused-job", status:"needs_attention"});
  plans.set("published", {...plans.get("paused-job"), id:"published"});
  await page.evaluate(() => { location.hash = "#/jobs/job-published"; });
  await page.getByText("文件已开始写入目标位置，请继续原任务核对文件。",{exact:true}).waitFor();
  check(await btn("重置整理").isDisabled(), "published plan allows reset");
  await page.evaluate(() => { location.hash = "#/jobs/job-paused"; });
  await page.getByText("整理已取消，文件操作已停止。",{exact:true}).waitFor();
  check(!await page.getByText("cancelled_at_safe_boundary",{exact:true}).count(), "raw cancellation text remains visible");
  await btn("重置整理").click();
  await dialog.getByText(/源文件和已刮削、审阅的资料会保留/).waitFor();
  await btn("返回").click();
  check(!resetTasks.has("reset-paused-job"), "closing the reset confirmation submitted reset");
  await btn("重置整理").click();
  await btn("开始重置").click();
  await page.waitForURL("**/#/jobs/reset-paused-job");
  await page.evaluate(() => { location.hash = "#/media"; });
  await page.getByRole("heading",{name:"文件整理",exact:true}).waitFor();
  await page.evaluate(() => { location.hash = "#/jobs/reset-paused-job"; });
  await finishReset("paused-job");
  await page.waitForURL("**/#/media/ok/review");
  check(resetTasks.size === 3 && !abandoned.length && submitted.length === 3, "reset incorrectly submitted an organize job");
  check(!problems.length, problems.join("\n"));
  return "Stage filters, live states, background submission, localized cancellation, safe reset and return to review passed.";
}
