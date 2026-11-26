import assert from 'node:assert/strict';
import { readFile } from 'node:fs/promises';
const source = await readFile(new URL('../integration/stats-report-retry.js', import.meta.url), 'utf8');
const { createStatsReporter } = await import('data:text/javascript;base64,' + Buffer.from(source).toString('base64'));
let clock = 0, allowed = true, send;
const records = new Map(), delivered = [];
const queue = {
  async insertAsync(row) { assert(!records.has(row._id)); records.set(row._id, structuredClone(row)); },
  async findOneAsync() { return structuredClone([...records.values()].filter(r => !r.failed && r.nextAttempt <= new Date(clock)).sort((a,b) => a.nextAttempt-b.nextAttempt)[0]); },
  async updateAsync(id, update) { Object.assign(records.get(id), structuredClone(update.$set)); },
  async removeAsync(id) { records.delete(id); },
};
function reporter() { return createStatsReporter({ queue, post: async payload => {
  delivered.push(structuredClone(payload)); await send(payload);
}, enabled: async () => allowed, now: () => clock, random: () => .5, log: () => {} }); }
const original = {requestId:'persist',timestamp:new Date(0),serverAge:7,daily:{activeUsers:3}};
let client = reporter();
await client.enqueue(original);
original.serverAge=8;
clock=30000;
send=async () => {throw {response:{statusCode:503,headers:{'retry-after':'120'}}};};
await client.drain();
assert.equal(records.get('persist').attempts,1);
assert.equal(+records.get('persist').nextAttempt,150000);
assert.equal(delivered[0].serverAge,7);
// Restart: the new reporter has no in-memory knowledge of the earlier attempt.
client=reporter(); send=async()=>{};
clock=149999; await client.drain(); assert.equal(delivered.length,1);
allowed=false;clock=150000;await client.drain();assert.equal(delivered.length,1);
allowed=true;await client.drain();assert.equal(records.size,0);
assert.deepEqual(delivered[0],delivered[1]);
// Permanent failures are retained, not hammered or discarded.
await client.enqueue({requestId:'invalid'});clock+=30000;
send=async()=>{throw {response:{statusCode:400}};};await client.drain();
assert.equal(records.get('invalid').failed,true);
clock+=86400000;const before=delivered.length;await client.drain();assert.equal(delivered.length,before);
// Concurrent timer ticks must not send a report twice.
await client.enqueue({requestId:'concurrent'});clock+=30000;
let release, started;
const startedPromise=new Promise(resolve=>{started=resolve;});
send=()=>{started();return new Promise(resolve=>{release=resolve;});};
const first=client.drain();await startedPromise;await client.drain();
assert.equal(delivered.length,before+1);release();await first;
// Network failures and 429 remain queued; backoff grows and respects HTTP-date Retry-After.
await client.enqueue({requestId:'network'});clock+=30000;
send=async()=>{throw new Error('connection lost');};await client.drain();
assert.equal(records.get('network').attempts,1);assert.equal(+records.get('network').nextAttempt,clock+30000);
clock+=30000;
send=async()=>{throw {response:{statusCode:429,headers:{'retry-after':new Date(clock+180000).toUTCString()}}};};
await client.drain();assert.equal(records.get('network').attempts,2);
assert.equal(+records.get('network').nextAttempt,clock+180000);
console.log('Persisted retries, stable payload, restart, opt-out, backoff, Retry-After, permanent errors, and concurrent drains: passed');
