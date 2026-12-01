// Run against a disposable grain installed from the SPK, with its owner logged in.
// Tokens remain in memory; output contains only assertions and summaries.
const assert = require('node:assert/strict');
const {createHash, randomUUID} = require('node:crypto');
const http = require('node:http');

async function rpc(page, name, ...args) {
  return page.evaluate(({name,args}) => new Promise((resolve,reject) => {
    Meteor.call(name, ...args, (error,result) => error ? reject(new Error(error.reason || error.message)) : resolve(result));
  }), {name,args});
}
function call(token, path, {method='GET',body,headers={},authenticate=true}={}) {
  const host=`api-${createHash('sha256').update('x'+token).digest('hex').slice(0,32)}.local.sandstorm.org:6090`;
  return new Promise((resolve,reject) => {
    const request=http.request({host:'127.0.0.1',port:6090,path,method,
      headers:{Host:host,...(authenticate?{Authorization:`Bearer ${token}`} : {}),'Content-Type':'application/json',...headers}}, response => {
      let text='';response.on('data',chunk=>text+=chunk);response.on('end',()=>{
        let value;try{value=JSON.parse(text);}catch{value=null;}
        resolve({status:response.statusCode,value});
      });
    });
    request.setTimeout(15000,()=>request.destroy(new Error('API request timed out')));
    request.on('error',reject);request.end(body===undefined?undefined:JSON.stringify(body));
  });
}
function denied(status) { assert([401,403,404,410].includes(status),`expected authorization denial, got ${status}`); }
async function eventually(check) {
  const deadline=Date.now()+10000;
  let last;
  do {try{return await check();}catch(error){last=error;await new Promise(r=>setTimeout(r,100));}}while(Date.now()<deadline);
  throw last;
}
async function verify(page) {
  const grainId=page.url().split('/grain/')[1].split('/')[0];
  const accountId=await page.evaluate(()=>Meteor.userId());
  const prefix=randomUUID();
  const mint=(role,parent)=>rpc(page,'newApiToken',parent?{rawParentToken:parent.token}:{accountId},grainId,
    `Permission audit ${prefix}`,role,{webkey:{forSharing:true}}).catch(error=>{throw new Error(`mint ${JSON.stringify(role)} failed: ${error.message}`);});
  const reader=await mint({roleId:0});
  const reporter=await mint({roleId:1});
  // Unknown roles resolve to no permission bits. Do not use custom removal here:
  // the tested Sandstorm build ignores removePermissions (recorded separately).
  const none=await mint({roleId:99});
  const defaultRole=await mint({none:null});
  const snapshot={activeUsers:3,activeGrains:5,demoUsers:0,appDemoUsers:0,apps:{audit:{grains:5}}};
  const report={requestId:prefix,serverId:prefix,timestamp:new Date().toISOString(),daily:snapshot,weekly:snapshot,monthly:snapshot,forever:snapshot};
  const readPaths=['/api/v1/aggregate','/api/v1/apps','/api/v1/versions'];
  assert.deepEqual((await call(reader.token,'/api/access')).value,{read:true,submit:false});
  assert.deepEqual((await call(reporter.token,'/api/access')).value,{read:false,submit:true});
  assert.deepEqual((await call(none.token,'/api/access')).value,{read:false,submit:false});
  assert.deepEqual((await call(defaultRole.token,'/api/access')).value,{read:true,submit:false});
  for (const connection of [reader,reporter,none]) {
    for (const method of ['POST','DELETE']) {
      assert.equal((await call(connection.token,'/api/marketplace',{method,body:method==='POST'?{requestToken:'invalid'}:undefined,
        headers:{'X-Sandstorm-Permissions':'read, submit, manageMarketplace'}})).status,403);
    }
  }
  for (const path of readPaths) {
    assert.equal((await call(reader.token,path)).status,200);
    assert.equal((await call(reader.token,path,{method:'HEAD'})).status,200);
    assert.equal((await call(reporter.token,path)).status,403);
    assert.equal((await call(reporter.token,path,{method:'HEAD'})).status,403);
    assert.equal((await call(none.token,path)).status,403);
    denied((await call(reader.token,path,{authenticate:false})).status);
  }
  for(const connection of [reader,none]) assert.equal((await call(connection.token,'/data',{method:'POST',body:report})).status,403);
  assert.equal((await call(reporter.token,'/data',{method:'POST',body:report})).status,201);
  assert.equal((await call(reporter.token,'/data',{method:'POST',body:report})).status,200);
  for (const type of ['text/plain','application/x-www-form-urlencoded','multipart/form-data; boundary=x']) {
    assert.equal((await call(reporter.token,'/data',{method:'POST',body:report,headers:{'Content-Type':type}})).status,415);
  }
  const spoof={'X-Sandstorm-Permissions':'read, submit','X-Sandstorm-User-Id':accountId,'X-Sandstorm-Api':'aggregates-v1','X-Sandstorm-Session-Type':'normal'};
  assert.equal((await call(reader.token,'/data',{method:'POST',body:report,headers:spoof})).status,403);
  assert.equal((await call(reporter.token,'/api/v1/aggregate',{headers:spoof})).status,403);
  assert.equal((await call(none.token,'/api/v1/aggregate',{headers:spoof})).status,403);
  for(const path of ['/stats.sqlite3','/var/stats.sqlite3','/api/v1/reports','/api/v1/rebuild','/api/v1/../data']) {
    const result=await call(reader.token,path);
    assert([403,404,405].includes(result.status),`unexpected route ${path}: ${result.status}`);
  }
  for(const [parent,expected] of [[reader,{read:true,submit:false}],[reporter,{read:false,submit:true}]]) {
    const child=await mint({allAccess:null},parent);
    const grandchild=await mint({allAccess:null},child);
    for(const connection of [child,grandchild]) assert.deepEqual((await call(connection.token,'/api/access')).value,expected);
  }
  const readerToReporter=await mint({roleId:1},reader);
  const reporterToReader=await mint({roleId:0},reporter);
  for(const connection of [readerToReporter,reporterToReader]) {
    assert.deepEqual((await call(connection.token,'/api/access')).value,{read:false,submit:false});
    assert.equal((await call(connection.token,'/data',{method:'POST',body:report})).status,403);
    assert.equal((await call(connection.token,'/api/v1/aggregate')).status,403);
  }
  const full=await mint({allAccess:null});
  const child=await mint({allAccess:null},full);
  assert.deepEqual((await call(child.token,'/api/access')).value,{read:true,submit:true});
  await rpc(page,'updateApiToken',full.id,{roleAssignment:{roleId:0}});
  await eventually(async()=>assert.deepEqual((await call(child.token,'/api/access')).value,{read:true,submit:false}));
  assert.equal((await call(child.token,'/data',{method:'POST',body:report})).status,403);
  await rpc(page,'updateApiToken',full.id,{revoked:true});
  await eventually(async()=>denied((await call(child.token,'/api/v1/aggregate')).status));
  denied((await call(full.token,'/api/v1/aggregate')).status);
  // Keep only these live fixtures for anonymous UI and Powerbox checks in the browser harness.
  return {reader,reporter,none,grainId,summary:'Packaged API matrix, HEAD, default/zero grants, missing auth, header spoofing, hidden routes, child/grandchild attenuation, live downgrade, and parent revocation passed'};
}
// Exercise cookie-authenticated UI requests too: API webkeys do not use cookies.
async function verifyBrowser(page, grain) {
  const target = new URL(grain.url());
  const cookies = await page.context().cookies(target.href);
  const cookie = cookies.map(c=>`${c.name}=${c.value}`).join('; ');
  const send = (origin, contentType, method='POST') => new Promise((resolve,reject)=>{
    const request=http.request({host:'127.0.0.1',port:6090,path:'/data',method,
      headers:{Host:target.host,Cookie:cookie,Origin:origin,'Content-Type':contentType,
        ...(method==='OPTIONS'?{'Access-Control-Request-Method':'POST','Access-Control-Request-Headers':'content-type'}:{})}},response=>{
      response.resume();response.on('end',()=>resolve({status:response.statusCode,allowOrigin:response.headers['access-control-allow-origin']}));
    });
    request.on('error',reject);request.setTimeout(15000,()=>request.destroy(new Error('UI request timed out')));
    request.end(method==='POST'?'{}':undefined);
  });
  // Invalid JSON report reaches validation only for the legitimate JSON request.
  assert.equal((await send(target.origin,'application/json')).status,400);
  assert.equal((await send(target.origin,'text/plain')).status,415);
  assert.equal((await send('null','text/plain')).status,415);
  assert.equal((await send('https://untrusted.example','text/plain')).status,403);
  const preflight=await send('null','application/json','OPTIONS');
  assert(!preflight.allowOrigin,'cross-origin JSON must not receive CORS authorization');
  return 'Cookie-authenticated UI: JSON accepted, simple requests rejected, foreign Origin blocked, null-Origin JSON preflight denied';
}
module.exports={verify,verifyBrowser,rpc,call,denied};
