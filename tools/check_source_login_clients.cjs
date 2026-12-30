// Test only a freshly created fixture workspace and a test-owned desktop WebView.
const { chromium } = require(process.env.PLAYWRIGHT_CORE || "playwright-core");
(async () => {
  const [mode, address] = process.argv.slice(2);
  const browser = mode === "desktop"
    ? await chromium.connectOverCDP(address)
    : await chromium.launch({channel:"chrome",headless:true});
  try {
    const page = mode === "desktop" ? browser.contexts()[0].pages()[0]
      : await browser.newPage({viewport:{width:1440,height:900}});
    if(mode !== "desktop") await page.goto(address);
    await page.getByRole("link",{name:"数据来源",exact:true}).click({timeout:20000});
    const row=page.locator('[data-source-row="javdb"]');
    const button=name=>row.getByRole("button",{name,exact:true});
    if(await page.locator('[data-source-row="javdbapi"]').count()) throw Error("Retired source is visible");
    await button("登录").click();
    await button("重新登录").waitFor({timeout:20000});
    await row.getByText("凭据已保存",{exact:true}).waitFor();
    if(mode==="browser") {
      await page.setViewportSize({width:390,height:844});
      if(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+1))throw Error("horizontal overflow");
    }
    await button("javdb 设置").click();
    const dialog=page.getByRole("dialog");
    await dialog.getByRole("button",{name:"清除凭据",exact:true}).click();
    await dialog.getByRole("button",{name:"保留凭据",exact:true}).click();
    await dialog.getByRole("button",{name:"清除凭据",exact:true}).click();
    await dialog.getByRole("button",{name:"确认清除",exact:true}).click();
    await dialog.getByRole("button",{name:"清除凭据",exact:true}).waitFor({state:"detached"});
    await dialog.getByRole("button",{name:"关闭",exact:true}).click();
    await button("登录").waitFor();
    console.log(mode+" UI PASS");
  } finally {await browser.close();}
})().catch(e=>{console.error(e.message);process.exitCode=1});
