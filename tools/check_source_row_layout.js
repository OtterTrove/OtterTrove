// Run against Vite. Source records are local fixtures, no credentials are used.
async page => {
  const sources = ["airav","javdatabase","javdb","javlib"].map((id,i)=>({
    id,enabled:true,status:"unverified",cooldown_until:0,observed_at:null,probe_status:null,
    login_available:i>1,credentials_saved_at:i===2?1700000000:null,
    capabilities:{identifier_types:["normal"],fields:[],probe:"TEST-001",acceptance:"unverified"}
  }));
  await page.route("**/api/v1/sources",r=>r.fulfill({json:{items:sources}}));
  await page.goto("http://127.0.0.1:15174/#/sources");
  const results=[];
  for(const width of [1808,1440,1024,880,651,390,320]){
    await page.setViewportSize({width,height:900});
    await page.locator('[data-source-row="javdb"]').waitFor();
    const metrics=await page.evaluate(()=>{
      const table=document.querySelector(".source-table");
      const rows=[...table.querySelectorAll("[data-source-row]")].map(row=>{
        const boxes=[...row.querySelectorAll(".row-actions button")].map(b=>b.getBoundingClientRect());
        return {height:row.getBoundingClientRect().height, y:boxes.map(b=>(b.top+b.bottom)/2),
          right:boxes.at(-1).right,inside:boxes.every(b=>b.right<=table.getBoundingClientRect().right+1)};
      });
      return {rows,overflow:table.scrollWidth-table.clientWidth,pageOverflow:document.documentElement.scrollWidth-innerWidth};
    });
    if(metrics.overflow>1 || metrics.pageOverflow>1 || metrics.rows.some(r=>!r.inside))throw Error("Overflow at "+width);
    if(width>650 && metrics.rows.some(r=>Math.max(...r.y)-Math.min(...r.y)>1 || Math.abs(r.right-metrics.rows[0].right)>1 || r.height>94)) throw Error("Broken toolbar at "+width+" "+JSON.stringify(metrics));
    results.push([width,Math.round(metrics.rows[0].height)]);
  }
  return results;
}
