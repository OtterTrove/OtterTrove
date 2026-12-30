// Use a fresh Playwright CLI session against the Vite preview. All API writes are intercepted.
async page => {
  const base = "http://127.0.0.1:15174/";
  const check=(yes,why)=>{if(!yes)throw Error(why)};
  const counts={unidentified:3,unscraped:8,review:12,needs_review:2,needs_attention:1,organized:116};
  const item={id:"example",library_id:"archive",identifier:"DEMO-001",metadata:{title:"示例媒体 · 待核对的目录记录"},reviewed:{},phase:"needs_attention",activity:"organize_attention",activity_plan_id:"example-plan"};
  const all=[],problems=[],keys=[];
  let creates=0;
  const dirs=[{id:"archive",name:"示例工作目录".repeat(18),path:"/media/inbox"}];
  const diag={source:"javdb",status:"authentication_required",error:"CredentialError: authentication_required"};
  const job={id:"diagnostic",kind:"probe",status:"succeeded",config_revision:2,attempt:1,payload:{source:"javdb",identifier:"DEMO-001"},result:diag,created_at:1796808450,updated_at:1796808454};

  page.on("pageerror", e=>problems.push(e.message));
  await page.addInitScript(()=>Object.defineProperty(Crypto.prototype,"randomUUID",{value:undefined, configurable:true}));
  await page.route("**/api/v1/**",async route=>{
    const req=route.request(),url=new URL(req.url()),p=url.pathname.slice(7);
    let json,status=200;
    if(p==="/health")json={version:"2.0.0",platform:"linux",native_picker:false};
    else if(p==="/auth/status")json={authenticated:true,initialized:true,local_available:true};
    else if(p==="/workbench")json=url.searchParams.has("view")?{job_counts:{running:1}}:{total:142,attention:[item,{...item,id:"sample2",identifier:"",phase:"unidentified",metadata:{title:"等待确认标识的文件"}},{...item,id:"sample3",phase:"needs_review",identifier:"DEMO-024",metadata:{title:"多分片文件 · 等待核对分组"}}],media_counts:counts,stage_counts:{not_scraped:13,scraped:13,in_library:116},job_counts:{running:1}};
    else if(p==="/jobs" && req.method()==="POST") {
      keys.push(req.headers()["idempotency-key"]);
      if(keys.length===1){status=503;json={error:{message:"测试中的暂时失败"}};}else json={job_id:"scan-created"};
    }
    else if(p==="/jobs") {all.push(url.search);json=url.searchParams.has("status")?{items:[],total:0}:{items:[job],total:1};}
    else if(p==="/jobs/diagnostic")json={job,steps:[{name:"source:javdb",status:diag.status,detail:{error:diag.error}}]};
    else if(p==="/jobs/scan-created")json={job:{...job,kind:"scan",result:{files:0}},steps:[]};
    else if(p==="/plans/example-plan")json={id:"example-plan",media_id:"example",status:"needs_attention",mode:"copy",media_revision:1,config_revision:1,conflicts:[],operations:[]};
    else if(p==="/plans/example-plan/journal")json={operations:[],restore_checks:[],live_file_check:false};
    else if(p==="/media/example")json={media:{...item,revision:1},plans:[{id:"example-plan",status:"needs_attention"}],sources:[],files:[]};
    else if(p==="/work-directories"&&req.method()==="POST"){
      creates++;json={id:"archive2",...req.postDataJSON()};dirs.push(json);
    }
    else if(p==="/work-directories") json=dirs;
    else if(p==="/media-libraries") json=[];
    else if(p==="/settings") json={revision:1,settings:{minimum_size:0,output:{},scanner:{extensions:["mkv"],ignored_directories:[],ignored_identifier_patterns:[]},source_orders:{},source_options:{},sources:[]}};
    else if(p==="/events") return;
    else if(p==="/directories") {
      const root=url.searchParams.get("path");all.push("tree "+(root||"roots"));
      json=root?Array.from({length:210},(_,i)=>({name:"子目录-"+i,path:"/media/"+i})):[{name:"media",path:"/media"}];
    }
    else if(p==="/media"){const q=url.searchParams.get("q");all.push(url.search);json=q==="DEMO-001"?{items:[item],total:1}:{items:[],total:0};}
    else if(req.method()!=="GET"){problems.push("unexpected write "+p);return route.abort();}
    else return route.continue();
    return route.fulfill({status,json});
  });
  const url=base+"#/workbench?library=archive", btn=name=>page.getByRole("button",{name,exact:true});
  await page.setViewportSize({width:1440,height:900});
  await page.emulateMedia({colorScheme:"light"});
  await page.goto(url);
  const stage=btn("刮削完成，13 项，查看媒体");
  await stage.waitFor();
  await page.locator(".page-heading .app-select").waitFor();
  check(await page.locator(".page-heading").evaluate(el=>el.scrollWidth<=el.clientWidth+1),"long directory pushes workbench heading out of bounds");
  await page.getByText("示例媒体 · 待核对的目录记录",{exact:true}).waitFor();
  await page.screenshot({path:".local/workbench-desktop.png"});
  await btn("处理未完成的整理").first().click();
  await page.waitForURL("**/#/plans/example-plan");
  await btn("继续复制").waitFor();
  await page.goto(url);
  await stage.click();await page.waitForURL("**/*stage=scraped");
  check(page.url().includes("library=archive"),"lost library scope");
  check(await btn("刮削完成").getAttribute("aria-pressed")==="true","wrong stage");
  await page.goto(url);
  await btn("查看任务").click();await page.waitForURL("**/*status=running");
  await page.getByText("当前范围没有任务").waitFor();
  check(all.some(q=>q.includes("library_id=archive")&&q.includes("status=running")),"unscoped active jobs");
  await page.goto(url);
  const finder=btn("搜索媒体与页面");await finder.click();
  const input=page.getByRole("combobox",{name:"输入标识、标题或页面名"});
  await input.fill("DEMO-001");
  await page.getByRole("option",{name:/示例媒体 ·/}).waitFor();
  await input.dispatchEvent("keydown",{key:"Enter",isComposing:true});
  check(await input.isVisible(),"IME Enter navigated");
  await input.press("Escape");check(await finder.evaluate(el=>el===document.activeElement),"focus lost");
  await page.keyboard.press("Control+k");await input.fill("字".repeat(68));await page.getByText("搜索词过长，请缩短后重试。").waitFor();
  await input.fill("任务中心");await input.press("Enter");await page.waitForURL("**/#/jobs");
  await page.goto(base+"#/jobs/diagnostic");const outcome=page.getByRole("region",{name:"样本检测结果"});
  await outcome.getByText(diag.error,{exact:true}).waitFor();
  check(!await page.locator("details").last().evaluate(el=>el.open),"raw JSON expanded by default");
  await page.screenshot({path:".local/probe-result.png"});
  await page.setViewportSize({width:390,height:844});
  await page.emulateMedia({colorScheme:"dark",reducedMotion:"reduce"});
  await page.goto(url);await stage.waitFor();
  await page.screenshot({path:".local/workbench-mobile.png"});
  check(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),"narrow overflow");
  await stage.click();
  const scope=page.locator(".browse-tools .inline-label .app-select");
  await scope.waitFor();
  check(await scope.evaluate(el=>el.clientWidth>=140 && el.getBoundingClientRect().right<=innerWidth),"directory picker clipped on mobile");
  await page.goto(base+"#/settings/work-directories");
  await btn("添加工作目录").click();
  await page.getByLabel("工作目录名称").fill("家庭档案");
  check(await btn("选择本机文件夹…").count()===0,"headless native picker exposed");
  await btn("浏览服务器目录").click();await btn("展开 media").click();
  check(await page.locator(".directory-row").count()<=81,"rendered all 210 children at once");
  await btn("显示更多目录").click();await btn("子目录-150").waitFor();
  await page.getByRole("searchbox",{name:"筛选 media 的子目录"}).fill("209");
  await btn("子目录-209").click();check(await page.getByLabel("工作目录路径",{exact:true}).inputValue()==="/media/209","wrong selected path");
  check(all.filter(q=>q==="tree /media").length===1,"queried server for a local filter");
  await btn("保存目录").click();
  await page.getByRole("heading",{name:"家庭档案",exact:true}).waitFor();
  await page.getByRole("button",{name:/关闭通知：工作目录已添加/}).click();
  await page.goto(base+"#/media?library=archive2");
  await btn("扫描目录").click();await btn("扫描 1 个目录").click();
  await page.getByRole("alert").getByText(/测试中的暂时失败/).waitFor();
  await btn("重试扫描").click();
  await page.getByRole("region", { name: "目录扫描" }).getByText("已索引 0 个文件").waitFor();
  check(page.url().endsWith("#/media?library=archive2"),"scan navigated away from file organization");
  check(creates===1&&keys.length===2&&keys[0]===keys[1],"retry duplicated directory or new scan identity");
  check(/^[0-9a-f]{8}-[0-9a-f]{4}-4[0-9a-f]{3}-[89ab][0-9a-f]{3}-[0-9a-f]{12}$/.test(keys[0]),"invalid LAN idempotency UUID");
  check(!problems.length,problems.join("\n"));
  return "Scoped stages and jobs, global search, IME, keyboard focus, LAN UUID fallback, headless directory tree, scan retry and narrow screen passed.";
}
