// PLAYWRIGHT_MODULE=/path/to/playwright node tests/browser.cjs
// Requires a running spktool dev session. Creates a disposable test grain.
const assert = require('node:assert/strict');
const {randomUUID} = require('node:crypto');

async function verify(page, grain) {
  await grain.locator('#dashboard').waitFor({state:'visible'});
  if (await grain.locator('#connections').isHidden()) await grain.locator('#connections-toggle').click();
  async function token(button) {
    const previous = await grain.locator('#token-frame').getAttribute('src');
    await grain.locator(button).click();
    await grain.waitForFunction(previous => {
      const frame=document.getElementById('token-frame');
      return frame.src && frame.getAttribute('src') !== previous;
    }, previous);
    const frame = await (await grain.locator('#token-frame').elementHandle()).contentFrame();
    await frame.waitForURL(await grain.locator('#token-frame').getAttribute('src'));
    await frame.waitForFunction(() => /^https?:\/\/[^\s#]+#[^\s#]+$/.test(document.querySelector('#text')?.textContent || ''));
    const url = new URL(await frame.locator('#text').textContent());
    assert.equal(url.pathname, button === '#reporter-token' ? '/data' : '/api/v1/aggregate');
    const token = url.hash.slice(1);
    url.hash = '';
    return {endpoint: url.href, token};
  }
  async function call(connection,path,body,extraHeaders={}) {
    const target = new URL(path,connection.endpoint);
    const host = target.host; target.hostname='127.0.0.1';
    return new Promise((resolve,reject)=>{
      const request=require('node:http').request(target,{method:body?'POST':'GET',headers:{Host:host,Authorization:`Bearer ${connection.token}`,'Content-Type':'application/json',...extraHeaders}},response=>{
        let text='';response.on('data',chunk=>text+=chunk);response.on('end',()=>{
          let parsed;try{parsed=JSON.parse(text);}catch(_){parsed={unexpectedResponse:text.slice(0,400)};}
          resolve({status:response.statusCode,body:parsed});
        });
      });request.on('error',reject);request.end(body?JSON.stringify(body):undefined);
    });
  }
  const reporter=await token('#reporter-token');
  const prefix=randomUUID();
  let last;
  for(let day=30;day>=1;day--) {
    const timestamp=new Date();timestamp.setUTCDate(timestamp.getUTCDate()-day);timestamp.setUTCHours(10,0,0,0);
    const users=120+(30-day)*3+Math.round(Math.sin(day)*12);
    const snapshot=multiplier=>({activeUsers:users*multiplier,activeGrains:users*multiplier*2,demoUsers:2,appDemoUsers:3,apps:{
      'test-app-a':{grains:users*multiplier,owners:users,sharedUsers:Math.round(users/3)},
      'test-app-b':{grains:users*multiplier,owners:Math.round(users/2),deleted:2}
    }});
    last={serverId:`server-${prefix}`,requestId:`${prefix}-${day}`,timestamp:timestamp.toISOString(),daily:snapshot(1),weekly:snapshot(3),monthly:snapshot(6),forever:snapshot(10)};
    assert.equal((await call(reporter,'/data',last)).status,201);
  }
  assert.equal((await call(reporter,'/data',last)).body.duplicate,true);
  assert.equal((await call(reporter,'/api/v1/aggregate')).status,403,'reporter read denied');
  assert.equal((await call(reporter,'/api/v1/aggregate',null,{'X-Sandstorm-Permissions':'read'})).status,403,'spoof read denied');
  const reader=await token('#reader-token');
  assert.equal((await call(reader,'/data',last)).status,403,'reader write denied');
  const aggregate=await call(reader,'/api/v1/aggregate?window=daily');
  assert.equal(aggregate.status,200);
  assert(aggregate.body.series.some(row=>row.stats?.reportingServers===1 && row.stats.reportsWithoutServerId===0));
  assert(aggregate.body.series.some(row=>row.stats?.activeUsers===last.daily.activeUsers));
  await grain.locator('#connections-close').click();
  await grain.locator('#refresh').click();
  await grain.waitForFunction(()=>document.getElementById('status').textContent.startsWith('Updated'));
  assert.equal(await grain.locator('#chart svg').count(),1);
  assert((await grain.locator('#server-coverage').innerText()).startsWith('0 reports without'));
  await grain.locator('#metric').selectOption('reportingServers');
  assert((await grain.locator('#chart svg').getAttribute('aria-label')).startsWith('Reporting servers'));
  await grain.locator('#metric').selectOption('activeUsers');
  assert.equal(await grain.locator('#app-rows tr').count(),2);
  await grain.locator('#window').selectOption('monthly');
  await grain.waitForFunction(expected=>document.querySelectorAll('.card .value')[1].textContent.replaceAll(',','')===String(expected),last.monthly.activeUsers);
  await grain.locator('#window').selectOption('daily');
  await grain.waitForFunction(expected=>document.querySelectorAll('.card .value')[1].textContent.replaceAll(',','')===String(expected),last.daily.activeUsers);
  await page.screenshot({path:'/tmp/sandstorm-stats-desktop.png',fullPage:true});
  await page.setViewportSize({width:420,height:900});
  await page.screenshot({path:'/tmp/sandstorm-stats-mobile.png',fullPage:true});
  assert(await grain.evaluate(()=>document.documentElement.scrollWidth<=innerWidth));
  await page.setViewportSize({width:1400,height:1000});
  return 'Role-limited tokens, real ApiSession ingestion, retries, header spoof rejection, aggregates, filters, and responsive layout passed.';
}
module.exports=verify;
if(require.main===module) (async()=>{
  const {chromium}=require(process.env.PLAYWRIGHT_MODULE || 'playwright');
  const browser=await chromium.launch({executablePath:process.env.CHROMIUM_PATH || '/usr/bin/chromium',headless:true,args:['--no-sandbox','--host-resolver-rules=MAP *.local.sandstorm.org 127.0.0.1, MAP local.sandstorm.org 127.0.0.1']});
  try {
    const page=await browser.newPage({viewport:{width:1400,height:1000}});
    await page.goto('http://local.sandstorm.org:6090');
    await page.getByText('with a Dev account',{exact:false}).click();
    await page.getByRole('button',{name:'Alice (admin)',exact:true}).click();
    await page.getByText('Sandstorm Stats',{exact:true}).click();
    await page.getByText('(Dev) Create new stats collector',{exact:true}).click();
    await page.waitForSelector('iframe.grain-frame');
    const grain=await (await page.locator('iframe.grain-frame').elementHandle()).contentFrame();
    console.log(await verify(page,grain));
    console.log('Test grain:',page.url());
  } finally {await browser.close();}
})().catch(error=>{console.error(error);process.exitCode=1;});
