async (page) => {
  // Exercise the real workbench without writing to the developer's settings.
  let saved,
    revision = 1,
    writes = 0;
  const seed = {
    minimum_size: 0,
    sources: [],
    scanner: {
      extensions: ["mp4"],
      ignored_directories: [],
      ignored_identifier_patterns: [],
    },
    output: {},
    source_orders: {},
    source_options: {},
    nfo: false,
    extra_fanart: false,
  };
  const keys = [
    "video_named_nfo",
    "structured_ratings",
    "identifier_in_title",
    "omit_default_country",
    "omit_default_certification",
    "emby_extra_fanart",
    "multipart_nfo",
    "multipart_poster",
    "optimize_plex_multipart",
  ];
  seed.output = Object.fromEntries(keys.map(key => [key, false]));
  const check = (ok, msg) => {
    if (!ok) throw Error(msg);
  };
  await page.route("**/api/v1/**", async (route) => {
    const path = new URL(route.request().url()).pathname.slice(7);
    let body;
    if (path === "/settings") {
      if (route.request().method() === "PUT") {
        const input = route.request().postDataJSON();
        check(input.revision === revision, "revision");
        saved = input.settings;
        revision++;
        writes++;
      }
      body = { settings: saved || seed, revision };
    } else if (path === "/auth/status")
      body = {
        initialized: true,
        authenticated: true,
        has_password: true,
        allow_local: true,
      };
    else if (path === "/health") body = { version: "test" };
    else if (path === "/events")
      return route.fulfill({
        contentType: "text/event-stream",
        body: ": test\n\n",
      });
    else {
      check(route.request().method() === "GET", "unexpected write");
      body = { items: [], total: 0 };
    }
    await route.fulfill({ json: body });
  });
  for (const width of [1440, 390]) {
    saved = undefined;
    await page.setViewportSize({ width, height: 850 });
    await page.goto("http://127.0.0.1:15174/#/settings/compatibility");
    await page.reload();
    const boxes = page.locator("#settings-form input[type=checkbox]");
    await boxes.first().waitFor();
    check((await boxes.count()) === keys.length, "missing switches");
    const plex = page.getByRole("checkbox", { name: "为 Plex 优化分盘视频", exact: true });
    const plexHelp = await page.locator("#optimize_plex_multipart-help").textContent();
    check(await plex.isEnabled(), "Plex naming must be available without NFO");
    check(plexHelp.includes(" - cd1") && !plexHelp.includes("未启用 NFO"), "Plex naming help");
    const shared = ["Plex", "Jellyfin", "Emby", "Kodi"];
    const platforms = [["Kodi"], ["Plex", "Kodi"], shared, shared, shared,
      ["Emby"], ["Plex"], ["Plex"], ["Plex"]];
    for (const theme of ["light", "dark"]) {
      await page.emulateMedia({ colorScheme: theme });
      await page.waitForFunction(t => document.documentElement.dataset.theme === t, theme);
      for (const [i, key] of keys.entries()) {
        const row = page.locator("label.settings-option").filter({ has: page.locator("#" + key + "-label") });
        const badges = row.locator(".platform-badge");
        check(JSON.stringify((await badges.allTextContents()).map(t => t.trim())) === JSON.stringify(platforms[i]), key + " platforms");
        const control = await boxes.nth(i).boundingBox();
        for (const badge of await badges.all()) {
          const bounds = await badge.boundingBox();
          check(bounds && control && bounds.x >= 0 && bounds.x + bounds.width <= control.x, key + " badge overlap " + width);
          check(await badge.locator("img").evaluate(img => img.complete && img.naturalWidth > 0), key + " missing logo");
        }
      }
    }
    await page.locator("#multipart_nfo-platforms .platform-badge").click();
    check(await boxes.nth(6).isChecked(), "badge label click");
    await boxes.nth(6).uncheck();
    const bar = page.locator(".settings-save-bar");
    check(!(await bar.count()), "unexpected changes on load");
    for (let i = 0; i < keys.length; i++) {
      const box = boxes.nth(i);
      check(!(await box.isChecked()), "not off by default");
      await box.focus();
      await box.press("Space");
      check(await box.isChecked(), "keyboard toggle");
    }
    await page.getByRole("button", { name: "放弃修改", exact: true }).click();
    check(
      !(await boxes.first().isChecked()) && !(await bar.count()),
      "discard",
    );
    await boxes.nth(1).check();
    await boxes.nth(3).check();
    await boxes.nth(6).check();
    await boxes.nth(7).check();
    await plex.check();
    await page.getByRole("button", { name: "保存设置", exact: true }).click();
    await bar.waitFor({ state: "hidden" });
    await page.reload();
    await boxes.first().waitFor();
    for (let i = 0; i < keys.length; i++)
      check(
        (await boxes.nth(i).isChecked()) === [1, 3, 6, 7, 8].includes(i),
        "round trip " + keys[i],
      );
    check(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= innerWidth,
      ),
      "horizontal overflow",
    );
    for (const box of await boxes.all()) {
      const rect = await box.boundingBox();
      check(
        rect && rect.x >= 0 && rect.x + rect.width <= width,
        "unreachable checkbox",
      );
    }
  }
  check(writes === 2, "unexpected save count");
  return "Passed desktop and mobile switch, discard, save and reload checks.";
}
