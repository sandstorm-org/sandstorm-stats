// Render the real UI against synthetic data, without running the app server.
// PLAYWRIGHT_MODULE=/path/to/playwright node tests/design-preview.cjs
const fs = require('node:fs/promises');
const path = require('node:path');
const assert = require('node:assert/strict');
const {chromium} = require(process.env.PLAYWRIGHT_MODULE || 'playwright');
const root = path.resolve(__dirname, '..');
const output = path.join(root, 'diagnostics', 'design');
const days = Array.from({length:90}, (_,i)=> {
  const date = new Date(); date.setUTCDate(date.getUTCDate()-89+i);
  const users = Math.round(7200+i*58+Math.sin(i*.21)*600+Math.cos(i*.9)*180);
  return {date:date.toISOString().slice(0,10),stats:[37,38,66].includes(i)?null:{
    reports:180+Math.floor(i*.7),
    activeUsers:users,activeGrains:users*3,demoUsers:12,appDemoUsers:8,
  }};
});
const apps = ['Etherpad','Wekan','Davros','Roundcube',null].map((name,i)=>({
  appId:('0123456789abcdefghjkmnpqrstuvwxyz'.repeat(2)).slice(i,i+52),name,
  grains:[8312,6408,4012,2194,137][i],owners:1630-i*300,sharedUsers:2410-i*500,
  appDemoUsers:3,deleted:12-i,demoed:3,reports:242-i*20,
}));
(async()=>{
  await fs.mkdir(output,{recursive:true});
  const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH || '/usr/bin/chromium',headless:true});
  try {
    const page=await browser.newPage({viewport:{width:1440,height:1100},deviceScaleFactor:1});
    const errors=[];
    page.on('pageerror',error=>errors.push(error.message));
    let mode='populated';
    await page.route('http://stats-preview.test/**',async route=>{
      const url=new URL(route.request().url());
      const headers={'Cache-Control':'no-store','Content-Security-Policy':"default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self'; frame-src https: http:; object-src 'none'; base-uri 'none'"};
      if(url.pathname.startsWith('/api/')) {
        let value;
        if(url.pathname==='/api/access')value={read:mode!=='reporter',submit:true};
        else if(url.pathname==='/api/marketplace')value={connected:true,canManage:true};
        else if(url.pathname==='/api/v1/aggregate')value={series:mode==='empty'?days.map(d=>({...d,stats:null})):days};
        else if(url.pathname==='/api/v1/versions')value={versions:mode==='empty'?[]:[{sandstormBuild:308,updateChannel:'dev',reports:3},{reports:1}]};
        else if(url.pathname==='/api/v1/apps')value={apps:mode==='empty'?[]:apps,namesResolved:true};
        else return route.fulfill({status:404,body:'Not found'});
        return route.fulfill({headers,contentType:'application/json',body:JSON.stringify(value)});
      }
      const assets = path.join(root, 'web', 'assets');
      const file = url.pathname === '/' ? path.join(root, 'web', 'index.html') : path.resolve(assets, '.' + url.pathname);
      if (url.pathname !== '/' && !file.startsWith(assets + path.sep)) return route.fulfill({status:404});
      try {
        await route.fulfill({headers, path:file});
      } catch (error) {
        if (error.code !== 'ENOENT') throw error;
        await route.fulfill({status:404});
      }
    });
    await page.goto('http://stats-preview.test/');
    await page.waitForFunction(()=>document.getElementById('status').textContent.startsWith('Updated'));
    assert(await page.locator('.desert').evaluate(img=>img.complete && img.naturalWidth>0),'desert background must load');
    assert.equal(await page.locator('#chart .series-area').count(),3,'missing dates must split the filled chart');
    assert.equal(await page.locator('#version-rows td').first().innerText(), '0.308');
    assert.match(await page.locator('#version-rows').innerText(), /75%/);
    assert.match(await page.locator('#version-rows').innerText(), /Not reported/);
    await page.getByText('Private Package',{exact:false}).waitFor();
    await page.screenshot({path:path.join(output,'desert-desktop.png'),fullPage:true});
    await page.emulateMedia({colorScheme: 'dark'});
    await page.getByRole('button', {name: 'Switch to day mode'}).click();
    await page.emulateMedia({colorScheme: 'light'});
    await page.emulateMedia({colorScheme: 'dark'});
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'day');
    await page.reload();
    assert.equal(await page.locator('html').getAttribute('data-theme'), 'night');
    await page.emulateMedia({colorScheme: 'light'});
    await page.getByRole('button', {name: 'Switch to night mode'}).waitFor();
    await page.locator('#window').selectOption('weekly');
    const weeklyDates = days.filter((row, i) => row.stats &&
      !days.slice(i + 1, i + 1 + (7 - new Date(row.date).getUTCDay()) % 7).some(next => next.stats));
    await page.waitForFunction(count => document.querySelectorAll('.series-dot').length === count, weeklyDates.length);
    assert.deepEqual(await page.locator('.series-dot title').allTextContents().then(titles => titles.map(t => t.slice(0, 10))), weeklyDates.map(row => row.date));
    const months = new Map();
    for (const row of days) if (row.stats) months.set(row.date.slice(0, 7), row.date);
    for (const [windowName, dates] of [['monthly', [...months.values()]], ['forever', [days.findLast(row => row.stats).date]]]) {
      await page.locator('#window').selectOption(windowName);
      await page.waitForFunction(count => document.querySelectorAll('.series-dot').length === count, dates.length);
      assert.deepEqual(await page.locator('.series-dot title').allTextContents().then(titles => titles.map(t => t.slice(0, 10))), dates);
    }
    await page.locator('#window').selectOption('daily');
    await page.locator('#metric').selectOption('reports');
    assert((await page.locator('#chart svg').getAttribute('aria-label')).startsWith('Reports received'));
    await page.locator('#metric').selectOption('activeUsers');
    await page.locator('.daily-values summary').click();
    assert.equal(await page.locator('#daily-rows tr').count(),90);
    await page.locator('.daily-values summary').click();
    for(const width of [390,320]) {
      await page.setViewportSize({width,height:844});
      assert(await page.evaluate(()=>document.documentElement.scrollWidth<=innerWidth),`page overflow at ${width}px`);
      await page.screenshot({path:path.join(output,`desert-mobile-${width}.png`),fullPage:true});
    }
    await page.setViewportSize({width:1440,height:1100});
    mode='empty';await page.reload();
    await page.getByText('No reports in this date range.',{exact:true}).waitFor();
    await page.screenshot({path:path.join(output,'desert-empty.png'),fullPage:true});
    mode='reporter';await page.reload();
    await page.waitForFunction(()=>document.getElementById('status').textContent.startsWith('Reporter access.'));
    assert(await page.locator('#dashboard').isHidden());
    await page.locator('#connections-toggle').click();
    assert(await page.locator('#reporter-connection').isVisible());
    assert(await page.locator('#reader-connection').isHidden());
    await page.screenshot({path:path.join(output,'desert-reporter.png'),fullPage:true});
    assert.equal(await page.locator('.dialog-surface').evaluate(el => getComputedStyle(el).filter), 'none');
    await page.getByRole('button', {name: 'Close connections'}).click();
    await page.getByRole('button', {name: 'Switch to night mode'}).click();
    await page.locator('#connections-toggle').click();
    assert.equal(await page.locator('.dialog-surface').evaluate(el => getComputedStyle(el).filter), 'invert(1)');
    await page.screenshot({path:path.join(output,'desert-connections-night.png'),fullPage:true});
    await page.getByRole('button', {name: 'Close connections'}).click();
    assert(await page.locator('#connections').isHidden());
    await page.locator('#connections-toggle').click();
    const modal = await page.locator('#connections').boundingBox();
    await page.mouse.click(modal.x + 2, modal.y + 2);
    assert(await page.locator('#connections').isVisible());
    await page.mouse.click(2, 2);
    assert(await page.locator('#connections').isHidden());
    assert(await page.locator('#connections-toggle').evaluate(button => button === document.activeElement));
    await page.addInitScript(() => Object.defineProperty(window, 'localStorage', {
      get() { throw new DOMException('Storage blocked', 'SecurityError'); },
    }));
    await page.reload();
    await page.getByRole('button', {name: 'Switch to night mode'}).click();
    assert.equal(await page.locator('body').evaluate(el => getComputedStyle(el).filter), 'invert(1)');
    await page.getByRole('button', {name: 'Switch to day mode'}).click();
    assert.deepEqual(errors,[]);
    console.log(`Preview checks passed: chart gaps, metric switching, daily values, mobile overflow, empty and Reporter states.\nSynthetic-data screenshots: ${output}`);
  } finally {await browser.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
