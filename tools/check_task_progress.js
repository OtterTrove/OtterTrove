// Playwright CLI against Vite. All jobs and network responses are isolated.
async page => {
  const assert = (value,message)=>{if(!value)throw Error(message)};
  const problems=[];
  page.on("pageerror",e=>problems.push(e.message));
  const live = {
    scan:{phase:"scan_walk",completed:27,candidates:12,rate:5},
    index_library:{phase:"index_write",completed:14,total:20},
    scrape:{phase:"scrape",completed:2,total:8,sources_done:1,sources_total:4,source:"long-source-name".repeat(3)},
    preview_nfo_mappings:{phase:"preview_nfo_mappings",completed:2,total:5},
    apply_nfo_mappings:{phase:"apply_nfo_mappings",completed:7,total:30},
    rescrape_library:{phase:"rescrape_library",completed:3,total:11},
    organize:{phase:"copy",file:"测试文件".repeat(50)+".mkv",completed:1,total:4,bytes:1048576,size:4194304,rate:524288},
    probe:{source:"example",sources_total:1,sources_done:0},
  };
  const jobs=Object.keys(live).map(kind=>({id:kind,kind,payload:{},status:"running",created_at:1,updated_at:1}));
  let releaseScan;
  const scanSubmission=new Promise(resolve=>{releaseScan=resolve});
  let posts=0;
  let scanFinished=false;
  await page.route("**/api/v1/**",async route=>{
    const req=route.request();
    const path=new URL(req.url()).pathname.slice(7);
    const send=json=>route.fulfill({json});
    if(req.method()==="POST"){
      if(path!=="/jobs"||req.postDataJSON().kind!=="scan")throw Error(path);
      posts++;
      await scanSubmission;
      return send({job_id:"scan"});
    }
    if(path==="/auth/status")return send({authenticated:true,initialized:true,local_available:true,desktop:false});
    if(path==="/events")return;
    if(path==="/health")return send({version:"test",native_picker:false});
    if(path==="/workbench")return send({job_counts:{running:jobs.length},active:live,attention:[],media_counts:{}});
    if(path==="/work-directories")return send([{id:"one",name:"示例",path:"/example"}]);
    if(path==="/media-libraries")return send([]);
    if(path==="/media")return send({items:[],total:0});
    if(path==="/jobs")return send({items:jobs,total:jobs.length});
    if(path==="/jobs/scan" && scanFinished) return send({job:{...jobs[0], status:"succeeded", result:{files:0,media:0}},steps:[]});
    if(path.startsWith("/jobs/"))return send({job:jobs.find(j=>j.id===path.split("/")[2]),steps:[]});
    return send({});
  });
  page.setDefaultTimeout(6000);
  await page.goto("http://127.0.0.1:15174/#/jobs");
  const visit=async hash=>page.evaluate(h=>location.hash=h,hash);
  for(const width of [1376,390]){
    await page.setViewportSize({width,height:880});
    await page.emulateMedia({colorScheme:width===390?"dark":"light"});
    await visit("#/jobs");
    const table=page.locator(".table-wrap");
    await table.getByText("512.0 KiB/秒",{exact:true}).waitFor();
    assert(await table.locator(".task-progress").count()===8,"missing list progress");
    assert(await table.evaluate(el=>el.scrollWidth<=el.clientWidth+1),"task list overflow");
    await visit("#/jobs/scan");
    const progress=page.locator(".task-progress");
    await progress.getByText("已检查 27 个目录项",{exact:true}).waitFor();
    assert(await progress.locator("progress").getAttribute("value")===null,"unknown total showed percentage");
    await visit("#/jobs/scrape");
    await progress.getByText("2 / 8 项",{exact:true}).waitFor();
    const source=progress.getByRole("progressbar",{name:"当前条目的来源进度"});
    assert(await source.getAttribute("value")==="1" && await source.getAttribute("max")==="4","incorrect source count");
    await visit("#/jobs/organize");
    await progress.getByText("25%",{exact:true}).waitFor();
    assert(await progress.evaluate(el=>el.scrollWidth<=el.clientWidth+1),"file name overflow");
    await visit("#/jobs/probe");
    await progress.getByText("正在请求 example").waitFor();
    assert(await progress.locator("progress").getAttribute("value")===null,"unknown source progress");
  }
  await visit("#/media");
  await page.getByRole("button",{name:"扫描目录",exact:true}).click();
  const dialog=page.getByRole("dialog");
  await dialog.getByRole("button",{name:"扫描 1 个目录"}).click();
  await dialog.getByRole("button",{name:"后台继续提交"}).click();
  await visit("#/jobs/scan");
  await page.getByRole("progressbar",{name:"正在等待响应"}).waitFor();
  await visit("#/jobs/scrape");
  releaseScan();
  await page.locator(".toast-item").filter({hasText:"已提交 1 个工作目录"}).waitFor();
  assert(posts===1 && page.url().endsWith("/jobs/scrape"),"late submission redirected or duplicated");
  await visit("#/media");
  await page.getByRole("button",{name:"扫描目录",exact:true}).click();
  await dialog.getByRole("button",{name:"扫描 1 个目录"}).click();
  const inline = page.getByRole("region",{name:"目录扫描"});
  await inline.getByText("已检查 27 个目录项",{exact:true}).waitFor();
  scanFinished=true;
  await inline.getByText("已索引 0 个文件，识别 0 项",{exact:true}).waitFor();
  assert(page.url().endsWith("#/media"),"scan completion left the workbench");
  assert(await inline.evaluate(el=>el.scrollWidth<=el.clientWidth+1),"inline scan status overflow");
  assert(!problems.length,problems.join("; "));
  return "Count, byte, source, unknown total, transfer rate and delayed background submission passed at 1376 and 390px.";
}
