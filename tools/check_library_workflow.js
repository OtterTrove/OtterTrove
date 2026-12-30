// Open a Vite preview in Playwright CLI, then run this file with run-code --filename.
async (page) => {
  const base = new URL(page.url()).origin + "/";
  const assert = (value, message) => {
    if (!value) throw new Error(message);
  };
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  const directories = ["one", "two", "three"].map((id, index) => ({
    id,
    name: "原始影片工作目录 " + (index + 1),
    path: "/srv/very/long/中文工作目录/还有很长的一层路径/" + id.repeat(14),
  }));
  const libraries = [{ id: "main", name: "主媒体库", path: "/srv/library", is_default: true }];
  const movie = { id: "movie", library_id: "main", library_name: "主媒体库", title: "原始样片", original_title: "Original", identifier: "ABC-123", year: "2025", video_count: 2, has_poster: true, age_restricted: true };
  const advancedExpression = "年份:2025 且 (演员:甲 或 演员:乙)";
  const actorSuggestion = '甲 "样本"';
  const studioSuggestion = "Sample Studio East";
  const suggestionRequests = [];
  const movies = [
    movie,
    { ...movie, id: "general", title: "普通样片", original_title: "General", identifier: "ABC-124", age_restricted: false },
    { ...movie, id: "unrated", title: "未分级样片", original_title: "Unrated", identifier: "ABC-125", age_restricted: false },
    { ...movie, id: "no-poster", title: "无海报样片".repeat(24), original_title: "No artwork", identifier: "ABC-126", has_poster: false, age_restricted: true },
  ];
  let nfoPatch;
  let posterRequests = 0;
  const files = [1, 2].map(disc => ({ disc, name: `ABC-123-CD${disc}.mkv`, path: `/srv/library/原始样片/ABC-123-CD${disc}.mkv`, size: 12000, format: "mkv" }));
  const settings = { minimum_size: 0, scanner: { extensions: ["mkv"], ignored_identifier_patterns: [], ignored_directories: [] }, source_options: {}, source_orders: {}, output: {}, sources: [], mode: "copy", output_rules: [
    { name: "年度", enabled: true, mode: "all", path: "/srv/a", conditions: [{ field: "year", value: "2025" }] },
    { name: "发行商", enabled: true, mode: "any", path: "/srv/b", conditions: [{ field: "publisher", value: "示例发行商" }] },
  ] };
  const jobs = [];
  let retries = 0;
  let paged = false;
  let writes = 0;
  let revision = 1;
  await page.route("**/api/v1/**", async route => {
    const request = route.request();
    const url = new URL(request.url());
    const path = url.pathname.slice(7);
    let body;
    if (path === "/health") body = { version: "test", native_picker: false };
    else if (path === "/auth/status") body = { authenticated: true, initialized: true, local_available: false };
    else if (path === "/work-directories") body = directories;
    else if (path === "/media-libraries") body = libraries;
    else if (path === "/workbench") body = { media_counts: {}, job_counts: {}, attention: [], total: 0 };
    else if (path === "/jobs" && request.method() === "POST") {
      jobs.push(request.postDataJSON());
      body = { job_id: `job-${jobs.length}` };
    } else if (path.endsWith("/retry")) {
      retries++;
      body = { job_id: path.split("/")[2] };
    } else if (path.startsWith("/jobs/job-")) {
      body = {
        job: { id: path.split("/")[2], ...jobs.at(-1), payload: jobs.at(-1), status: retries ? "succeeded" : "partially_completed", result: { succeeded: 1 }, created_at: 1, updated_at: 1 },
        steps: [{ name: "movie", status: "partially_completed", detail: { title: movie.title,
          targets: [
            { name: "movie.nfo", asset: "nfo", done: true, changed: true },
            { name: "海报".repeat(40) + ".jpg", asset: "poster", error: "海报下载失败" },
          ],
        } }],
      };
    } else if (path === "/settings") {
      if (request.method() === "PUT") {
        settings.output_rules = request.postDataJSON().settings.output_rules;
        revision++;
        writes++;
      }
      body = { settings, revision };
    } else if (path === "/events") {
      return;
    } else if (path === "/library-filter-values") {
      const field = url.searchParams.get("field");
      const q = url.searchParams.get("q");
      suggestionRequests.push({ field, q, library: url.searchParams.get("library_id") });
      if (q === "候选服务故障") return route.fulfill({ status: 503, json: { error: { message: "暂时不可用" } } });
      body = q === "无候选样本" ? [] : field === "演员" ? (q ? [actorSuggestion] : [actorSuggestion, "乙"]) : [studioSuggestion];
    } else if (path === "/library-movies") {
      const term = url.searchParams.get("q");
      const offset = Number(url.searchParams.get("offset"));
      const expression = url.searchParams.get("filter_expr");
      if (expression && ![advancedExpression, "年份:1900"].includes(expression)) {
        return route.fulfill({ status: 400, json: { error: { message: "筛选表达式第 11 个字符：未知字段，见语法帮助" } } });
      }
      const catalog = paged ? Array.from({ length: 42 }, (_, i) => ({ ...movie, id: "page-" + i, title: "跨页中文测试影片 " + i, has_poster: false })) : movies;
      const matches = expression === "年份:1900" ? [] : expression ? catalog.slice(0, paged ? 39 : 2) : catalog;
      const items = matches.filter(item => !term || [item.title, item.original_title, item.identifier].join(" ").includes(term));
      body = { items: items.slice(offset, offset + 36), total: items.length, limit: 36, offset };
    } else if (path === "/library-movies/movie/nfo") {
      if (request.method() === "PATCH") {
        nfoPatch = request.postDataJSON();
        body = {updated: 2, failures: [], rules_error: null};
      } else {
        body = {revision, directory: "/srv/library/原始样片", primary:"movie.nfo", rules:[],
          files:["movie.nfo","ABC-123-CD2.nfo"].map((name,i)=>({name,digest:"digest"+i,
            fields:{title:"原始样片",genre:["Apple"],output_tags:["Sample","保留"],actress:["演员"],director:[]}}))};
      }
    } else if (path === "/library-movies/movie") {
      body = { ...movie, directory: "/srv/library/原始样片", metadata: { plot: "本地测试样本", publisher: "示例发行商" }, files, nfo: "<movie><title>原始样片</title></movie>" };
    } else if (path.startsWith("/library-movies/") && path.endsWith("/poster")) {
      posterRequests++;
      return route.fulfill({ contentType: "image/png", body: Buffer.from("iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+a2W0AAAAASUVORK5CYII=", "base64") });
    } else if (path.endsWith("/videos/0")) {
      body = { duration_ms: 44000, width: 1920, height: 1080, video_codec: "AVC", audio_codecs: ["AAC"] };
    } else if (path.endsWith("/videos/1")) {
      return route.fulfill({ status: 400, json: { error: { message: "无法读取视频参数" } } });
    } else {
      body = { items: [], total: 0, limit: 50, offset: 0 };
    }
    return route.fulfill({ json: body });
  });
  const button = (name) => page.getByRole("button", { name, exact: true });
  async function noOverflow() {
    assert(await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth), "页面横向溢出");
  }
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto("about:blank");
  await page.goto(base + "#/media");
  await button("扫描目录").click();
  await page.getByRole("checkbox", { name: /工作目录 1/ }).check();
  await page.getByRole("checkbox", { name: /工作目录 3/ }).check();
  await button("扫描 2 个目录").click();
  const scanResults = page.getByRole("region", { name: "目录扫描" });
  await scanResults.getByRole("link", { name: "查看任务" }).nth(1).waitFor();
  assert(page.url().endsWith("#/media"), "提交扫描后离开了文件整理页");
  assert(jobs.map(job => job.library_id).sort().join(",") === "one,three", "多选扫描范围错误");
  await page.setViewportSize({ width: 390, height: 840 });
  await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
  await page.goto(base + "#/media");
  await button("扫描目录").click();
  await page.getByRole("checkbox", { name: "全选", exact: true }).check();
  await button("扫描 3 个目录").waitFor();
  await noOverflow();
  await button("取消").click();
  assert(jobs.length === 2, "取消扫描提交了任务");
  await page.goto(base + "#/settings/output-rules");
  await button("将规则 2 上移").click();
  await button("保存设置").click();
  await page.waitForFunction(() => !document.querySelector(".settings-save-bar"));
  assert(writes === 1 && settings.output_rules[0].name === "发行商", "键盘可访问的规则排序未保存");
  await page.getByRole("button", { name: /关闭通知：设置已保存/ }).click();
  await noOverflow();
  await page.evaluate(() => localStorage.removeItem("ottertrove:posterBlur"));
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.emulateMedia({ colorScheme: "light" });
  await page.goto(base + "#/library");
  await page.reload();
  const posterMode = page.getByRole("radiogroup", { name: "海报打码", exact: true });
  const modeRadio = label => posterMode.getByRole("radio", { name: label, exact: true });
  async function assertPosterBlur(selector, blurred) {
    const img = page.locator(selector);
    await img.waitFor();
    const filter = await img.evaluate(el => getComputedStyle(el).filter);
    assert(blurred ? filter.startsWith("blur(") : filter === "none", `${selector} 的模糊状态错误：${filter}`);
  }
  async function setPosterMode(label) {
    await modeRadio(label).click();
    assert(await modeRadio(label).isChecked(), `未选择${label}`);
  }
  async function assertPosterModeFits() {
    assert(await posterMode.locator("label").evaluateAll(stops => stops.every(el => el.scrollWidth <= el.clientWidth)), "海报打码档位文字被截断");
  }
  assert(await modeRadio("全部打码").isChecked(), "首次进入未默认全部打码");
  for (const { id, has_poster } of movies) {
    if (has_poster) await assertPosterBlur(`#movie-${id} img`, true);
  }
  await page.locator("#movie-no-poster .library-poster svg").waitFor();
  assert(await page.locator("#movie-no-poster strong").evaluate(el =>
    el.title === el.textContent && el.clientHeight <= 2 * parseFloat(getComputedStyle(el).lineHeight) + 1
  ), "长片名未限制为两行或缺少完整标题");
  const initialPosterRequests = posterRequests;
  await modeRadio("全部打码").focus();
  await page.keyboard.press("ArrowRight");
  const adultMode = modeRadio("仅成人影片打码");
  assert(await adultMode.isChecked(), "键盘未切换到仅成人影片打码");
  const focus = await adultMode.evaluate(el => ({
    active: el === document.activeElement,
    outline: getComputedStyle(el.parentElement).outlineStyle,
  }));
  assert(focus.active && focus.outline === "solid", "键盘焦点没有可见的标识");
  await assertPosterBlur("#movie-movie img", true);
  await assertPosterBlur("#movie-general img", false);
  await assertPosterBlur("#movie-unrated img", false);
  assert(posterRequests === initialPosterRequests, "切换打码方式重新请求了海报");
  await noOverflow();
  await page.setViewportSize({ width: 390, height: 840 });
  await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
  await page.reload();
  assert(await adultMode.isChecked(), "重新载入后打码偏好丢失");
  const transition = await posterMode.locator(".film-selection").evaluate(el => getComputedStyle(el).transitionDuration);
  assert(transition === "0s", "减少动态效果时仍有档位滑动动画");
  await assertPosterBlur("#movie-movie img", true);
  await assertPosterModeFits();
  await noOverflow();
  await page.getByRole("textbox", { name: "搜索影片" }).fill("Original");
  await page.waitForURL("**/*q=Original");
  await button("高级筛选").focus();
  await page.keyboard.press("Enter");
  const filterInput = page.getByRole("textbox", { name: "筛选表达式" });
  const keys = page.getByRole("group", { name: "添加筛选条件" });
  const chips = page.getByRole("group", { name: "筛选表达式" }).getByRole("button", { name: /^编辑条件 / });
  const selectedChip = value => page.getByRole("button", { name: new RegExp("^选择条件 .* " + value + "$") });
  const openText = async () => {
    if (!await filterInput.isVisible()) await button("文本编辑").click();
  };
  assert(await keys.getByRole("button", { name: "演员", exact: true }).evaluate(el => el === document.activeElement), "展开后未聚焦第一个字段");
  await openText();
  await filterInput.waitFor();
  assert(await filterInput.evaluate(el => el === document.activeElement), "展开高级筛选后未聚焦输入框");
  assert(await filterInput.evaluate(el => getComputedStyle(el).outlineStyle === "solid"), "筛选输入框的键盘焦点不可见");
  const actorList = page.getByRole("listbox", { name: "演员候选值" });
  await filterInput.fill("演员：");
  await actorList.getByRole("option", { name: "乙" }).waitFor();
  await filterInput.dispatchEvent("compositionstart");
  await actorList.waitFor({ state: "hidden" });
  await filterInput.dispatchEvent("compositionend");
  await actorList.waitFor();
  await filterInput.press("Escape");
  await actorList.waitFor({ state: "hidden" });
  assert(await filterInput.inputValue() === "演员：", "关闭联想改变了表达式");

  const beforeActor = "年份:2017 且 (演员:";
  const afterActor = ' 或 片商:"另一家片商")';
  await filterInput.fill(beforeActor + "甲甲" + afterActor);
  await filterInput.evaluate((el, caret) => {
    el.setSelectionRange(caret, caret);
    el.dispatchEvent(new Event("select"));
  }, beforeActor.length + 1);
  const actorOption = actorList.getByRole("option", { name: actorSuggestion, exact: true });
  await actorOption.waitFor();
  assert(suggestionRequests.at(-1).q === "甲", "联想没有使用光标前的输入");
  await noOverflow();
  await filterInput.press("ArrowDown");
  assert(await actorOption.getAttribute("aria-selected") === "true", "方向键没有选中候选");
  await filterInput.press("Enter");
  await actorList.waitFor({ state: "hidden" });
  assert(await filterInput.inputValue() === beforeActor + JSON.stringify(actorSuggestion) + afterActor, "选取演员没有正确转义或误改了其他条件");
  assert(await filterInput.evaluate(el => el === document.activeElement), "采用候选后输入框失焦");

  await filterInput.fill('简介:"演员:甲"');
  await filterInput.press("ArrowLeft");
  assert(await actorList.count() === 0, "引号里的字段名触发了联想");

  await filterInput.fill("");
  await keys.getByRole("button", { name: "演员", exact: true }).click();
  const actorCapsule = page.getByRole("combobox", { name: "演员", exact: true });
  await actorCapsule.fill("甲");
  await actorOption.waitFor();
  assert(await actorCapsule.evaluate(el => document.activeElement === el), "选择字段后胶囊输入框未聚焦");
  await actorCapsule.fill("无候选样本");
  await page.getByText("没有匹配的候选值，可手动输入").waitFor();
  await actorCapsule.fill("候选服务故障");
  await page.getByText("候选值加载失败，可手动输入").waitFor();
  assert(await button("加入").isEnabled(), "候选服务故障时不能手动输入");
  await actorCapsule.fill("甲");
  await actorOption.waitFor();
  await noOverflow();
  await actorCapsule.press("ArrowDown");
  await actorCapsule.press("Enter");
  const actorChip = chips.filter({ hasText: actorSuggestion });
  await actorChip.waitFor();
  assert(await actorChip.locator(".expression-key").innerText() === "演员", "胶囊缺少字段名称");
  const separateKeyBackground = await actorChip.evaluate(el =>
    getComputedStyle(el.querySelector(".expression-key")).backgroundColor !== getComputedStyle(el).backgroundColor
  );
  assert(separateKeyBackground, "字段名称和字段值没有使用不同底色");
  await keys.getByRole("button", { name: "标题", exact: true }).click();
  const titleCapsule = page.getByRole("textbox", { name: "标题", exact: true });
  await titleCapsule.fill("示例 标题");
  assert(await button("应用筛选").isDisabled(), "未确认的胶囊输入可以被误提交");
  await titleCapsule.press("Enter");
  const titleChip = chips.filter({ hasText: "示例 标题" });
  await titleChip.waitFor();
  await titleChip.dragTo(actorChip);
  assert(await titleChip.getAttribute("data-condition-index") === "0", "拖动没有移动整颗胶囊");
  await noOverflow();
  await titleChip.press("Alt+ArrowRight");
  assert((await chips.first().innerText()).includes(actorSuggestion), "键盘无法重排胶囊");
  await titleChip.click();
  const longTitle = "超长标题".repeat(26);
  await titleCapsule.fill(longTitle);
  await titleCapsule.press("Enter");
  await chips.filter({ hasText: longTitle }).waitFor();
  await noOverflow();
  await openText();
  assert(await filterInput.inputValue() === "演员:" + JSON.stringify(actorSuggestion) + ' 且 标题~' + longTitle, "点击胶囊改值时改变了其他条件");
  await filterInput.fill('演员:"甲"或 片商:乙');
  await button("胶囊编辑").click();
  await chips.filter({ hasText: "片商" }).press("Alt+ArrowLeft");
  await openText();
  assert(await filterInput.inputValue() === '片商:乙 或 演员:"甲"', "拖动后值与相邻逻辑词粘连");

  assert(await keys.getByRole("button").count() === 15, "有字段仍被折叠");
  const matchBy = async (label, option) => {
    await page.getByRole("combobox", { name: label + "匹配方式" }).click();
    await page.getByRole("option", { name: option, exact: true }).click();
  };
  await filterInput.fill('rating = 8 且 标题~"样片 A"');
  await button("胶囊编辑").click();
  await button("编辑条件 评分 = 8").click();
  await matchBy("评分", "大于等于");
  await button("确认").click();
  await button("编辑条件 标题 ~ 样片 A").click();
  await matchBy("标题", "完全匹配");
  await button("确认").click();
  await keys.getByRole("button", { name: "导演", exact: true }).click();
  await matchBy("导演", "有值");
  await button("加入").click();
  await openText();
  assert(await filterInput.inputValue() === 'rating >= 8 且 标题:"样片 A" 且 导演:?', "编辑比较方式时丢失别名、间距、引号或有值条件");
  await button("胶囊编辑").click();
  await button("编辑条件 导演 : 有值").click();
  await matchBy("导演", "包含");
  await page.getByRole("combobox", { name: "导演", exact: true }).fill("?");
  await button("确认").click();
  await openText();
  assert((await filterInput.inputValue()).endsWith('导演~"?"'), "字面问号被当作有值条件");
  await noOverflow();
  await filterInput.fill("年份:2025 且 演员:甲 且 演员:乙");
  await button("胶囊编辑").click();
  await page.getByRole("button", { name: "将且改为或", exact: true }).last().click();
  await button("选择条件").click();
  await selectedChip("2025").click();
  await selectedChip("乙").click();
  assert(await button("加括号").isDisabled(), "非连续选择可以加括号");
  await selectedChip("2025").click();
  await selectedChip("甲").click();
  await button("加括号").click();
  await button("取反").click();
  assert(await selectedChip("乙").getAttribute("aria-pressed") === "true", "取反后选中状态丢失");
  assert(await button("去括号").isDisabled(), "可以拆开直接取反的括号");
  await button("取消取反").click();
  await button("去括号").click();
  await button("取反").click();
  await button("结束选择").click();
  await noOverflow();
  await openText();
  assert(await filterInput.inputValue() === "年份:2025 且 非 (演员:甲 或 演员:乙)", "切换连接词、加括号或取反产生了错误表达式");

  await button("胶囊编辑").click();
  await button("选择条件").click();
  await selectedChip("2025").click();
  await selectedChip("甲").click();
  assert(await button("取反").isDisabled(), "跨组选择可以拆开正被取反的组");
  await selectedChip("甲").click();
  await button("取反").click();
  await button("结束选择").click();
  await openText();
  assert((await filterInput.inputValue()).startsWith("非 年份:2025"), "单个条件未能取反");

  const groups = page.getByRole("group", { name: "括号分组", exact: true });
  await filterInput.fill("演员:甲 或 (actor:乙 且 年份:2025)");
  await button("胶囊编辑").click();
  assert(await groups.count() === 1 && await groups.getByRole("button", { name: "编辑条件 演员 : 乙" }).count() === 1, "括号没有包住组内胶囊");
  const colors = await chips.locator(".expression-key").evaluateAll(els => els.map(el => getComputedStyle(el).backgroundColor));
  assert(colors[0] === colors[1] && colors[0] !== colors[2], "同字段配色不一致或不同字段配色相同");
  await noOverflow();

  await openText();
  await filterInput.fill("片商:乙 或 非 ((演员:甲 且 年份:2025)) 且 标题~样片");
  await button("胶囊编辑").click();
  assert(await groups.count() === 2, "嵌套括号没有生成两层胶囊");
  await button("删除条件 年份 : 2025").click();
  assert(await groups.count() === 2, "还有条件的分组被提前删除");
  await button("删除条件 演员 : 甲").click();
  assert(await groups.count() === 0, "删除最后一个条件后留有空括号");
  const nextCondition = chips.filter({ hasText: "样片" });
  assert(await nextCondition.evaluate(el => el === document.activeElement), "删除后未把焦点移到相邻条件");
  await openText();
  assert(await filterInput.inputValue() === "片商:乙 或 标题~样片", "删除空分组后残留连接词或非");
  await button("胶囊编辑").click();
  await button("删除条件 片商 : 乙").click();
  await nextCondition.click();
  await titleCapsule.fill("尚未确认的标题");
  await button("删除条件 标题 ~ 样片").click();
  await page.getByText("点击上方字段添加条件", { exact: true }).waitFor();
  assert(await titleCapsule.count() === 0, "删除正在编辑的条件后残留输入框");
  assert(await keys.getByRole("button", { name: "演员", exact: true }).evaluate(el => el === document.activeElement), "删除最后一个胶囊后失焦");
  await openText();
  await filterInput.fill("年份:2025 且 非 (演员:甲 或 演员:乙) 或 片商:示例");
  await button("胶囊编辑").click();
  const groupHandle = button("选择括号分组");
  const frame = await groups.boundingBox();
  await groups.click({ position: { x: 2, y: frame.height / 2 } });
  assert(await groupHandle.getAttribute("aria-pressed") === "true", "点击外框没有选中整组");
  assert(await selectedChip("甲").getAttribute("aria-pressed") === "true", "外框选中后组内成员未选中");
  await groupHandle.dragTo(selectedChip("2025"));
  await openText();
  assert(await filterInput.inputValue() === "非 (演员:甲 或 演员:乙) 且 年份:2025 或 片商:示例", "拖动整组时改变了组内连接词或漏掉非");
  await button("胶囊编辑").click();
  await groupHandle.press("Alt+ArrowRight");
  await button("删除括号分组").click();
  await openText();
  assert(await filterInput.inputValue() === "年份:2025 或 片商:示例", "删除整组后留有非或无效连接词");
  await filterInput.fill("");

  for (const [label, bad, error] of [
    ["年份", "12x4", "请输入四位年份"],
    ["评分", "fff", "请输入非负数字作为评分"],
    ["时长", "-4", "请输入非负分钟数"],
  ]) {
    await keys.getByRole("button", { name: label, exact: true }).click();
    const value = page.getByRole("textbox", { name: label, exact: true });
    await value.fill(bad);
    await value.press("Enter");
    await page.getByRole("alert").filter({ hasText: error }).waitFor();
    assert(await filterInput.inputValue() === "", "无效数值被加入表达式");
    await button("取消添加条件").click();
  }

  const openDate = () => keys.getByRole("button", { name: "发行日期", exact: true }).click();
  const precision = page.getByRole("combobox", { name: "发行日期精度" });
  const dateYear = page.getByRole("textbox", { name: "发行日期年份" });
  const dateMonth = page.getByRole("textbox", { name: "发行日期月份" });
  const dateDay = page.getByRole("textbox", { name: "发行日期日" });
  await openDate();
  assert(await precision.inputValue() === "1" && await dateMonth.count() === 0, "发行日期未默认按年");
  await dateYear.fill("2024");
  await dateYear.press("Enter");
  await openDate();
  await precision.selectOption("2");
  await dateYear.fill("2024");
  await dateMonth.fill("2");
  await dateMonth.press("Enter");
  await openDate();
  await precision.selectOption("3");
  await dateYear.fill("2024");
  await dateMonth.fill("2");
  await dateDay.fill("30");
  await dateDay.press("Enter");
  await page.getByRole("alert").filter({ hasText: "该月份没有这一天" }).waitFor();
  await noOverflow();
  await dateDay.fill("29");
  await dateDay.press("Enter");
  await keys.getByRole("button", { name: "简介", exact: true }).click();
  const plot = page.getByRole("textbox", { name: "简介", exact: true });
  assert(await page.locator(".condition-relation").innerText() === "包含", "简介输入缺少包含关系提示");
  await plot.fill("示例片段");
  await plot.press("Enter");
  await page.locator(".expression-operator").filter({ hasText: "包含" }).waitFor();
  await openText();
  assert(await filterInput.inputValue() === "发行日期:2024 且 发行日期:2024-02 且 发行日期:2024-02-29 且 简介~示例片段", "日期精度或简介关系序列化错误");
  await filterInput.fill("演员:甲 或 演员:乙");
  await keys.getByRole("button", { name: "时长", exact: true }).click();
  await page.getByRole("textbox", { name: "时长", exact: true }).fill("90");
  await button("加入").click();
  await openText();
  assert(await filterInput.inputValue() === "(演员:甲 或 演员:乙) 且 时长:90", "添加胶囊改变了已有 OR 分组的含义");
  await button("胶囊编辑").click();
  await chips.filter({ hasText: "90" }).press("Alt+ArrowLeft");
  await openText();
  assert(await filterInput.inputValue() === "(演员:甲 或 时长:90) 且 演员:乙", "移动胶囊时运算符或括号发生了变化");
  await filterInput.fill("(演员:甲 或 演员:乙) 且 时长:90");
  await keys.getByRole("button", { name: "发行商", exact: true }).click();
  const publisherCapsule = page.getByRole("combobox", { name: "发行商", exact: true });
  await publisherCapsule.fill("出版");
  await button("取消添加条件").click();
  assert(await publisherCapsule.count() === 0, "取消后胶囊没有关闭");
  assert(await filterInput.inputValue() === "(演员:甲 或 演员:乙) 且 时长:90", "取消胶囊改变了已添加条件");
  assert(!new URL(page.url()).hash.includes("filter_expr"), "加入胶囊时提前应用了筛选");

  await page.getByText("语法帮助", { exact: true }).click();
  await noOverflow();
  await filterInput.fill("年份:1900");
  await filterInput.press("Control+Enter");
  await page.getByRole("heading", { name: "没有匹配的影片" }).waitFor();
  await button("胶囊编辑").click();
  await button("删除条件 年份 : 1900").click();
  await button("应用筛选").click();
  await page.locator("#movie-movie").waitFor();
  assert(!new URL(page.url()).hash.includes("filter_expr"), "应用删除最后一条条件后旧筛选仍然生效");
  await openText();
  await filterInput.fill(advancedExpression);
  await button("应用筛选").click();
  const filterParams = url => new URLSearchParams(url.hash.split("?")[1]);
  await page.waitForURL(url => filterParams(url).get("filter_expr") === advancedExpression);
  assert(await page.locator(".poster-grid li").count() === 1, "关键词和表达式结果没有取交集");
  await button("高级筛选（已启用）").click();
  await filterInput.waitFor({ state: "hidden" });
  await button("高级筛选（已启用）").click();
  await filterInput.fill("年份:2025 且 未知:甲");
  await button("应用筛选").click();
  await page.getByRole("alert").filter({ hasText: "第 11 个字符" }).waitFor();
  assert(await filterInput.getAttribute("aria-invalid") === "true", "表达式错误未关联到输入框");
  assert((await filterInput.inputValue()).includes("未知:甲"), "表达式校验失败后草稿丢失");
  assert(filterParams(new URL(page.url())).get("filter_expr") === advancedExpression, "无效表达式替换了当前筛选");
  await noOverflow();
  await button("撤销修改").click();
  assert(await filterInput.inputValue() === advancedExpression && await button("应用筛选").isDisabled(), "未恢复已生效的筛选表达式");
  assert(await filterInput.getAttribute("aria-invalid") === "false", "撤销后仍显示表达式错误");
  await page.reload();
  await chips.first().waitFor();
  await openText();
  assert(await filterInput.inputValue() === advancedExpression, "刷新后表达式丢失");
  await page.locator(".poster-grid img").waitFor();
  await page.getByRole("link", { name: /原始样片/ }).click();
  await assertPosterBlur(".collection-detail img", true);
  await assertPosterModeFits();
  await setPosterMode("全部不打码");
  await assertPosterBlur(".collection-detail img", false);
  await page.getByText("1920 × 1080", { exact: false }).waitFor();
  await page.getByText("视频参数不可用", { exact: false }).waitFor();
  await page.getByText("查看原始 NFO").click();
  await page.getByText("<movie><title>原始样片</title></movie>", { exact: true }).waitFor();
  await button("编辑 NFO").click();
  const genre = page.getByRole("combobox", { name: "类别 1", exact:true });
  await genre.fill("苹果");
  await button("移除标签 1").click();
  await page.getByRole("checkbox", {name:/同步修改到其他/}).check();
  await page.getByRole("checkbox", {name:"记住我的选项"}).check();
  await button("核对修改").click();
  await button("返回编辑").click();
  assert(await genre.inputValue()==="苹果","返回后丢失类别");
  await button("核对修改").click();
  const remove = page.getByRole("checkbox", { name:"Sample → 移除" });
  assert(!(await remove.isChecked()), "不应自动加入删除规则");
  await page.getByRole("checkbox", {name:"Apple → 苹果"}).check();
  await noOverflow();
  await button("保存并添加映射").click();
  await page.getByRole("dialog",{name:"核对 NFO 修改"}).waitFor({state:"hidden"});
  assert(nfoPatch.rules.length===1 && nfoPatch.rules[0].scope==="genre" && nfoPatch.rules[0].target==="苹果", "映射建议不正确");
  assert(nfoPatch.fields.output_tags.join()==="保留" && !nfoPatch.fields.title && Object.keys(nfoPatch.digests).length===2,"分盘编辑范围错误");
  await button("编辑 NFO").click();
  assert(await page.getByRole("checkbox",{name:/同步修改到其他/}).isChecked(),"未记住同步选项");
  await genre.fill("草稿");
  await button("取消").click();
  await button("放弃修改").click();
  await button("重新刮削").click();
  await page.getByRole("radio", { name: "仅更新 NFO" }).check();
  await noOverflow();
  await button("取消").click();
  assert(jobs.length === 2, "取消重新刮削提交了任务");
  await noOverflow();
  await page.getByRole("link", { name: "返回媒体库", exact: true }).click();
  assert(await page.getByRole("textbox", { name: "搜索影片" }).inputValue() === "Original", "返回后搜索丢失");
  await openText();
  assert(await filterInput.inputValue() === advancedExpression, "详情返回后表达式丢失");
  assert(await modeRadio("全部不打码").isChecked(), "详情和列表的打码档位不一致");
  await assertPosterBlur("#movie-movie img", false);
  await setPosterMode("全部打码");
  await assertPosterBlur("#movie-movie img", true);
  await button("刷新全部媒体库").click();
  await page.getByRole("button", { name: "关闭通知：已提交 1 个媒体库的刷新任务。" }).waitFor();
  assert(jobs.at(-1).media_library_id === "main", "媒体库刷新范围错误");
  await page.getByRole("link", { name: /原始样片/ }).click();
  await button("重新刮削").click();
  await page.getByRole("radio", { name: "仅重新获取海报" }).check();
  await button("提交重新刮削").click();
  await button("重试失败项").waitFor();
  assert(jobs.at(-1).mode === "poster" && jobs.at(-1).selection.movie_ids.join() === "movie", "单片重新刮削范围错误");
  await page.getByText("海报下载失败", { exact: true }).waitFor();
  await noOverflow();
  await button("重试失败项").click();
  await button("重试失败项").waitFor({ state: "hidden" });
  assert(retries === 1, "没有重试失败附件");
  paged = true;
  await page.goto(base + "#/library?library=main&q=跨页");
  await button("批量选择").click();
  await page.getByRole("checkbox", { name: "选择 跨页中文测试影片 0", exact: true }).check();
  await button("下一页").click();
  await page.getByRole("checkbox", { name: "选择 跨页中文测试影片 36" }).check();
  await page.getByText("已选 2 部影片", { exact: true }).waitFor();
  await noOverflow();
  await page.setViewportSize({ width: 1440, height: 850 });
  await page.emulateMedia({ colorScheme: "light" });
  await button("高级筛选").click();
  await openText();
  await filterInput.fill("studio:Sample Stu");
  const studioList = page.getByRole("listbox", { name: "片商候选值" });
  await studioList.getByRole("option", { name: studioSuggestion }).click();
  assert(await filterInput.inputValue() === 'studio:"Sample Studio East"', "点击片商候选没有自动加引号");
  assert(suggestionRequests.at(-1).q === "Sample Stu" && suggestionRequests.at(-1).library === "main", "片商联想未使用多个词或当前媒体库");
  await filterInput.fill(advancedExpression);
  await button("胶囊编辑").click();
  await groups.waitFor({ state: "visible" });
  await noOverflow();
  await button("应用筛选").click();
  await page.waitForURL(url => filterParams(url).get("filter_expr") === advancedExpression && !filterParams(url).has("page"));
  await page.getByText("已选 0 部影片", { exact: true }).waitFor();
  await page.getByText("39 部影片", { exact: true }).waitFor();
  await noOverflow();
  await button("下一页").click();
  await button("全选当前筛选结果").click();
  await page.getByText("已选 39 部影片", { exact: true }).waitFor();
  await page.getByRole("checkbox", { name: "选择 跨页中文测试影片 37" }).uncheck();
  await button("重新刮削").click();
  await page.getByRole("heading", { name: "重新刮削 38 部影片" }).waitFor();
  await page.getByRole("radio", { name: "更新海报和 NFO" }).check();
  await noOverflow();
  await button("提交重新刮削").click();
  await page.waitForURL("**/#/jobs/job-5?kind=rescrape_library");
  const batch = jobs.at(-1);
  assert(batch.kind === "rescrape_library" && batch.mode === "both" && batch.selection.type === "filter"
    && batch.selection.count === 39 && batch.selection.q === "跨页" && batch.selection.filter_expr === advancedExpression
    && batch.selection.excluded_movie_ids.join() === "page-37", "筛选全选或取消单项错误");
  assert(!errors.length, errors.join("\n"));
  return "验证通过：条件分组与重排、匹配方式、候选异常、数值和日期校验、快捷应用与撤销、窄屏和跨页重新刮削";
}
