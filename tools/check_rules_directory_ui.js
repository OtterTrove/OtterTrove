// Run with playwright-cli run-code --filename after opening the Vite preview.
// The engine and desktop chooser are simulated. No directories are modified.
async (page) => {
  page.setDefaultTimeout(8000);
  const base = new URL(page.url()).origin;
  const check = (condition, message) => {
    if (!condition) throw new Error(message);
  };
  const button = (name) => page.getByRole("button", { name, exact: true });
  const picker = button("选择本机文件夹…");
  const browse = button("浏览服务器目录");
  const longName = "需要在窄屏显示完整名称的影片输出规则".repeat(4);
  let mode = "server";
  let directoryRequests = 0;
  await page.addInitScript(() => {
    if (localStorage.getItem("rules-qa-mode") !== "desktop") return;
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" } },
      transformCallback: () => 1,
      invoke: async (command) => {
        if (command === "connection")
          return { address: location.origin, token: "fixture" };
        if (command === "choose_directory") {
          window.rulesPickerCount = (window.rulesPickerCount ?? 0) + 1;
          return null;
        }
        return false;
      },
    };
  });
  await page.route("**/api/v1/**", async (route) => {
    const path = new URL(route.request().url()).pathname.slice(7);
    let json;
    switch (path) {
      case "/auth/status":
        json = {
          authenticated: true,
          initialized: true,
          desktop: mode === "desktop",
          local_available: mode !== "server",
        };
        break;
      case "/health":
        json = { version: "test", native_picker: true };
        break;
      case "/settings":
        json = {
          revision: 1,
          settings: {
            minimum_size: 0,
            mode: "copy",
            output: {},
            sources: [],
            source_options: {},
            source_orders: {},
            scanner: {
              extensions: ["mkv"],
              ignored_identifier_patterns: [],
              ignored_directories: [],
            },
            output_rules: [
              {
                name: longName,
                enabled: true,
                mode: "all",
                path: "/srv/library/很长的路径".repeat(3),
                conditions: [{ field: "publisher", value: "示例发行商" }],
              },
            ],
          },
        };
        break;
      case "/workbench":
        json = { job_counts: {} };
        break;
      case "/work-directories":
        json = [];
        break;
      case "/media-libraries":
        json = [
          {
            id: "main",
            name: "示例媒体库",
            path: "/srv/library",
            is_default: true,
          },
        ];
        break;
      case "/directories":
        directoryRequests++;
        json = [{ name: "存储", path: "/srv" }];
        break;
      case "/events":
        return;
      default:
        throw Error("Unexpected API " + path);
    }
    await route.fulfill({ json });
  });
  async function open(section, nextMode) {
    mode = nextMode;
    await page.goto(base + "/#/settings/" + section);
    await page.evaluate(
      (value) => localStorage.setItem("rules-qa-mode", value),
      mode,
    );
    await page.reload();
  }
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({ colorScheme: "light", reducedMotion: "reduce" });
  await open("work-directories", "server");
  await button("添加工作目录").click();
  check((await picker.count()) === 0, "远程模式显示了本机选择器");
  await browse.click();
  await button("存储").click();
  check(
    (await page.getByRole("textbox", { name: "工作目录路径" }).inputValue()) ===
      "/srv",
    "树中目录未填入路径",
  );
  check(directoryRequests === 1, "远程目录树未按需读取");

  await open("libraries", "loopback");
  await button("添加媒体库").click();
  await picker.waitFor();
  await browse.waitFor();

  await open("work-directories", "desktop");
  await button("添加工作目录").click();
  await picker.waitFor();
  const input = page.getByRole("textbox", { name: "工作目录路径" });
  check(
    (await input.getAttribute("placeholder")) === "请输入本机绝对路径",
    "桌面输入提示仍为服务端路径",
  );
  await input.fill("D:\\原始影片");
  await picker.click();
  await page.waitForFunction(() => window.rulesPickerCount === 1);
  check(
    (await input.inputValue()) === "D:\\原始影片",
    "取消选择丢失已填写路径",
  );
  check(
    (await browse.count()) === 0 && (await button("浏览目录树").count()) === 0,
    "桌面工作目录显示了目录树入口",
  );

  await open("libraries", "desktop");
  await button("添加媒体库").click();
  await picker.waitFor();
  check(
    (await browse.count()) === 0 && (await button("浏览目录树").count()) === 0,
    "桌面媒体库显示了目录树入口",
  );

  for (const [width, theme] of [
    [1440, "light"],
    [390, "dark"],
  ]) {
    await page.setViewportSize({ width, height: 880 });
    await page.emulateMedia({ colorScheme: theme, reducedMotion: "reduce" });
    await open("output-rules", "desktop");
    await button(longName).click();
    const label = page.locator(".rule-actions .checkbox-label").first();
    const checkbox = label.getByRole("checkbox", { name: "启用" });
    const inline = await label.evaluate((element) => {
      const input = element.querySelector("input").getBoundingClientRect();
      const name = element.querySelector("span").getBoundingClientRect();
      return (
        name.left >= input.right &&
        Math.abs(input.top + input.bottom - (name.top + name.bottom)) < 5
      );
    });
    check(inline, "复选框与文字未同排对齐");
    await label.getByText("启用", { exact: true }).click();
    check(!(await checkbox.isChecked()), "点击标签未切换启用状态");
    await label.getByText("启用", { exact: true }).click();
    const add = await button("添加条件").boundingBox();
    const condition = await page
      .locator(".rule-condition")
      .first()
      .boundingBox();
    check(
      add &&
        condition &&
        Math.abs(add.x - condition.x) < 3 &&
        add.width < condition.width,
      "添加条件未与条件列表左对齐",
    );
    check(
      (await browse.count()) === 0 &&
        (await button("浏览目录树").count()) === 0,
      "桌面规则编辑器显示了目录树入口",
    );
    await picker.waitFor();
    check(
      await page.evaluate(() => {
        const fields = document.querySelector(".rules-settings");
        return (
          fields.scrollWidth <= fields.clientWidth + 1 &&
          document.documentElement.scrollWidth <= innerWidth + 1
        );
      }),
      "输出规则页横向溢出",
    );
  }
  check(directoryRequests === 1, "桌面模式意外读取了服务器目录");
  return "输出规则对齐、长标签、桌面与窄屏、远程目录树、桌面原生选择和取消均通过";
}
