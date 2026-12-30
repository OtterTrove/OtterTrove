// Run on the development preview with playwright-cli run-code --filename tools/check_workspace_design.js.
// Writes are blocked. Object details use fixtures independent of any media library.
async page => {
 const base="http://127.0.0.1:15174/", errors=[],writes=[];
 const media={id:"design-preview",library_id:"fixture",identifier:"DEMO-001",metadata:{title:"媒体信息预览"},reviewed:{},origins:{},review_provenance:{},identification:{},grouping_state:"ready",revision:1};
 let auth;
 page.on("pageerror",e=>errors.push(e.message));
 await page.route("**/api/v1/**",async route=>{
   const req=route.request(), p=new URL(req.url()).pathname.slice(7);
   if(req.method()!=="GET"){writes.push(req.method()+" "+p);return route.abort();}
   let json;
   if(auth && p==="/auth/status")json=auth;
   if(p==="/media/design-preview")json={media,files:[],sources:[],plans:[]};
   if(p==="/media/design-preview/history")json={revisions:[],total:0};
   if(p==="/plans/design-preview")json={id:"design-preview",media_id:media.id,config_revision:1,media_revision:1,operations:[],conflicts:[],warnings:[],status:"draft",mode:"copy",required_bytes:0};
   if(p==="/plans/design-preview/journal")json={operations:[],restore_checks:[]};
   if(p==="/jobs/design-preview")json={job:{id:"design-preview",status:"succeeded",kind:"probe",payload:{},result:{},created_at:1,updated_at:1},steps:[]};
   return json ? route.fulfill({json}) : route.continue();
 });
 const pages=[["workbench",".page-heading"],["media",".library-toolbar"],["media/design-preview",".review-main"],["plans/design-preview",".plan-confirmation"],["jobs",".page-heading"],["jobs/design-preview",".job-detail-heading"],["sources","[data-source-row]"],["library",".page-heading"],["unknown",".empty-state"]];
 pages.push(["playground","#play-names"]);
 for(const group of ["work-directories","libraries","output-rules","scanner","suffix","output","compatibility","network","translation","access","external","system"])pages.push(["settings/"+group,".settings-body"]);
 let count=0;
 for(const w of [1440,390]){
   await page.setViewportSize({width:w,height:900});
   await page.emulateMedia({colorScheme:w===390?"dark":"light",reducedMotion:w===390?"reduce":"no-preference"});
   for(const [path,sel] of pages){
     await page.goto(base+"#/"+path);
     await page.locator("#main "+sel).first().waitFor({timeout:9000});
     if(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+1))throw Error("Page overflows "+w+" "+path);
     count++;
   }
   if(w===1440){
     const field=page.getByRole("textbox",{name:"查找设置"});
     await field.fill("证书");
     await page.locator('.settings-nav a[href="#/settings/network"]').waitFor();
     if(await page.locator(".settings-nav a").count()!==1)throw Error("Settings keyword did not narrow sections");
     await field.press("Escape");
     if(await page.locator(".settings-nav a").count()!==12)throw Error("Settings search did not reset");
     await page.keyboard.press("Control+k");
     const finder=page.locator(".finder-input input");
     await finder.fill("后缀识别");
     await finder.press("Enter");
     await page.waitForURL("**/#/settings/suffix");
   }else{
     const menu=page.getByRole("button",{name:"展开主导航"});
     await menu.click();
     await page.locator("#workspace-sidebar :focus").waitFor();
     await page.keyboard.press("Escape");
     await page.locator(".mobile-menu:focus").waitFor();
     await page.goto(base+"#/media/design-preview");
     await page.locator('[aria-controls="review-queue"]').click();
     await page.locator("#review-queue").waitFor();
     await page.locator('[aria-controls="review-evidence"]').press("Enter");
     await page.locator("#review-evidence:focus").waitFor();
     if(await page.locator("#review-queue").isVisible())throw Error("Queue still open alongside evidence");
   }
   await page.goto(base+"#/jobs?status=failed&kind=scan");
   await page.getByRole("button",{name:"重置筛选"}).click();
   await page.waitForURL(url=>/^#\/jobs\??$/.test(url.hash));
   await page.goto(base+"#/playground");
   if(w===1440)await page.getByRole("button",{name:"填入示例"}).click();
   if(!(await page.locator("#play-names").inputValue()).trim())throw Error("Example not applied");
 }
 for(const initialized of [false,true]){
   auth={authenticated:false, initialized,has_password:true};
   await page.reload();await page.locator(".login-form").waitFor();
   await page.getByRole("button",{name:"显示密码"}).click();
   await page.locator('#login-password[type="text"]').waitFor();
   await page.getByRole("button",{name:"隐藏密码"}).click();
   await page.locator('#login-password[type="password"]').waitFor();
   if(await page.evaluate(()=>document.documentElement.scrollWidth>innerWidth+1))throw Error("Login overflows");
 }
 if(errors.length||writes.length)throw Error([...errors,...writes].join("\n"));
 return {routeChecks:count,authForms:2,writes:writes.length};
}
