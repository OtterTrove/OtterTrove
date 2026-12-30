// Run with Playwright CLI against Vite. Every API response uses isolated fixtures.
async page => {
  page.setDefaultTimeout(5000);
  const check = (ok, msg) => { if(!ok) throw Error(msg); };
  const btn = name => page.getByRole("button",{name,exact:true});
  const choose = name => page.getByRole("checkbox",{name:"选择 DEMO-"+name,exact:true}).check();
  const selected = n => page.getByText("已选 "+n+" 项",{exact:true}).waitFor();
  const dialog = page.getByRole("dialog");
  const close = () => dialog.waitFor({state:"hidden"});
  const more = async () => {
    if (await btn("更多操作").getAttribute("aria-expanded") !== "true") await btn("更多操作").click();
  };
  const fits = async () => check(await page.evaluate(() =>
    [document.documentElement, ...document.querySelectorAll("dialog[open],.batch-active,#batch-more,.batch-review-nav")]
      .every(el => el.scrollWidth <= el.clientWidth + 1)), "horizontal overflow");
  const demo = (id, extra = {}) => ({
    id, identifier:"DEMO-"+id,library_id:"dir",grouping_state:"ready",identification:{kind:"normal"},
    phase:"review",stage:"scraped",revision:3,file_count:1,metadata:{title:"隔离测试长标题".repeat(20),genre:["原分类"]},
    reviewed:{output_tags:["原标签"]},origins:{},...extra,
  });
  const first = [
    demo("new",{phase:"unscraped",stage:"not_scraped",metadata:{}}), demo("done"),
    demo("locked",{stage:"in_library",phase:"organized"}),
    demo("shared",{activity:"scraping",activity_job_id:"group"}),
    demo("moving",{activity:"organizing",activity_job_id:"move",activity_plan_id:"P"}),
    demo("reset",{activity:"organize_attention",activity_plan_id:"A"}),
    demo("stale",{activity:"organize_stale",activity_plan_id:"B"}),
    demo("other",{activity:"scrape_queued",activity_job_id:"group"}),
    demo("unknown",{identifier:"",phase:"unidentified",stage:"not_scraped"}),
  ];
  const rows = [...first, ...Array.from({length:41},(_,i)=>demo("filler-"+i)),demo("last")];
  const submitted=[],writes=[],cancels=[],errors=[];
  const removals=[];
  let rejectRemoval=true, finishRemoval;
  const pendingRemoval=new Promise(resolve=>{finishRemoval=resolve});
  let release;
  const delay = new Promise(resolve=>{release=resolve});
  page.on("pageerror",e=>errors.push(e.message));
  await page.route("**/api/v1/**",async route=>{
    const req=route.request(),url=new URL(req.url()),path=url.pathname.slice(7);
    const [,kind,id,action]=path.split("/");
    const send=(json,status=200)=>route.fulfill({json,status});
    if (path==="/events") return;
    if (path==="/health") return send({platform:"linux",version:"2.0.0"});
    if (path==="/auth/status") return send({authenticated:true,initialized:true});
    if (path==="/workbench") return send({job_counts:{},media_counts:{},attention:[]});
    if (path==="/work-directories") return send([{id:"dir",name:"隔离测试",path:"/in"}]);
    if (path==="/media-libraries") return send([]);
    if (path==="/settings") return send({revision:1,settings:{}});
    if (path==="/media") {
      const start=Number(url.searchParams.get("offset"));
      return send({items:rows.slice(start,start+50),total:rows.length});
    }
    if (path==="/media/queue/remove" && req.method()==="POST") {
      const body=req.postDataJSON();
      removals.push(body);
      if(rejectRemoval) {
        rejectRemoval=false;
        return send({error:{message:"队列暂时不可用"}},503);
      }
      await pendingRemoval;
      const before=rows.length;
      for(let i=rows.length-1;i>=0;i--) {
        if(body.scope==="all" || body.media_ids.includes(rows[i].id)) rows.splice(i,1);
      }
      return send({removed:before-rows.length,retained:0});
    }
    if (kind==="media"){
      const item=rows.find(row=>row.id===id);
      if(req.method()==="PUT" && action==="review"){
        const body=req.postDataJSON();
        writes.push({id,...body});
        if(id==="new") return send({error:{message:"条目已变化，请刷新后重新审阅"}},409);
        Object.assign(item.reviewed,body.fields);
        item.revision++;
        return send(item);
      }
      return send({media:item,sources:[],files:[],plans:[]});
    }
    if(path==="/jobs" && req.method()==="POST"){
      const body=req.postDataJSON();
      submitted.push(body);
      if(body.plan_id==="B") await delay;
      return send({job_id:"test-"+submitted.length},202);
    }
    if(path==="/jobs")return send({items:[],total:0});
    if(kind==="jobs" && action==="cancel" && req.method()==="POST"){
      cancels.push(id);
      return send({cancel_requested:true});
    }
    if(kind==="jobs") return send({job:{id,status:"running",...(id==="group"?
      {kind:"scrape",payload:{media_ids:["shared","other"]}}:{kind:"organize",payload:{plan_id:"P"}})},steps:[]});
    if(req.method()!=="GET") errors.push(req.method()+path);
    return send({});
  });
  await page.setViewportSize({width:1376,height:900});
  await page.emulateMedia({colorScheme:"light",reducedMotion:"reduce"});
  await page.goto("http://127.0.0.1:15174/#/media");
  await choose("done");
  await btn("下一页").click();
  await choose("last");
  await selected(2);
  await btn("审阅所选").click();
  await page.getByRole("heading",{name:"所选条目"}).waitFor();
  check(await page.locator("#review-queue button").count()===2,"unselected items included");
  await page.getByRole("tab",{name:"来源对照"}).click();
  await page.setViewportSize({width:390,height:844});
  await fits();
  await btn("下一项").click();
  await page.getByRole("heading",{name:"DEMO-last"}).waitFor();
  await page.setViewportSize({width:1376,height:900});
  await btn("返回文件整理").click();
  await selected(2);
  await more();
  await btn("复制标识…").click();
  check(await dialog.locator("textarea").inputValue()==="DEMO-done\nDEMO-last","cross page selection");
  await page.evaluate(() => Object.defineProperty(navigator,"clipboard",{configurable:true,value:{writeText:async()=>{throw Error("denied")}}}));
  await btn("复制到剪贴板").click();
  await dialog.getByRole("alert").waitFor();
  await btn("返回").click();
  await page.evaluate(()=>{ navigator.clipboard.writeText=async value=>{window.copied=value}; });
  await btn("复制标识…").click();
  await btn("复制到剪贴板").click();
  await close();
  check(await page.evaluate(()=>window.copied)==="DEMO-done\nDEMO-last","clipboard data");
  await btn("上一页").click();
  await btn("清除选择").click();
  for(const id of ["new","done","locked","moving"]) await choose(id);
  await btn("批量刮削…").click();
  await dialog.getByText("可处理 1 / 4 项").waitFor();
  await dialog.getByLabel("全部可刮削的条目").check();
  await dialog.getByText("可处理 2 / 4 项").waitFor();
  await dialog.getByLabel("重新刮削已完成的条目").check();
  await btn("开始刮削").click();
  await close();
  await selected(3);
  await btn("批量刮削…").click();
  await btn("开始刮削").click();
  await close();
  check(submitted.map(b=>b.media_ids.join()).join()==="done,new","scrape scopes");
  await choose("new");
  await choose("done");
  await more();
  await fits();
  await btn("添加标签或分类…").click();
  await dialog.getByLabel("新增内容").fill("原标签，第二个,第二个\n第三个");
  await btn("确认添加").click();
  await dialog.getByText(/条目已变化/).waitFor();
  await btn("关闭").click();
  await selected(3);
  check(writes.length===2 && writes[1].revision===3 && writes[1].fields.output_tags.join()==="原标签,第二个,第三个","append tags");
  await btn("清除选择").click();
  await choose("done");
  await more();
  await btn("添加标签或分类…").click();
  await dialog.getByLabel("规范分类").check();
  await dialog.getByLabel("新增内容").fill("新分类");
  await btn("确认添加").click();
  await close();
  check(writes[2].fields.genre_norm.join()==="原分类,新分类" && writes[2].revision===4,"genre fallback");
  await choose("moving");
  await choose("shared");
  await more();
  await btn("取消任务…").click();
  await btn("确认取消任务").click();
  await dialog.getByText(/该刮削任务还包含未选条目/).waitFor();
  check(cancels.join()==="move","cancel affected unselected items");
  await btn("关闭").click();
  await btn("清除选择").click();
  await choose("shared");
  await btn("下一页").click();
  await choose("last");
  await btn("上一页").click();
  await choose("other");
  await more();
  await btn("取消任务…").click();
  await btn("确认取消任务").click();
  await close();
  await selected(1);
  check(cancels.join()==="move,group","shared job should be cancelled once");
  await btn("清除选择").click();
  await page.setViewportSize({width:390,height:844});
  await page.emulateMedia({colorScheme:"dark"});
  await btn("卡片视图").click();
  const all=page.getByRole("checkbox",{name:"选择当前页全部条目"});
  await all.check();
  await selected(50);
  await all.uncheck();
  await choose("reset");
  await choose("stale");
  await more();
  await fits();
  await btn("重置整理…").click();
  await fits();
  await dialog.getByLabel(/重置后/).check();
  await btn("开始重置").click();
  await dialog.getByText("已处理 1 / 2 项").waitFor();
  await btn("在后台继续").click();
  await close();
  await btn("未刮削").click();
  await btn("卡片视图").waitFor();
  await page.evaluate(()=>{location.hash="#/jobs"});
  await page.getByRole("heading",{name:"任务中心",exact:true}).waitFor();
  const progress=page.locator(".batch-status progress");
  check(await progress.getAttribute("value")==="1","progress lost");
  release();
  await progress.waitFor({state:"hidden"});
  check(submitted.slice(2).every(b=>b.kind==="reset_organize" && b.preview) &&
    submitted.slice(2).map(b=>b.plan_id).join()==="A,B","reset scope");
  check(page.url().includes("#/jobs"),"background submission redirected");
  await page.goto("http://127.0.0.1:15174/#/media");
  const remove=id=>btn("将 DEMO-"+id+" 移出队列");
  const clear=btn("清空队列…");
  await remove("done").waitFor();
  check(!await remove("moving").count() && !await remove("shared").count(),"running job has removal button");
  await clear.click();
  await dialog.getByText(/所有工作目录共 51 项/).waitFor();
  await dialog.getByText(/不会删除文件/).waitFor();
  check(await btn("取消").evaluate(el=>el===document.activeElement),"unsafe initial focus");
  await page.keyboard.press("Escape");
  await close();
  check(!removals.length,"cancelled removal wrote data");
  await choose("done");
  await btn("下一页").click();
  await remove("last").click();
  await btn("移出队列").click();
  await dialog.getByRole("alert").filter({hasText:"队列暂时不可用"}).waitFor();
  await btn("移出队列").click();
  await btn("正在移出…").waitFor();
  check(await btn("正在移出…").isDisabled(),"duplicate removal possible");
  await fits();
  finishRemoval();
  await close();
  await page.getByText(/共 50 项 · 第 1 \/ 1 页/).waitFor();
  check(removals.length===2 && removals.every(r=>r.scope==="selected" && r.media_ids.join()==="last"),"wrong row removed");
  await selected(1);
  await choose("new");
  await more();
  await btn("移出队列…").click();
  await dialog.getByText("将所选 2 项移出队列？").waitFor();
  await btn("移出队列").click();
  await close();
  check(removals.at(-1).media_ids.join()==="done,new","wrong batch removed");
  await btn("卡片视图").click();
  await remove("locked").click();
  await btn("移出队列").click();
  await close();
  await remove("locked").waitFor({state:"hidden"});
  await page.setViewportSize({width:1376,height:900});
  await page.emulateMedia({colorScheme:"light"});
  await btn("刮削完成").click();
  await clear.click();
  await dialog.getByText(/当前筛选之外/).waitFor();
  await fits();
  await btn("清空队列").click();
  await close();
  await page.getByText("当前筛选没有条目").waitFor();
  check(removals.at(-1).scope==="all" && !rows.length,"clear limited to partial scope");
  await btn("清除筛选").click();
  await page.getByText("整理队列为空").waitFor();
  check(await clear.isDisabled(),"empty queue is still actionable");
  check(!errors.length,errors.join(";"));
  return "批量操作通过，已检查跨页审阅、复制标识、刮削范围、追加标签与分类、部分失败、取消范围、卡片多选、后台重置、单项移出、移出所选和清空队列";
}
