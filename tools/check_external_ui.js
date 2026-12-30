// Run with playwright-cli on an isolated, initialized test engine. Refuse to
// change an existing configuration or a non-loopback workspace.
async (page) => {
  const root = new URL(page.url());
  const check = (condition, message) => {
    if (!condition) throw Error(message);
  };
  check(
    root.hostname === "127.0.0.1" && root.port,
    "Local test engine required",
  );
  const state = async () =>
    page.evaluate(async () => {
      const response = await fetch("/api/v1/external-access", {
        headers: { "x-ottertrove-local": "1" },
      });
      if (!response.ok) throw Error("Use a fresh local test workspace");
      return response.json();
    });
  const original = await state();
  check(
    !original.keys.length &&
      !original.address &&
      !original.config.http &&
      !original.config.mcp &&
      !original.config.remote &&
      original.revision === 0,
    "Expected a fresh test workspace",
  );
  const errors = [];
  page.on("pageerror", (error) => errors.push(error.message));
  await page.setViewportSize({ width: 1440, height: 950 });
  await page.emulateMedia({ colorScheme: "light", reducedMotion: "reduce" });
  await page.goto(root.origin + "/#/settings/external");
  const button = (name) => page.getByRole("button", { name, exact: true });
  const box = (name) => page.getByRole("checkbox", { name });
  const port = page.getByRole("spinbutton", { name: "监听端口" });
  const save = button("保存设置");
  const http = box("启用 HTTP API"),
    mcp = box("启用 MCP");
  const verify = box("启用 API Key 验证"),
    local = box("本机访问也需要验证");
  await http.waitFor();
  check(
    (await verify.isChecked()) && (await local.isChecked()),
    "Verification defaults",
  );
  await http.focus();
  await page.keyboard.press("Space");
  await mcp.check();
  await port.fill("0");
  await page.getByText("端口须为", { exact: false }).waitFor();
  await port.fill(root.port);
  await save.click();
  await page.getByText("无法监听", { exact: false }).waitFor();
  check(!(await state()).address, "Port conflict activated service");
  await port.fill("28766");
  await save.click();
  await page.getByText("运行中", { exact: true }).waitFor();
  await button("复制 MCP 地址").waitFor();
  const name = "媒体管理应用专用测试密钥".repeat(5);
  await page.getByRole("textbox", { name: "密钥名称" }).fill(name);
  await button("创建密钥").click();
  const dialog = page.getByRole("dialog");
  const secret = dialog.getByRole("textbox", { name: "新 API Key" });
  await secret.waitFor();
  check(
    await secret.evaluate(
      (el) => el.value.startsWith("ott_") && el.value.length > 60,
    ),
    "Missing generated key",
  );
  const token = await secret.inputValue();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await button("刷新运行状态和密钥").click();
  await button("撤销密钥 " + name).waitFor();
  check(!JSON.stringify(await state()).includes("ott_"), "Plain key leaked");
  await page.getByText("客户端配置示例").click();
  const fits = () =>
    page.evaluate(
      () =>
        document.documentElement.scrollWidth <= innerWidth &&
        [...document.querySelectorAll(".external button,.external input")]
          .filter((e) => e.offsetWidth)
          .every((e) => e.getBoundingClientRect().right <= innerWidth),
    );
  check(await fits(), "Desktop overflow");
  await page.screenshot({ path: "external-desktop.png", fullPage: true });
  await page.setViewportSize({ width: 390, height: 844 });
  await page.emulateMedia({ colorScheme: "dark", reducedMotion: "reduce" });
  await page.waitForFunction(
    () => document.documentElement.dataset.theme === "dark",
  );
  check(await fits(), "Mobile overflow");
  await page.screenshot({ path: "external-mobile.png", fullPage: true });
  // A second client updates the shared rules while the workbench is editing.
  const rules = "http://127.0.0.1:28766/v1/organization-settings";
  const headers = { "X-API-Key": token };
  const oldRules = await (await page.request.get(rules, { headers })).json();
  const update = async (body, naming) => {
    const result = await page.request.put(rules, {
      headers,
      data: { ...body, naming },
    });
    check(result.ok(), "External settings update failed");
    return result.json();
  };
  await page.goto(root.origin + "/#/settings/output");
  const template = page.locator("#template-naming");
  await template.waitFor();
  const first = await update(oldRules, "from-api/{num}");
  await page.waitForFunction(
    () =>
      document.querySelector("#template-naming")?.value === "from-api/{num}",
  );
  await template.fill("my-draft/{num}");
  const latest = await update(first, "new-rule/{num}");
  const reload = button("放弃整理设置修改并重新加载");
  await reload.waitFor();
  check(
    (await template.inputValue()) === "my-draft/{num}",
    "Remote update overwrote local draft",
  );
  await reload.click();
  check(
    (await template.inputValue()) === "new-rule/{num}",
    "Failed to load new revision",
  );
  await update(latest, oldRules.naming);
  await page.goto(root.origin + "/#/settings/external");
  await verify.uncheck();
  check(await local.isDisabled(), "Local control should be disabled");
  await box("允许远程访问").check();
  await save.click();
  await dialog.getByText("允许远程免验证访问？").waitFor();
  await button("取消").click();
  check(!(await state()).config.remote, "Cancellation changed remote access");
  await button("放弃修改").click();
  await button("撤销密钥 " + name).click();
  await button("确认撤销").click();
  await button("撤销密钥 " + name).waitFor({ state: "hidden" });
  await http.uncheck();
  await mcp.uncheck();
  await port.fill(String(original.config.port));
  await save.click();
  await page.getByText("已停止", { exact: true }).waitFor();
  const end = await state();
  check(!end.address && !end.keys.length, "Cleanup");
  check(!errors.length, errors.join("\n"));
  return "Verified local engine, port conflict, key creation/revocation, remote confirmation cancel, keyboard, desktop light and mobile dark.";
};
