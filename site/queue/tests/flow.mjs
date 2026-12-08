// The whole life of jobs, through api/ops/ as the workflows and maintainers drive it. It writes:
// run it against a feature's preview only, with that feature's QUEUE_KEY:
//
//   QUEUE_KEY=... node tests/flow.mjs https://www.genhttp.dev/features/<feature>/
//
// It expects nothing on the bench host and nothing waiting when it starts, which a fresh feature
// has. Exits 0 when everything passed.

const base = new URL(process.argv[2] || 'http://invalid/');
const key = process.env.QUEUE_KEY;
if (!key || !base.pathname.includes('/features/')) {
  console.error('usage: QUEUE_KEY=... node tests/flow.mjs <a feature preview url>');
  process.exit(2);
}

const failures = [];
const check = (ok, what) => { if (!ok) failures.push(what); console.log(`${ok ? 'ok  ' : 'FAIL'} ${what}`); };

async function call(method, path, body) {
  const r = await fetch(new URL(path, base), {
    method,
    headers: { 'X-Queue-Key': key, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body),
    signal: AbortSignal.timeout(15000)
  });
  const text = await r.text();
  return { status: r.status, json: text ? JSON.parse(text) : null };
}

const snapshot = async () => (await fetch(new URL('api/queue', base))).json();
const unit = (framework, type) => ({ framework, type, profiles: ['baseline', 'json-tls'], spec: false, resilience: false, cooldown: 120 });

// ids as the workflow makes them: letters and digits that cannot be mistaken for each other
const LETTERS = '23456789abcdefghjkmnpqrstuvwxyz';
const newId = () => Array.from({ length: 8 }, () => LETTERS[Math.floor(Math.random() * LETTERS.length)]).join('');

async function queue(pr, requester, framework, type, extra = {}) {
  const id = extra.id || newId();
  const r = await call('POST', 'api/ops/jobs', {
    id, pr, prTitle: `Test <b>${pr}</b>`, prAuthor: requester, requester, command: 'benchmark', framework,
    profile: 'baseline,json-tls', save: false, compare: '', specOnly: false, resilienceOnly: false,
    sha: 'a'.repeat(40), units: [unit(framework, type)], signature: 'b'.repeat(64),
    commentUrl: `https://github.com/http-arena/HttpArena/pull/${pr}#issuecomment-1`,
    requestUrl: 'https://github.com/http-arena/HttpArena/actions/runs/1', ...extra
  });
  return { id, ...r };
}

const order = async () => (await snapshot()).queue.map((j) => j.id);

const start = await snapshot();
check(start.active.length === 0 && start.queue.length === 0, 'the preview starts with an empty queue');
check(start.rules.whitelist.join() === 'MDA2AV', 'MDA2AV is on the whitelist by default');
await call('POST', 'api/ops/runner', { paused: false });

// queued at once, flagship first
const a = await queue(9001, 'alice', 'exp-fw', 'experimental');
check(a.status === 200 && a.json.position === 1, 'a request is queued at once, with its position');
const b = await queue(9002, 'bob', 'flag-fw', 'flagship');
check(b.json.position === 1, 'a flagship request asked later goes ahead');
let s = await snapshot();
check(s.queue.map((j) => j.id).join() === [b.id, a.id].join(), 'the queue is flagship first');
check(s.queue[0].prTitle === 'Test <b>9002</b>', 'the title is kept as text');
check((await queue(9009, 'alice', 'exp-fw', 'experimental', { id: a.id })).status === 409, 'an id is taken once');

// the same run asked for again replaces the older
const a2 = await queue(9001, 'alice', 'exp-fw', 'experimental');
s = await snapshot();
check(s.recent.some((j) => j.id === a.id && j.state === 'superseded') && s.queue.some((j) => j.id === a2.id), 'a newer request for the same run replaces the older');

// claim, run
let r = await call('POST', 'api/ops/claim');
check(r.json.reason === 'claimed' && r.json.job.id === b.id && r.json.job.signature === 'b'.repeat(64), 'claim hands out the first job with its signature');
check((await call('POST', 'api/ops/claim')).json.reason === 'busy', 'nothing else is claimed while one is dispatched');
await call('POST', `api/ops/jobs/${b.id}/dispatched`, { runId: 42, runUrl: 'https://github.com/http-arena/HttpArena/actions/runs/42' });
const started = new Date(Date.now() - 60 * 60e3).toISOString();
await call('POST', `api/ops/jobs/${b.id}/start`, { startedAt: started });
s = await snapshot();
check(s.runner.state === 'running' && s.active[0].id === b.id, 'the started job is running');
check(s.active[0].estimateSeconds > 120, 'the estimate counts the cool-downs');

