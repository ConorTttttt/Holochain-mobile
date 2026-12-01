import test from 'node:test';
import assert from 'node:assert/strict';
import { MessageChannel } from 'node:worker_threads';
import { createGuestAdapter } from './guest-adapter.mjs';
const hash = (kind, n = 1) => [132, kind, 36, ...Array(36).fill(n)];
const dna = hash(45), agent = hash(32), lobby = hash(41);
const gateway = 'https://example.test';
const code = 'b1.' + 'a'.repeat(32);
function harness(t, respond = m => {
  switch (m.op) {
    case 'connect': return { dna, agent };
    case 'app_info': return { status: 'enabled', cells: [[dna, agent]] };
    case 'connection_status': return { linkerUrl: gateway, authenticated: false, wsHealthy: false, httpHealthy: true };
    case 'network_status': return { linkerUrl: gateway, hasSession: false };
    case 'selected_lobby': return lobby;
    default: return null;
  }
}, timeoutMs = 1000) {
  const { port1, port2 } = new MessageChannel();
  const seen = [];
  const bridge = createGuestAdapter(port1, { dna, gateway, timeoutMs });
  port2.on('message', frame => {
    const m = JSON.parse(frame); seen.push(m);
    const result = respond(m);
    if (result !== undefined) port2.postMessage(JSON.stringify({ id: m.id, ok: true, result }));
  });
  t.after(() => { bridge.dispose(); port2.close(); });
  return { ...bridge, port2, seen };
}
const call = (api, fn_name, payload = null) => api.callZome({ zome_name: 'game', fn_name, payload });
test('identity and app info; status is never manufactured', async t => {
  const { api } = harness(t); await api.connect();
  assert.deepEqual([...api.myPubKey], agent);
  assert.deepEqual(await api.appInfo('imposter-browser-poc'), {status:'enabled', cells:[[dna,agent]]});
  assert.equal((await api.getConnectionStatus()).authenticated, false);
  assert.equal((await api.getNetworkStatus()).hasSession, false);
});
test('guest-only typed lobby operations', async t => {
  const { api, seen } = harness(t); await api.connect();
  assert.deepEqual(await call(api, 'get_selected_browser_lobby'), lobby);
  await call(api, 'get_browser_game_state', Uint8Array.from(lobby));
  await call(api, 'join_browser_lobby', {code, display_name:'Guest'});
  await call(api, 'reopen_browser_lobby', code);
  assert.deepEqual(seen.slice(1).map(({op,args}) => [op,args]), [
    ['selected_lobby',null], ['selected_lobby_state',{lobby}],
    ['join_lobby_by_code',{code,display_name:'Guest'}], ['reopen_joined_lobby',{code}]
  ]);
});
test('host, role, signing and arbitrary calls not exposed', async t => {
  const { api, seen } = harness(t); await api.connect();
  for (const fn of ['create_browser_lobby','start_browser_round','get_browser_lobby_role','request_browser_kill','deal_roles','call_remote','__proto__'])
    await assert.rejects(call(api, fn));
  await assert.rejects(api.callZome({zome_name:'other',fn_name:'get_selected_browser_lobby',payload:null}));
  assert.equal(api.signJoiningNonce, undefined); assert.equal(api.installApp, undefined);
  assert.equal(seen.length, 1);
});
test('bad inputs fail before crossing port', async t => {
  const { api, seen } = harness(t); await assert.rejects(call(api,'get_selected_browser_lobby')); await api.connect();
  for (const p of [agent, Array(39).fill(256), lobby.slice(1), {data:lobby}]) await assert.rejects(call(api,'get_browser_game_state',p));
  for (const p of [{code,display_name:' '},{code:'bad',display_name:'G'},{code,display_name:'G',extra:1}]) await assert.rejects(call(api,'join_browser_lobby',p));
  await assert.rejects(api.configureNetwork({linkerUrl:'https://other.test'}));
  await assert.rejects(api.appInfo('other'));
  assert.equal(seen.length,1);
});
test('wrong DNA and changed identity close the lease', async t => {
  const first = harness(t, () => ({dna:hash(45,2),agent}));
  await assert.rejects(first.api.connect()); assert.equal(first.api.myPubKey, undefined);
  let n=0; const second = harness(t, () => ({dna,agent:hash(32,++n)}));
  await second.api.connect(); await assert.rejects(second.api.connect());
  assert.equal(second.api.myPubKey, undefined);
});
test('bounded pending work; disposal rejects all and prevents reuse', async t => {
  const { api, dispose } = harness(t, m => m.op === 'connect' ? {dna,agent} : undefined);
  await api.connect(); const pending = Array.from({length:8}, () => call(api,'get_selected_browser_lobby'));
  const settled = Promise.allSettled(pending);
  await assert.rejects(call(api,'get_selected_browser_lobby'), /busy/); dispose();
  assert.ok((await settled).every(x=>x.status==='rejected')); await assert.rejects(api.connect(), /closed/);
});
test('out-of-order replies correlate; late duplicates cannot complete new calls', async t => {
  const { api, port2 } = harness(t, m => m.op === 'connect' ? {dna,agent} : undefined);
  await api.connect();
  const replies = []; port2.on('message', raw => {
    const m=JSON.parse(raw); if (m.op === 'connect') return; replies.push(m);
    if (replies.length===2) for (const r of [...replies].reverse()) port2.postMessage(JSON.stringify({id:r.id,ok:true,result:r.id===2?lobby:null}));
    if (replies.length===3) { port2.postMessage(JSON.stringify({id:2,ok:true,result:lobby})); port2.postMessage(JSON.stringify({id:m.id,ok:true,result:null})); }
  });
  const a=call(api,'get_selected_browser_lobby'), b=call(api,'get_selected_browser_lobby');
  assert.deepEqual(await a,lobby); assert.equal(await b,null); assert.equal(await call(api,'get_selected_browser_lobby'),null);
});
test('malformed response closes bridge', async t => {
  const {api,port2}=harness(t,m=>m.op==='connect'?{dna,agent}:undefined); await api.connect();
  const p=call(api,'get_selected_browser_lobby'); port2.postMessage('{'); await assert.rejects(p,/closed/);
});
test('timeout is not success', async t => {
  const {api}=harness(t,()=>undefined,25); await assert.rejects(api.connect(),/timed out/); assert.equal(api.myPubKey,undefined);
});
