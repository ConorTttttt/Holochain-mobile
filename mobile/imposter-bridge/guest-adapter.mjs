// Guest-only frontend contract. The trusted native dispatcher must independently
// validate every request. Not a production bridge or a native authorization layer.
const APP = 'imposter-browser-poc';
const CODE = /^b1\.(?:[0-9a-f]{32}|uhCkk[A-Za-z0-9_-]{48})$/;
const LIMIT = 4096;
const MAX_PENDING = 8;
const RESPONSE_LIMIT = 256 * 1024;
const HASH_PREFIX = { agent: [132, 32, 36], dna: [132, 45, 36], action: [132, 41, 36] };
function fail() { throw new Error('Invalid Imposter guest bridge message'); }
function exact(value, keys) {
  if (!value || typeof value !== 'object' || Array.isArray(value) ||
      Object.keys(value).length !== keys.length || !keys.every(k => Object.hasOwn(value, k))) fail();
}
function bytes(value, type) {
  if (!(Array.isArray(value) || value instanceof Uint8Array) || value.length !== 39 ||
      !Array.from(value).every(n => Number.isInteger(n) && n >= 0 && n <= 255) ||
      !HASH_PREFIX[type].every((n, i) => value[i] === n)) fail();
  return Array.from(value);
}
function equal(a, b) { return a.every((n, i) => n === b[i]); }
function code(value) { if (typeof value !== 'string' || !CODE.test(value)) fail(); return value; }
function origin(value) {
  if (typeof value !== 'string') fail();
  const url = new URL(value);
  if (url.protocol !== 'https:' || url.origin !== value) fail();
  return value;
}
function size(value) { return new TextEncoder().encode(value).length; }

// The port must be supplied by the origin-restricted Android host, not obtained
// through a page-controlled window event. One instance per trusted port lease.
export function createGuestAdapter(port, { dna, gateway, timeoutMs = 10000 }) {
  const expectedDna = bytes(dna, 'dna');
  const expectedGateway = origin(gateway);
  if (!Number.isSafeInteger(timeoutMs) || timeoutMs < 1 || timeoutMs > 60000) fail();
  let closed = false, sequence = 0, agent = null;
  const pending = new Map();
  function dispose() {
    if (closed) return;
    closed = true; agent = null;
    for (const entry of pending.values()) { clearTimeout(entry.timer); entry.reject(new Error('Imposter bridge closed')); }
    pending.clear(); port.onmessage = null; port.onmessageerror = null; port.close();
  }
  port.onmessage = event => {
    if (closed) return;
    try {
      if (typeof event.data !== 'string' || size(event.data) > RESPONSE_LIMIT) fail();
      const message = JSON.parse(event.data);
      if (message?.ok === true) exact(message, ['id', 'ok', 'result']);
      else if (message?.ok === false) exact(message, ['id', 'ok']);
      else fail();
      if (!Number.isSafeInteger(message.id) || message.id < 1 || message.id > sequence) fail();
      const entry = pending.get(message.id);
      if (!entry) return; // timed out or duplicate, never assigned to another call
      pending.delete(message.id); clearTimeout(entry.timer);
      if (message.ok) entry.resolve(message.result);
      else entry.reject(new Error('Native Imposter operation rejected'));
    } catch { dispose(); }
  };
  port.onmessageerror = dispose;
  port.start?.();
  async function request(op, args = null) {
    if (closed) throw new Error('Imposter bridge closed');
    if (pending.size >= MAX_PENDING) throw new Error('Imposter bridge busy');
    if (sequence >= Number.MAX_SAFE_INTEGER) { dispose(); fail(); }
    const id = ++sequence;
    const frame = JSON.stringify({ id, op, args });
    if (size(frame) > LIMIT) fail();
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => { pending.delete(id); reject(new Error('Native Imposter operation timed out')); }, timeoutMs);
      pending.set(id, { resolve, reject, timer });
      try { port.postMessage(frame); } catch { dispose(); }
    });
  }
  function connected() { if (closed || !agent) throw new Error('Native Imposter identity unavailable'); }
  async function status(op, fieldNames) {
    connected();
    const value = await request(op);
    exact(value, ['linkerUrl', ...fieldNames]);
    if (value.linkerUrl !== expectedGateway || !fieldNames.every(k => typeof value[k] === 'boolean')) fail();
    return value;
  }
  const api = Object.freeze({
    isWebConductor: true, // compatibility marker only; does not assert readiness
    get myPubKey() { return agent ? Uint8Array.from(agent) : undefined; },
    async connect() {
      const value = await request('connect');
      exact(value, ['agent', 'dna']);
      const next = bytes(value.agent, 'agent');
      if (!equal(bytes(value.dna, 'dna'), expectedDna) || (agent && !equal(agent, next))) { dispose(); fail(); }
      if (closed) fail();
      agent = next;
    },
    async appInfo(appId) {
      connected(); if (appId !== APP) fail();
      const value = await request('app_info');
      exact(value, ['status', 'cells']);
      if (value.status !== 'enabled' || !Array.isArray(value.cells) || value.cells.length !== 1 ||
          !Array.isArray(value.cells[0]) || value.cells[0].length !== 2 ||
          !equal(bytes(value.cells[0][0], 'dna'), expectedDna) || !equal(bytes(value.cells[0][1], 'agent'), agent)) fail();
      return value;
    },
    async getConnectionStatus() { return status('connection_status', ['authenticated', 'wsHealthy', 'httpHealthy']); },
    async getNetworkStatus() { return status('network_status', ['hasSession']); },
    async configureNetwork(value) {
      connected(); exact(value, ['linkerUrl']);
      if (origin(value.linkerUrl) !== expectedGateway) fail();
      await request('reconnect'); // native configuration remains authoritative
    },
    async callZome(value) {
      connected(); exact(value, ['zome_name', 'fn_name', 'payload']);
      if (value.zome_name !== 'game') fail();
      const p = value.payload;
      switch (value.fn_name) {
        case 'get_selected_browser_lobby': {
          if (p !== null) fail();
          const result = await request('selected_lobby');
          return result === null ? null : bytes(result, 'action');
        }
        case 'get_browser_game_state':
          return request('selected_lobby_state', { lobby: bytes(p, 'action') });
        case 'join_browser_lobby':
          exact(p, ['code', 'display_name']);
          if (typeof p.display_name !== 'string' || !p.display_name.trim() || p.display_name.length > 24) fail();
          return request('join_lobby_by_code', { code: code(p.code), display_name: p.display_name });
        case 'reopen_browser_lobby':
          return request('reopen_joined_lobby', { code: code(p) });
        default: throw new Error('Imposter guest operation not enabled');
      }
    },
  });
  return Object.freeze({ api, dispose });
}
