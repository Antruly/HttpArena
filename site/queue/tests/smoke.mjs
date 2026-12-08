// Read-only checks against any address of the queue: node tests/smoke.mjs <url>
// Node 18+, nothing else. Exits 0 when everything passed, 1 naming what failed.

const base = new URL(process.argv[2] || 'https://http-arena-queue.genhttp.run/');
const failures = [];
const check = (ok, what) => { if (!ok) failures.push(what); console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`); };
const at = (path) => new URL(path, base);
const timed = (ms) => AbortSignal.timeout(ms);

const page = await fetch(at('./'), { signal: timed(10000) });
const html = await page.text();
check(page.status === 200 && html.includes('<title>Benchmark queue – HttpArena</title>'), 'the page is served');

for (const [path, type] of [['app.js', 'javascript'], ['app.css', 'css'], ['og.png', 'image/png'], ['icon.svg', 'svg'], ['fonts/dseg7.woff2', 'font']]) {
  const r = await fetch(at(path), { signal: timed(10000) });
  await r.arrayBuffer();
  check(r.status === 200 && (r.headers.get('content-type') || '').includes(type), `${path} is served as ${type}`);
}

const q = await fetch(at('api/queue'), { signal: timed(10000) });
const snap = q.status === 200 ? await q.json() : null;
check(snap && ['running', 'starting', 'idle', 'paused'].includes(snap.runner.state), 'api/queue has the runner state');
check(snap && ['active', 'queue', 'recent', 'usage'].every((k) => Array.isArray(snap[k])), 'api/queue has every list');
check(snap && snap.rules.creditHours > 0 && snap.rules.creditTypes.includes('flagship') && Array.isArray(snap.rules.whitelist), 'api/queue says its rules and its whitelist');
check(snap && snap.queue.every((j, i) => j.position === i + 1 && j.etaStart), 'every queued job has its position and ETA');

for (const [key, status] of [[null, 401], ['not-the-key', 403]]) {
  const r = await fetch(at('api/ops/current'), { headers: key ? { 'X-Queue-Key': key } : {}, signal: timed(10000) });
  await r.arrayBuffer();
  check(r.status === status, `api/ops/ answers ${status} ${key ? 'with a wrong key' : 'without a key'}`);
}

// the stream: its first message is the snapshot
try {
  const controller = new AbortController();
  const timer = setTimeout(() => controller.abort(), 10000);
  const r = await fetch(at('events'), { signal: controller.signal });
  check(r.status === 200 && (r.headers.get('content-type') || '').includes('text/event-stream'), 'events is a stream');
  const reader = r.body.getReader();
  let text = '';
  while (!text.includes('\n\n')) {
    const { value, done } = await reader.read();
    if (done) break;
    text += new TextDecoder().decode(value);
  }
  clearTimeout(timer);
  controller.abort();
  const data = text.split('\n').filter((l) => l.startsWith('data:')).map((l) => l.slice(5).trim()).join('');
  check(JSON.parse(data).runner !== undefined, 'the first event is the snapshot');
} catch (e) {
  check(false, `the stream: ${e.message}`);
}

if (failures.length) {
  console.log(`\n${failures.length} failed`);
  process.exit(1);
}
console.log('\nall passed');
