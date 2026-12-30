// Exercise the real CSS pseudo-element animation in Chromium on the sources page.
async (page) => {
  const assert = (ok, message) => {
    if (!ok) throw Error(message);
  };
  const errors = [];
  page.on("pageerror", (e) => errors.push(e.message));
  await page.setViewportSize({ width: 1440, height: 900 });
  await page.emulateMedia({
    colorScheme: "light",
    reducedMotion: "no-preference",
  });
  await page.goto("http://127.0.0.1:15174/#/sources");
  const button = page.locator(".sidebar .theme-toggle");
  await button.waitFor();
  await page.locator("[data-source-row]").first().waitFor();
  const before = await page.locator("html").getAttribute("data-theme");
  for (const keyboard of [false, true]) {
    const rect = await button.boundingBox();
    await page.evaluate(() => {
      window.rippleSample = null;
      const deadline = performance.now() + 3000;
      const sample = () => {
        for (const a of document.getAnimations()) {
          const effect = a.effect,
            timing = effect?.getComputedTiming();
          if (
            effect?.pseudoElement !== "::view-transition-new(root)" ||
            !(timing.progress > 0 && timing.progress < 1)
          )
            continue;
          const clip = effect.getKeyframes().map((k) => k.clipPath);
          if (!clip[0]) continue;
          const root = document.documentElement;
          window.rippleSample = {
            x: parseFloat(root.style.getPropertyValue("--theme-transition-x")),
            y: parseFloat(root.style.getPropertyValue("--theme-transition-y")),
            duration: timing.duration,
            easing: timing.easing,
            theme: root.dataset.theme,
            clip,
            width: innerWidth,
            height: innerHeight,
          };
          return;
        }
        if (performance.now() < deadline) requestAnimationFrame(sample);
      };
      requestAnimationFrame(sample);
    });
    if (keyboard) await button.press("Enter");
    else await button.click({ position: { x: 6, y: 7 } });
    const v = await (
      await page.waitForFunction(() => window.rippleSample, null, {
        timeout: 4000,
      })
    ).jsonValue();
    const x = keyboard ? rect.x + rect.width / 2 : Math.floor(rect.x + 6),
      y = keyboard ? rect.y + rect.height / 2 : Math.floor(rect.y + 7);
    assert(
      Math.abs(v.x - x) <= 1 && Math.abs(v.y - y) <= 1,
      "wrong ripple origin",
    );
    assert(
      v.duration === 500 &&
        v.easing === "ease-out" &&
        (v.theme === before) === keyboard,
      "wrong duration, easing or theme",
    );
    assert(
      Math.abs(
        parseFloat(v.clip[1].slice(7)) -
          Math.hypot(
            Math.max(v.x, v.width - v.x),
            Math.max(v.y, v.height - v.y),
          ),
      ) < 0.1,
      "incomplete ripple",
    );
    await page.waitForFunction(
      () =>
        !document.documentElement.classList.contains("theme-view-transition"),
    );
  }
  await page.emulateMedia({ reducedMotion: "reduce" });
  await button.click();
  assert(
    (await page.locator("html").getAttribute("data-theme")) !== before,
    "reduced motion did not switch theme",
  );
  assert(
    !(await page.locator("html.theme-view-transition").count()),
    "reduced motion animated",
  );
  assert(!errors.length, errors.join("\n"));
  return {
    pointer: true,
    keyboard: true,
    bothDirections: true,
    reducedMotion: true,
  };
}
