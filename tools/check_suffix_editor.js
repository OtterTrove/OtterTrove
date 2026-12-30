// Run against Vite and the local engine with playwright-cli run-code --filename.
// All settings reads and writes are isolated. The preview uses the real read-only endpoint.
async (page) => {
  const check = (ok, msg) => {
    if (!ok) throw Error(msg);
  };
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  const seed = {
    nfo: true,
    minimum_size: 0,
    scanner: {
      extensions: ["mp4"],
      ignored_directories: [],
      ignored_identifier_patterns: [],
    },
    source_orders: {},
    source_options: {},
    output: {},
    sources: [],
    suffix: {
      keep: false,
      write_nfo: true,
      rules: [
        {
          standard: "-C",
          enabled: true,
          aliases: ["CH", "中字", "中文字幕"],
          genres: [],
          tags: ["中文字幕"],
        },
        {
          standard: "-UC",
          enabled: true,
          aliases: ["U-C"],
          genres: [],
          tags: ["无码破解", "中文字幕"],
        },
        {
          standard: "-AI",
          enabled: false,
          aliases: [],
          genres: [],
          tags: ["AI 处理"],
        },
      ],
    },
  };
  let settings, revision, writes;
  await page.route("**/api/v1/settings", async (route) => {
    if (route.request().method() === "PUT") {
      const draft = route.request().postDataJSON().settings;
      const valid = await page.request.post(
        new URL("/api/v1/settings/suffix-preview", page.url()).href,
        {
          headers: { "x-ottertrove-local": "1" },
          data: {
            filename: "ABC-123.mp4",
            suffix: draft.suffix,
            ignored_identifier_patterns: [],
          },
        },
      );
      if (!valid.ok()) return route.fulfill({ response: valid });
      settings = draft;
      revision++;
      writes++;
    }
    await route.fulfill({ json: { settings, revision } });
  });
  const btn = (name) => page.getByRole("button", { name, exact: true }),
    field = (name) => page.getByRole("textbox", { name, exact: true });
  for (const [width, theme] of [
    [1440, "light"],
    [390, "dark"],
  ]) {
    settings = JSON.parse(JSON.stringify(seed));
    revision = 1;
    writes = 0;
    await page.goto("about:blank");
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: theme });
    await page.goto("http://127.0.0.1:15174/#/settings/suffix");
    await btn("试算当前规则").click();
    await page
      .locator(".result")
      .getByText("ABC-123", { exact: true })
      .waitFor();
    await page.locator("#suffix-row-0").press("Enter");
    await btn("编辑 CH").click();
    await field("识别别名").fill("wrong");
    await field("识别别名").press("Escape");
    await btn("编辑 CH").waitFor();
    await field("类别").fill("测试分类");
    await field("类别").press("Enter");
    const long = "可编辑的长标签".repeat(10);
    await field("标签").fill(long);
    await btn("保存设置").click();
    await page.locator(".settings-save-bar").waitFor({ state: "hidden" });
    check(
      writes === 1 &&
        settings.suffix.rules[0].tags.includes(long) &&
        settings.suffix.rules[0].genres.includes("测试分类"),
      "draft save",
    );
    check(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
      "horizontal overflow at " + width,
    );
    await btn("添加规则").click();
    check(
      await field("标准后缀").evaluate((el) => el === document.activeElement),
      "focus after add",
    );
    await field("标准后缀").fill("-C");
    await page.locator("#suffix-row-0").click();
    await btn("保存设置").click();
    await page
      .locator("#suffix-issue")
      .getByText(/第 4 行与第 1 行/)
      .waitFor();
    await field("标准后缀").fill("-NEW");
    await page.getByRole("checkbox", { name: "启用此规则" }).uncheck();
    await btn("删除此规则").click();
    check((await page.locator(".rule-row").count()) === 3, "delete");
    await page.locator("#suffix-row-0").click();
    await btn("移除 " + long).click();
    await btn("放弃修改").click();
    await btn("编辑 " + long).waitFor();
  }
  check(!errors.length, errors.join("\n"));
  return "Passed suffix editor desktop/light and narrow/dark checks.";
};
