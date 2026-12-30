// Run against the development preview in a disposable browser context.
async page => {
  const writes = [], errors = [];
  page.on("pageerror", e => errors.push(e.message));
  await page.route("**/api/v1/**", route => {
    if (route.request().method() === "GET") return route.continue();
    writes.push(route.request().method());
    return route.abort();
  });
  const assert = (ok, message) => { if (!ok) throw Error(message); };
  const theme = value => page.waitForFunction(v => document.documentElement.dataset.theme === v, value);
  await page.addInitScript(() => localStorage.setItem("javsp-v2:theme", "dark"));
  await page.setViewportSize({width:1440,height:900});
  await page.emulateMedia({colorScheme:"light",reducedMotion:"reduce"});
  await page.goto("http://127.0.0.1:15174/#/settings/output");
  const rail=page.locator(".sidebar"), toggle=mode=>rail.getByRole("button",{name:"切换到"+mode+"模式",exact:true});
  const canvas = () => page.locator("html").evaluate(el => getComputedStyle(el).backgroundColor);
  await page.waitForURL("**/#/settings/output");
  await theme("light");
  const initialCanvas = await canvas();
  assert(await page.getByText("外观与操作",{exact:true}).count()===0,"removed settings entry is visible");
  await toggle("深色").click(); await theme("dark");
  assert(await canvas() !== initialCanvas, "theme changed without repainting the canvas");

  await page.reload(); await theme("dark");
  await page.evaluate(()=>localStorage.removeItem("ottertrove:theme")); await page.reload();
  await theme("light"); await page.emulateMedia({colorScheme:"dark"}); await theme("dark");
  await toggle("浅色").press("Enter"); await theme("light");
  assert(await page.evaluate(()=>localStorage.getItem("ottertrove:theme"))==="light","system override did not persist");
  await page.emulateMedia({colorScheme:"light"}); await page.emulateMedia({colorScheme:"dark"});
  assert(await page.locator("html").getAttribute("data-theme")==="light","fixed theme followed OS");
  await rail.getByRole("button",{name:"收起侧导航"}).click();
  await toggle("深色").click(); await theme("dark");
  assert(await canvas() !== initialCanvas, "theme changed without repainting the canvas");
  await rail.getByRole("button",{name:"展开侧导航"}).click();
  await page.setViewportSize({width:880,height:620});
  assert(!(await rail.locator(".collapse-nav").isVisible()),"tablet rail");
  await toggle("浅色").press("Space"); await theme("light");
  await page.setViewportSize({width:390,height:844});
  const menu=page.locator(".mobile-menu");
  await menu.click();
  assert(await page.evaluate(()=>document.activeElement?.getAttribute("aria-current")==="page"),"menu focus");
  await toggle("深色").click(); await theme("dark");
  assert(await canvas() !== initialCanvas, "theme changed without repainting the canvas");
  assert(!await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth),"mobile overflow");
  await page.keyboard.press("Escape");
  assert(await menu.evaluate(el=>el===document.activeElement)&&!await rail.isVisible(),"Escape focus");
  assert(page.url().endsWith("#/settings/output"),"theme caused navigation");
  assert(!writes.length && !errors.length,[...writes,...errors].join("\n"));
  return {desktop:true,tablet:true,mobile:true,apiWrites:writes.length};
}