// a maintainer cancels the run on the bench host: queue.yml cancels it on GitHub
await call('POST', `api/ops/jobs/${b.id}/cancel`, { note: '' });
r = await call('GET', 'api/ops/current');
check(r.json.active[0].cancelRequested === true, 'cancelling a running job asks queue.yml to cancel its run');
await call('POST', `api/ops/jobs/${b.id}/finish`, { conclusion: 'cancelled', startedAt: started, finishedAt: new Date().toISOString(), timings: [] });
s = await snapshot();
check(s.recent.some((j) => j.id === b.id && j.state === 'cancelled' && /maintainer/.test(j.note)), 'it ends cancelled, by a maintainer');
check(s.usage.some((u) => u.login === 'bob' && u.hours > 0.9), 'bob is charged for the hour his benchmark ran');

// fair share: bob's next benchmark waits; a compliance request never does, nor a whitelisted user
const b2 = await queue(9003, 'bob', 'flag-fw', 'flagship');
const bs = await queue(9004, 'bob', 'flag-fw', 'flagship', { command: 'spec', specOnly: true, profile: '' });
const m = await queue(9005, 'MDA2AV', 'flag-fw', 'flagship');
s = await snapshot();
const job = (id) => s.queue.find((j) => j.id === id);
check(job(b2.id).penaltyHours > 0.5 && !job(b2.id).unlimited, 'bob\'s next benchmark carries his fair share');
check(job(bs.id).penaltyHours === 0 && job(bs.id).unlimited, 'a compliance request has no limit');
check(job(m.id).penaltyHours === 0 && job(m.id).unlimited, 'a whitelisted user has no limit');

// the whitelist is the maintainers' to change
r = await call('PUT', 'api/ops/whitelist', { logins: ['MDA2AV', '@bob'] });
check(r.json.logins.join() === 'bob,MDA2AV', 'the whitelist is saved');
s = await snapshot();
check(job(b2.id).penaltyHours === 0 && s.rules.whitelist.includes('bob'), 'a whitelisted bob waits no more');
await call('PUT', 'api/ops/whitelist', { logins: ['MDA2AV'] });
check((await call('PUT', 'api/ops/whitelist', { logins: ['not a login'] })).status === 400, 'the whitelist takes GitHub user names only');

// waive: the wait goes, and comes back
await call('POST', `api/ops/jobs/${b2.id}/waive`, { on: true });
s = await snapshot();
check(job(b2.id).waived && job(b2.id).penaltyHours === 0, 'a waived job has no fair-share wait');
await call('POST', `api/ops/jobs/${b2.id}/waive`, { on: false });
s = await snapshot();
check(job(b2.id).penaltyHours > 0.5, 'restored, it waits again');

// move up and down, one place at a time
const before = await order();
const last = before[before.length - 1];
await call('POST', `api/ops/jobs/${last}/move`, { direction: 'up' });
let after = await order();
check(after.indexOf(last) === before.length - 2, 'a job moved up goes one place up');
await call('POST', `api/ops/jobs/${last}/move`, { direction: 'down' });
after = await order();
check(after.indexOf(last) === before.length - 1, 'and back down again');
const first = after[0];
await call('POST', `api/ops/jobs/${first}/move`, { direction: 'up' });
check((await order())[0] === first, 'the first job stays first');

// pin to the front, unpin
await call('POST', `api/ops/jobs/${last}/pin`, { on: true });
s = await snapshot();
check(s.queue[0].id === last && s.queue[0].bumped, 'a pinned job goes first');
check((await call('POST', `api/ops/jobs/${last}/move`, { direction: 'down' })).status === 409, 'a pinned job does not move');
await call('POST', `api/ops/jobs/${last}/pin`, { on: false });
check((await order()).indexOf(last) === before.length - 1, 'unpinned, it goes back to its place');

// pause holds the queue
await call('POST', 'api/ops/runner', { paused: true });
check((await call('POST', 'api/ops/claim')).json.reason === 'paused', 'a paused bench host gets nothing');
await call('POST', 'api/ops/runner', { paused: false });

// requeue: the run never got going
r = await call('POST', 'api/ops/claim');
await call('POST', `api/ops/jobs/${r.json.job.id}/requeue`, { note: 'dispatch failed' });
s = await snapshot();
check(s.queue.some((j) => j.id === r.json.job.id) && s.active.length === 0, 'a requeued job is back in line');

// cancel what is left
for (const j of s.queue) await call('POST', `api/ops/jobs/${j.id}/cancel`, { note: 'test over' });
s = await snapshot();
check(s.queue.length === 0, 'cancelled jobs leave the queue');

r = await call('POST', 'api/ops/jobs', { id: 'zzzzzz', pr: 1, requester: 'x y', command: 'benchmark', framework: 'a;b' });
check(r.status === 400, 'a request with bad names is refused');

if (failures.length) {
  console.log(`\n${failures.length} failed`);
  process.exit(1);
}
console.log('\nall passed');
