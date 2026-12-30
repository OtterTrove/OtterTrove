// Diagnostic examples use observed public outcomes. No live provider calls or credentials.
async page => {
  const samples=[
    ["javlib","challenge_required","HTTP 403 Forbidden · Cloudflare 需要人机验证"],
    ["javdb","authentication_required","CredentialError: authentication_required"],
    ["njav","blocked","HTTP 403 Forbidden · Cloudflare 访问受限 · 响应未提供具体错误码"],
    ["prestige","blocked","HTTP 403 Forbidden"],
    ["airav","geoblocked","HTTP 451 Unavailable For Legal Reasons · Cloudflare 地区访问受限"],
    ["javmenu","geoblocked","HTTP 451 Unavailable For Legal Reasons · Cloudflare 地区访问受限"],
  ];
  const ids=samples.map(row=>row[0]),items=samples.map(([id,status,error])=>({id,status,error,observed_at:1796810100,cooldown_until:0,capabilities:{identifier_types:["normal"],fields:["title","cover"],acceptance:"unverified",probe:"DEMO-001"}}));
  await page.route("**/api/v1/**",route=>{
    const path=new URL(route.request().url()).pathname.split("/").pop();
    if(path==="events")return route.continue();
    if(route.request().method()!=="GET")throw Error("unexpected write");
    const json={status:{authenticated:true,initialized:true},health:{version:"2.0.0-alpha.1"},sources:{items},settings:{revision:1,settings:{sources:ids.slice(0,3),source_orders:{},source_options:{}}},workbench:{job_counts:{}}}[path];
    return json?route.fulfill({json}):route.fulfill({status:204});
  });
  await page.setViewportSize({width:1440,height:900});
  await page.emulateMedia({colorScheme:"dark",reducedMotion:"reduce"});
  await page.goto("http://127.0.0.1:15174/#/sources");
  for(const [id,,message] of samples)await page.locator('[data-source-row="'+id+'"]').getByText(message,{exact:true}).waitFor();
  if(await page.getByText("尚未完成实站验收",{exact:true}).isVisible())throw Error("Evidence repeated in overview");
  await page.screenshot({path:".local/source-current.png"});
  await page.locator("#source-toggle-javdb").click();
  await page.getByText(/检查此来源所需的访问权限/).waitFor();
  await page.getByText("尚未完成实站验收",{exact:true}).waitFor();
  if(await page.getByText(/Ray ID/).count())throw Error("Unneeded ID in UI");
  return "Source list and contextual diagnosis passed.";
}
