// Run against the Vite preview via playwright-cli run-code --filename.
// Tauri and the engine are mocked. Native button behavior needs a real window.
async (page) => {
  page.setDefaultTimeout(8000);
  const check = (condition, message) => {
    if (!condition) throw Error(message);
  };
  let authenticated = false;
  const commands = {
    health: { version: "test" },
    workbench: { total: 0, media_counts: {}, job_counts: {}, attention: [] },
    libraries: [],
    jobs: { items: [], total: 0 },
  };
  await page.route("**/api/v1/**", (route) => {
    const path = new URL(route.request().url()).pathname.slice(8);
    if (path === "events")
      return route.fulfill({
        contentType: "text/event-stream",
        body: ": ready\n\n",
      });
    if (path === "auth/status")
      return route.fulfill({
        json: {
          authenticated,
          initialized: true,
          has_password: true,
          desktop: true,
          automatic: false,
          local_available: true,
        },
      });
    return path in commands
      ? route.fulfill({ json: commands[path] })
      : route.fulfill({ status: 404 });
  });
  await page.addInitScript(() => {
    window.__TAURI_INTERNALS__ = {
      metadata: { currentWindow: { label: "main" } },
      transformCallback: () => 1,
      invoke: async (command) => {
        if (command === "connection")
          return { address: location.origin, token: "fixture" };
        if (command === "plugin:window|is_maximized") return false;
        return 1;
      },
    };
  });

  const titlebar = page.locator(".desktop-titlebar");
  const sidebar = page.locator(".sidebar");
  const brand = titlebar.getByRole("link", { name: "片獭工作台" });
  const logo = titlebar.locator("img");
  const checkBrand = async () => {
    check(
      (await page.locator('img[src="/brand.png"]:visible').count()) === 1,
      "Logo 重复或缺失",
    );
    check((await logo.boundingBox())?.width === 36, "未保留大 Logo");
    check(
      (await page.getByText("片獭 · OtterTrove", { exact: true }).count()) === 1,
      "应用名称重复或缺失",
    );
    check(
      await titlebar.locator(".desktop-titlebar-name").evaluate(
        (el) => el.scrollWidth <= el.clientWidth,
      ),
      "应用名称被裁切",
    );
    check((await titlebar.getByRole("button").count()) === 3, "窗口按钮缺失");
    check(
      await page.evaluate(() => document.documentElement.scrollWidth <= innerWidth),
      "工作台横向溢出",
    );
  };

  await page.setViewportSize({ width: 1440, height: 900 });
  await page.goto("http://127.0.0.1:15174/#/playground");
  await page.getByRole("heading", { name: "登录工作台" }).waitFor();
  await logo.waitFor();
  await checkBrand();

  authenticated = true;
  await page.reload();
  await brand.waitFor();
  await checkBrand();
  check(
    await sidebar.evaluate((el) => {
      const header = document.querySelector(".desktop-titlebar");
      return (
        getComputedStyle(el).backgroundColor === getComputedStyle(header).backgroundColor &&
        el.getBoundingClientRect().top === header.getBoundingClientRect().bottom
      );
    }),
    "侧栏未衔接标题栏",
  );
  await page.getByRole("button", { name: "收起侧导航" }).click();
  await checkBrand();
  await brand.click();
  await page.getByRole("heading", { name: "整理工作台", exact: true }).waitFor();

  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ colorScheme: "dark" });
  await page.getByRole("button", { name: "展开主导航" }).click();
  await checkBrand();
  await page.keyboard.press("Escape");
  check(await sidebar.isHidden(), "窄屏菜单无法关闭");
  return "标题栏品牌区回归通过";
}
