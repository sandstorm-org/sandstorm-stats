'use strict';
const $ = id => document.getElementById(id);
const format = n => new Intl.NumberFormat().format(n);
let series = [], downloadUrl, loadNumber = 0, appsNumber = 0;
const metricNames = {activeUsers:'Active users', activeGrains:'Active grains', reports:'Reports received', reportingServers:'Reporting servers', reportsWithoutServerId:'Reports without server ID', demoUsers:'Demo users', appDemoUsers:'App demo users'};

async function api(path) {
  const response = await fetch(path);
  if (!response.ok) {
    let message = `Request failed (${response.status})`;
    try { message = (await response.json()).error || message; } catch (_) {}
    throw new Error(message);
  }
  return response.json();
}
function cell(row, text, cls) {
  const td = document.createElement('td'); td.textContent = text;
  if (cls) { td.className = cls; td.title = text; }
  row.append(td);
}
function emptyRow(target, text, columns) {
  const row = document.createElement('tr'); cell(row,text); row.firstChild.colSpan = columns;
  target.replaceChildren(row);
}
function svgNode(name, attributes, text) {
  const node = document.createElementNS('http://www.w3.org/2000/svg',name);
  for (const [key,value] of Object.entries(attributes)) node.setAttribute(key,value);
  if (text !== undefined) node.textContent = text;
  return node;
}
function drawChart() {
  const target = $('chart'), metric = $('metric').value;
  target.replaceChildren();
  if (!series.some(p => p.stats)) {
    const p = document.createElement('p'); p.className='empty'; p.textContent='No reports in this date range.'; target.append(p); return;
  }
  const width=Math.max(300,target.clientWidth), height=270, left=65, right=20, top=18, bottom=40;
  const svg=svgNode('svg',{viewBox:`0 0 ${width} ${height}`,role:'img','aria-label':`${metricNames[metric]} by report date. Exact values are in the Daily values table.`});
  const max=Math.max(1,...series.filter(p=>p.stats).map(p=>p.stats[metric]));
  const x=i=>left+i*(width-left-right)/Math.max(1,series.length-1);
  const y=n=>height-bottom-n*(height-top-bottom)/max;
  for(let i=0;i<=4;i++) {
    const value=max*i/4;
    svg.append(svgNode('line',{x1:left,y1:y(value),x2:width-right,y2:y(value),class:'grid-line'}));
    svg.append(svgNode('text',{x:left-10,y:y(value)+4,'text-anchor':'end'},new Intl.NumberFormat(undefined,{notation:'compact',maximumFractionDigits:1}).format(value)));
  }
  let path='';
  series.forEach((p,i)=>{
    if (!p.stats) { if(path) svg.append(svgNode('path',{d:path,class:'series-line'})); path=''; return; }
    path+=`${path?' L':'M'}${x(i)} ${y(p.stats[metric])}`;
    const dot=svgNode('circle',{cx:x(i),cy:y(p.stats[metric]),r:series.length>100?2:3,class:'series-dot'});
    dot.append(svgNode('title',{},`${p.date}: ${format(p.stats[metric])}`)); svg.append(dot);
  });
  if(path) svg.append(svgNode('path',{d:path,class:'series-line'}));
  [0,Math.floor((series.length-1)/2),series.length-1].forEach((i,n)=>svg.append(svgNode('text',{x:x(i),y:height-10,'text-anchor':n===0?'start':n===2?'end':'middle'},series[i].date)));
  target.append(svg);
}
async function loadApps() {
  const ticket=++appsNumber;
  $('apps-status').textContent='Loading…'; $('app-rows').replaceChildren();
  try {
    const data=await api(`api/v1/apps?${new URLSearchParams({window:$('window').value,date:$('app-date').value})}`);
    if(ticket!==appsNumber)return;
    for(const a of data.apps) {
      const name=a.name || (data.namesResolved?'Private Package':null);
      const row=document.createElement('tr'); cell(row,name || a.appId,name?'app-name':'app-id');
      if(name) { const id=document.createElement('small');id.textContent=a.appId;row.firstChild.append(id); }
      for(const key of ['grains','owners','sharedUsers','appDemoUsers','deleted','demoed','reports']) cell(row,format(a[key]));
      $('app-rows').append(row);
    }
    if(!data.apps.length)emptyRow($('app-rows'),'No app activity reported for this date.',8);
    $('apps-status').textContent=data.truncated?'Showing the top 1,000 apps by grains.':'';
  } catch(error) { if(ticket===appsNumber)$('apps-status').textContent=error.message; }
}
async function load() {
  const ticket=++loadNumber;
  $('refresh').disabled=true; $('status').className=''; $('status').textContent='Loading…';
  const now=new Date(), to=now.toISOString().slice(0,10);
  now.setUTCDate(now.getUTCDate()-Number($('days').value)+1);
  try {
    const data=await api(`api/v1/aggregate?${new URLSearchParams({window:$('window').value,from:now.toISOString().slice(0,10),to})}`);
    if(ticket!==loadNumber)return;
    series=data.series;
    const latest=series.findLast(p=>p.stats);
    $('snapshot-date').textContent=latest?`${latest.date} UTC`:'';
    $('server-coverage').textContent=latest?`${format(latest.stats.reportsWithoutServerId)} reports without a server ID on ${latest.date}; excluded from the server count.`:'';
    $('cards').replaceChildren();
    for(const key of ['reports','activeUsers','activeGrains','reportingServers']) {
      const card=document.createElement('div'); card.className='card';
      const label=document.createElement('div');label.className='label';label.textContent=metricNames[key];
      const value=document.createElement('div');value.className='value';value.textContent=latest?format(latest.stats[key]):'—';
      card.append(label,value);$('cards').append(card);
    }
    $('daily-rows').replaceChildren();
    for(const p of [...series].reverse()) {
      const row=document.createElement('tr');cell(row,p.date);
      for(const key of ['reports','reportingServers','reportsWithoutServerId','activeUsers','activeGrains','demoUsers','appDemoUsers'])cell(row,p.stats?format(p.stats[key]):'—');
      $('daily-rows').append(row);
    }
    drawChart();
    $('app-date').max=to; $('app-date').value=latest?latest.date:to;
    await loadApps();
    if(ticket!==loadNumber)return;
    if(downloadUrl)URL.revokeObjectURL(downloadUrl);
    downloadUrl=URL.createObjectURL(new Blob([JSON.stringify(data,null,2)],{type:'application/json'}));
    $('download').href=downloadUrl;
    $('status').textContent=latest?`Updated ${new Date().toLocaleTimeString()}`:'No reports yet. Use Connect to create a reporter token.';
  } catch(error) {
    if(ticket===loadNumber){$('status').textContent=error.message;$('status').className='error';}
  } finally {if(ticket===loadNumber)$('refresh').disabled=false;}
}
let pendingRpc, rpcSequence = 0;
function token(roleId) {
  if(window.parent===window){$('connection-status').textContent='Open this app in Sandstorm to create tokens.';return;}
  // Correlation only, not a credential; works on HTTP development servers too.
  pendingRpc=`stats-token-${Date.now()}-${++rpcSequence}`;
  const path=roleId===1?'data':'api/v1/aggregate';
  $('connection-status').textContent='Creating connection…';
  window.parent.postMessage({renderTemplate:{rpcId:pendingRpc,roleAssignment:{roleId},petname:roleId===1?'Stats reporter':'Stats aggregates',
    template:`Endpoint: ${location.protocol}//$API_HOST/${path}\nAuthorization: Bearer $API_TOKEN`,clipboardButton:'right'}},'*');
}
window.addEventListener('message',event=>{
  if(event.source!==window.parent || !pendingRpc || event.data?.rpcId!==pendingRpc)return;
  pendingRpc=undefined;
  if(event.data.error){$('connection-status').textContent=String(event.data.error);return;}
  try {
    const url=new URL(event.data.uri);
    if(!['https:','http:'].includes(url.protocol))throw new Error('Invalid connection URL');
    // Offer URLs differ only by fragment. Replace the iframe so Sandstorm's
    // template script runs again when switching between reporter and reader.
    const frame=$('token-frame').cloneNode(false);
    frame.src=url.href;frame.hidden=false;$('token-frame').replaceWith(frame);
    $('connection-status').textContent='Use the token within five minutes to activate it. Manage or revoke it from Sandstorm sharing.';
  } catch(error) {$('connection-status').textContent=error.message;}
});
$('connections-toggle').onclick=()=>{const show=$('connections').hidden;$('connections').hidden=!show;$('connections-toggle').setAttribute('aria-expanded',String(show));};
$('reporter-token').onclick=()=>token(1);
$('reader-token').onclick=()=>token(0);
$('refresh').onclick=load;$('window').onchange=load;$('days').onchange=load;
window.addEventListener('resize',drawChart);
$('metric').onchange=drawChart;$('app-date').onchange=loadApps;
api('api/access').then(access=>{
  $('reporter-connection').hidden=!access.submit;$('reader-connection').hidden=!access.read;
  if(access.read){$('dashboard').hidden=false;load();marketplaceStatus().catch(error=>{$('marketplace-status').textContent=error.message;});}
  else {$('status').textContent=access.submit?'Reporter access. You can submit reports; reading statistics requires reader access.':'No stats permissions.';}
}).catch(error=>{$('status').textContent=error.message;$('status').className='error';});

// Generated from integration/powerbox.capnp marketplaceQuery.
const marketplaceQuery = 'EA5QAQEAABEBF1EEAQH/x80lxnnjecgAQAMxCSIBAAH/aHR0cHM6Ly8DYXBwLWluZGV4LnNhbmRzdG9ybS5pby9hB3Bwcw==';
let marketplaceConnected = false, marketplaceRpc;
async function marketplaceStatus() {
  const state = await api('api/marketplace');
  marketplaceConnected = state.connected;
  $('marketplace-toggle').hidden = !state.canManage;
  $('marketplace-toggle').textContent = state.connected ? 'disconnect marketplace' : 'resolve app ids from marketplace';
}
async function changeMarketplace(method, body) {
  const response = await fetch('api/marketplace', {method,headers:{'Content-Type':'application/json'},body:body?JSON.stringify(body):undefined});
  if(!response.ok) {
    let message = 'Marketplace connection failed';
    try {message=(await response.json()).error || message;} catch (_) {}
    throw new Error(message);
  }
}
$('marketplace-toggle').onclick = async () => {
  $('marketplace-status').textContent='';
  $('marketplace-toggle').disabled=true;
  if(marketplaceConnected) {
    try {await changeMarketplace('DELETE');await marketplaceStatus();await loadApps();}
    catch(error) {$('marketplace-status').textContent=error.message;}
    finally {$('marketplace-toggle').disabled=false;}
  } else {
    marketplaceRpc=`marketplace-${Date.now()}-${++rpcSequence}`;
    window.parent.postMessage({powerboxRequest:{rpcId:marketplaceRpc,query:[marketplaceQuery],saveLabel:{defaultText:'Marketplace app names'}}},'*');
  }
};
window.addEventListener('message', async event => {
  if(event.source!==window.parent || !marketplaceRpc || event.data?.rpcId!==marketplaceRpc)return;
  marketplaceRpc=undefined;
  try {
    if(event.data.error)throw new Error(String(event.data.error));
    if(event.data.token) {
      $('marketplace-status').textContent='Resolving app names…';
      await changeMarketplace('POST',{requestToken:event.data.token});
      $('marketplace-status').textContent='';
    }
  } catch(error) {$('marketplace-status').textContent=error.message;}
  finally {
    try {await marketplaceStatus();await loadApps();} catch(error) {$('marketplace-status').textContent=error.message;}
    $('marketplace-toggle').disabled=false;
  }
});
