// The queue, live: the server sends the whole snapshot on `events` when the page opens, whenever
// a job moves and once a minute; this draws it. Between snapshots the clock runs here - the
// countdown every second, the "in 2 h" texts every half minute - against the server's time.
//
// With the queue key (the key button) maintainers get controls on every run: move it up or down,
// pin it to the front, take away its fair-share wait, cancel it; and the whitelist of users with
// no limit. The key stays in this tab (sessionStorage) unless "remember" puts it in localStorage,
// and goes nowhere but this queue's own api/ops/.

const REPO = 'https://github.com/http-arena/HttpArena';
const $ = (id) => document.getElementById(id);

let snap = null;
let skew = 0;           // server clock minus this one, in ms
let query = '';
let key = null;         // the queue key, once it opened api/ops/
let armed = null;       // { id, until }: a cancel clicked once, waiting for the second click

const now = () => Date.now() + skew;

// ── formatting ────────────────────────────────────────────────────────────────

const esc = (s) => String(s ?? '').replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' }[c]));

const time = (iso) => (iso ? new Date(iso).getTime() : NaN);

function dur(seconds, short = false) {
  seconds = Math.max(0, Math.round(seconds));
  if (seconds < 60) return short ? '<1m' : 'under a minute';
  const m = Math.round(seconds / 60);
  if (m < 60) return short ? `${m}m` : `${m} min`;
  const h = Math.floor(m / 60), r = m % 60;
  if (short) return r ? `${h}h ${r}m` : `${h}h`;
  return r ? `${h} h ${r} min` : `${h} h`;
}

function rel(ms) {
  const d = ms - now();
  if (Math.abs(d) < 45e3) return d >= 0 ? 'any moment' : 'just now';
  return d > 0 ? `in ${dur(d / 1e3)}` : `${dur(-d / 1e3)} ago`;
}

const clockFmt = new Intl.DateTimeFormat(undefined, { hour: '2-digit', minute: '2-digit' });
const dayFmt = new Intl.DateTimeFormat(undefined, { weekday: 'short' });
const fullFmt = new Intl.DateTimeFormat(undefined, { dateStyle: 'medium', timeStyle: 'short' });

function clock(ms) {
  const d = new Date(ms), today = new Date(now());
  const same = d.toDateString() === today.toDateString();
  return same ? clockFmt.format(d) : `${dayFmt.format(d)} ${clockFmt.format(d)}`;
}

function lcdTime(seconds) {
  seconds = Math.max(0, Math.round(seconds));
  const h = Math.floor(seconds / 3600), m = Math.floor((seconds % 3600) / 60), s = seconds % 60;
  const p = (n) => String(n).padStart(2, '0');
  return h ? `${h}:${p(m)}:${p(s)}` : `${p(m)}:${p(s)}`;
}

const hours = (h) => (Math.abs(h) >= 10 ? Math.round(h) : Math.round(h * 10) / 10) + ' h';

const safeUrl = (u) => (typeof u === 'string' && u.startsWith('https://github.com/') ? u : '');

// ── pieces ────────────────────────────────────────────────────────────────────

const who = (login) => login
  ? `<a class="who" href="https://github.com/${esc(login)}" title="${esc(login)} on GitHub"><img src="https://github.com/${esc(login)}.png?size=64" alt="" loading="lazy" width="20" height="20">${esc(login)}</a>`
  : '';

const prLink = (j) => `<a href="${REPO}/pull/${j.pr}"><span class="pr">#${j.pr}</span>${esc(j.prTitle || 'Pull request')}</a>`;

function entries(j, max = 6) {
  if (j.framework === 'all' && !j.entries.length) return '<span class="chip">every subscribed entry</span>';
  const list = j.entries.slice(0, max).map((e) =>
    `<span class="chip t-${esc(e.type || 'none')}" title="${esc(e.type || 'type unknown')}"><i class="led"></i>${esc(e.name)}</span>`).join('');
  const more = j.entries.length > max ? `<span class="more">+${j.entries.length - max} more</span>` : '';
  return list + more;
}

function what(j) {
  if (j.specOnly) return 'compliance suites';
  if (j.resilienceOnly) return 'resilience suite';
  const tests = j.profile ? j.profile.split(',').join(', ') : 'every test';
  const n = j.tests ? ` · ${j.tests} test${j.tests === 1 ? '' : 's'}` : '';
  return tests + n;
}

function flags(j) {
  // every run saves its results now, so --save says nothing and is not shown
  const out = [`<span class="chip c-flag">${esc(j.command)}</span>`];
  if (j.compare) out.push(`<span class="chip c-flag">compare ${esc(j.compare)}</span>`);
  return out.join('');
}

function badges(j) {
  const out = [];
  if (j.bumped) out.push('<span class="chip c-bump">pinned to the front</span>');
  if (j.offsetHours < 0) out.push('<span class="chip c-bump">moved up</span>');
  if (j.offsetHours > 0) out.push('<span class="chip c-bump">moved down</span>');
  if (j.creditHours > 0) out.push(`<span class="chip c-tier" title="Every entry is flagship or emerging">priority +${hours(j.creditHours)}</span>`);
  if (j.penaltyHours > 0.05) out.push(`<span class="chip c-share" title="Recent benchmark runs of ${esc(j.requester)}">fair share −${hours(j.penaltyHours)}</span>`);
  if (j.waived) out.push('<span class="chip c-maint" title="A maintainer took away its fair-share wait">no wait</span>');
  else if (j.unlimited) out.push(`<span class="chip c-maint" title="${j.specOnly || j.resilienceOnly ? 'Compliance and resilience runs have no limit' : 'On the whitelist'}">no limit</span>`);
  return out.join('');
}

function why(j) {
  if (j.bumped) return 'A maintainer pinned this run to the front of the queue.';
  const asked = time(j.requestedAt);
  const parts = [`Asked for ${clock(asked)} (${rel(asked)}).`];
  if (j.creditHours > 0) parts.push(`Every entry it runs is flagship or emerging, so it is placed as if asked for ${hours(j.creditHours)} earlier.`);
  if (j.specOnly || j.resilienceOnly) parts.push('Compliance and resilience runs have no fair-share limit.');
  else if (j.unlimited) parts.push(`${esc(j.requester)} is on the whitelist, so nothing is added for fair share.`);
  else if (j.waived) parts.push('A maintainer took away its fair-share wait.');
  else if (j.penaltyHours > 0.05) {
    const bits = [];
    if (j.usageHours > 0.05) bits.push(`${hours(j.usageHours)} of the bench host ${esc(j.requester)}'s benchmarks used lately, as it counts now`);
    if (j.aheadHours > 0.05) bits.push(`${hours(j.aheadHours)} of their own benchmarks ahead of it in this queue`);
    parts.push(`It is placed ${hours(j.penaltyHours)} later for ${bits.join(' and ')}.`);
  } else parts.push(`${esc(j.requester)}'s benchmarks have not used the bench host lately, so nothing is added.`);
  if (j.offsetHours) parts.push(`A maintainer moved it ${j.offsetHours < 0 ? 'up' : 'down'}${Math.abs(j.offsetHours) >= 0.05 ? ` by ${hours(Math.abs(j.offsetHours))}` : ''}.`);
  if (j.key) parts.push(`Its place is therefore ${clock(time(j.key))}; the runs above it are placed earlier.`);
  if (!j.estimated) parts.push('The estimate is a rough guess: its entries could not be resolved.');
  return parts.join(' ');
}

function matches(j) {
  if (!query) return true;
  const q = query.replace(/^#/, '').replace(/^@/, '').toLowerCase();
  if (/^\d+$/.test(q)) return String(j.pr) === q;
  return [j.requester, j.prAuthor, j.prTitle, j.id, ...j.entries.map((e) => e.name)]
    .some((s) => (s || '').toLowerCase().includes(q));
}

// ── maintainer controls ───────────────────────────────────────────────────────

const isArmed = (id) => armed !== null && armed.id === id && Date.now() < armed.until;

const cancelButton = (id, label, title) => isArmed(id)
  ? button(id, 'cancel', 'Sure? Click again', title, ' danger armed')
  : button(id, 'cancel', label, title, ' danger');

const button = (id, act, label, title, extra = '') =>
  `<button class="ctl-btn${extra}" type="button" data-id="${esc(id)}" data-act="${act}" title="${esc(title)}">${label}</button>`;

function controls(j, first, last) {
  if (!key) return '';
  const out = [];
  if (!j.bumped) {
    out.push(button(j.id, 'up', '▲', 'Move up one place', first || snap.queue[j.position - 2]?.bumped ? ' off' : ''));
    out.push(button(j.id, 'down', '▼', 'Move down one place', last ? ' off' : ''));
  }
  out.push(button(j.id, 'pin', j.bumped ? 'Unpin' : 'Run next', j.bumped ? 'Back to its own place' : 'Pin it to the front of the queue'));
  if (!j.unlimited) out.push(button(j.id, 'waive', j.waived ? 'Restore wait' : 'No wait', j.waived ? 'Put its fair-share wait back' : 'Take away its fair-share wait'));
  out.push(cancelButton(j.id, 'Cancel', 'Take it off the queue'));
  return `<div class="ctl">${out.join('')}</div>`;
}

async function ops(method, path, body) {
  const response = await fetch(`api/ops/${path}`, {
    method,
    headers: { 'X-Queue-Key': key, 'Content-Type': 'application/json' },
    body: body === undefined ? undefined : JSON.stringify(body)
  });
  if (response.status === 401 || response.status === 403) {
    lock('That key no longer opens the queue.');
    throw new Error('locked');
  }
  const text = await response.text();
  if (!response.ok) {
    let message = text;
    try { message = JSON.parse(text).message || text; } catch { /* plain text */ }
    throw new Error(message || `HTTP ${response.status}`);
  }
  return text ? JSON.parse(text) : null;
}

function toast(message) {
  const t = $('toast');
  t.textContent = message;
  t.hidden = false;
  clearTimeout(toast.timer);
  toast.timer = setTimeout(() => { t.hidden = true; }, 5000);
}

document.addEventListener('click', async (event) => {
  const b = event.target.closest('[data-act]');
  if (!b || !key || b.classList.contains('off')) return;
  const id = b.dataset.id;
  const job = [...snap.queue, ...snap.active].find((j) => j.id === id);
  if (!job) return;

  // cancelling takes a second click within a few seconds, so a stray one does no harm; the
  // armed state lives here, not in the button, since a redraw replaces the button
  if (b.dataset.act === 'cancel' && !isArmed(id)) {
    armed = { id, until: Date.now() + 5000 };
    draw();
    setTimeout(() => { if (armed && armed.id === id) { armed = null; draw(); } }, 5000);
    return;
  }
  armed = null;

  b.disabled = true;
  try {
    switch (b.dataset.act) {
      case 'up': case 'down': await ops('POST', `jobs/${id}/move`, { direction: b.dataset.act }); break;
      case 'pin': await ops('POST', `jobs/${id}/pin`, { on: !job.bumped }); break;
      case 'waive': await ops('POST', `jobs/${id}/waive`, { on: !job.waived }); break;
      case 'cancel': await ops('POST', `jobs/${id}/cancel`, { note: 'Cancelled by a maintainer.' }); break;
    }
    // the new order arrives on the stream, like everybody else's
  } catch (e) {
    if (e.message !== 'locked') toast(e.message);
  } finally {
    b.disabled = false;
  }
});

function lock(message = '') {
  key = null;
  try { sessionStorage.removeItem('queue-key'); localStorage.removeItem('queue-key'); } catch { /* private mode */ }
  $('unlock').hidden = false;
  $('unlocked').hidden = true;
  $('unlock-msg').textContent = message;
  $('key').classList.remove('on');
  draw();
}

async function unlock(candidate, remember) {
  const r = await fetch('api/ops/whitelist', { headers: { 'X-Queue-Key': candidate } });
  if (!r.ok) return false;
  key = candidate;
  try { (remember ? localStorage : sessionStorage).setItem('queue-key', candidate); } catch { /* private mode */ }
  $('wl-input').value = ((await r.json()).logins || []).join(', ');
  $('unlock').hidden = true;
  $('unlocked').hidden = false;
  $('unlock-msg').textContent = '';
  $('key').classList.add('on');
  draw();
  return true;
}

$('key').addEventListener('click', () => {
  const panel = $('admin');
  panel.hidden = !panel.hidden;
  $('key').setAttribute('aria-expanded', String(!panel.hidden));
  if (!panel.hidden && !key) $('key-input').focus();
});

$('unlock').addEventListener('submit', async (event) => {
  event.preventDefault();
  const ok = await unlock($('key-input').value.trim(), $('key-remember').checked);
  $('key-input').value = '';
  if (!ok) $('unlock-msg').textContent = 'That key does not open the queue.';
});

$('lock').addEventListener('click', () => lock());

$('wl').addEventListener('submit', async (event) => {
  event.preventDefault();
  const logins = $('wl-input').value.split(/[\s,]+/).map((s) => s.replace(/^@/, '')).filter(Boolean);
  try {
    const saved = await ops('PUT', 'whitelist', { logins });
    $('wl-input').value = saved.logins.join(', ');
    $('wl-msg').textContent = 'Saved.';
  } catch (e) {
    if (e.message !== 'locked') $('wl-msg').textContent = e.message;
  }
  setTimeout(() => { $('wl-msg').textContent = ''; }, 4000);
});

// ── drawing ───────────────────────────────────────────────────────────────────

function drawStatus() {
  const r = snap.runner;
  $('runner-led').className = 'led ' + ({ running: 'g blink', starting: 'b blink', idle: 'g', paused: 'a' }[r.state] || '');
  $('runner-state').textContent = { running: 'Running', starting: 'Starting', idle: 'Idle', paused: 'Paused' }[r.state] || r.state;
  $('runner-sub').textContent = r.state === 'paused' ? 'maintainers are using it'
    : r.lastSeen ? `checked ${rel(time(r.lastSeen))}` : 'not checked in yet';

  const t = snap.totals;
  $('lcd-queued').textContent = String(t.queued);
  $('queued-sub').textContent = t.queued ? `≈ ${dur(t.queuedSeconds)} of runs` : 'nothing waiting';
  $('lcd-busy').textContent = String(Math.min(100, Math.round((t.busySecondsDay / 86400) * 100)));
  $('busy-sub').textContent = `${t.finishedDay} run${t.finishedDay === 1 ? '' : 's'} finished`;
}

function drawNow() {
  const body = $('now-body');
  $('now').classList.toggle('paused', snap.runner.paused);
  const a = snap.active[0];

  if (!a) {
    body.innerHTML = snap.runner.paused
      ? '<p class="empty"><b>Paused.</b> Maintainers are running benchmarks on the bench host by hand, so the queue holds until they are done. The times below assume it resumes now.</p>'
      : snap.queue.length
        ? '<p class="empty"><b>Free.</b> The next run is being started.</p>'
        : '<p class="empty"><b>Free.</b> Nothing is waiting: a run starts within minutes of being asked for.</p>';
    return;
  }

  const started = a.state === 'running' && a.startedAt;
  const run = safeUrl(a.runUrl);
  const cancel = !key ? ''
    : a.cancelRequested ? '<span class="chip c-share">cancelling: the run stops within minutes</span>'
    : cancelButton(a.id, 'Cancel run', 'Cancel its run on GitHub');
  body.innerHTML = `
    <div class="run">
      ${who(a.requester)}
      <div class="title">${prLink(a)}</div>
      <div class="side" id="now-side"></div>
      <div class="meta">${entries(a, 10)}</div>
      <div class="meta wide">${flags(a)}<span>${esc(what(a))}</span>${a.sha ? `<span>commit <code>${esc(a.sha)}</code></span>` : ''}</div>
      <div class="progress${started ? '' : ' wait'}" id="now-bar"><i></i></div>
      <div class="line" id="now-line"></div>
      <div class="line">${run ? `<a href="${esc(run)}">Run log on GitHub</a>` : ''}${safeUrl(a.commentUrl) ? `<a href="${esc(a.commentUrl)}">The request</a>` : ''}${cancel ? `<span class="ctl">${cancel}</span>` : ''}</div>
    </div>`;
  tickNow();
}

/** The countdown, the bar and the line under it: every second. */
function tickNow() {
  const a = snap && snap.active[0];
  const lcd = $('lcd-left');
  if (!a) {
    lcd.textContent = '--:--';
    $('left-sub').textContent = snap && snap.runner.paused ? 'paused' : 'nothing running';
    return;
  }
  const end = time(a.etaEnd), left = (end - now()) / 1e3;
  const started = a.state === 'running' && a.startedAt ? time(a.startedAt) : null;

  if (!started) {
    lcd.textContent = lcdTime(a.estimateSeconds);
    $('left-sub').textContent = 'waiting for the runner';
    const line = $('now-line');
    if (line) line.innerHTML = `<span>Handed to GitHub ${rel(time(a.dispatchedAt))}, waiting for the runner to pick it up</span><span>takes ≈ ${dur(a.estimateSeconds)}</span>`;
    return;
  }

  const elapsed = (now() - started) / 1e3;
  const over = elapsed > a.estimateSeconds;
  lcd.textContent = over ? lcdTime(0) : lcdTime(left);
  $('left-sub').textContent = over ? `over by ${dur(elapsed - a.estimateSeconds)}` : `ends ≈ ${clock(end)}`;

  const bar = $('now-bar'), line = $('now-line'), side = $('now-side');
  if (bar) {
    bar.classList.toggle('over', over);
    bar.firstElementChild.style.width = `${Math.min(100, (elapsed / Math.max(1, a.estimateSeconds)) * 100)}%`;
  }
  if (line) {
    line.innerHTML = `<span>started ${clock(started)}</span><span>${dur(elapsed)} of ≈ ${dur(a.estimateSeconds)}</span>` +
      (over ? `<span class="off">over its estimate by ${dur(elapsed - a.estimateSeconds)}</span>` : `<span>ends ≈ ${clock(end)}</span>`);
  }
  if (side) side.innerHTML = `asked for ${rel(time(a.requestedAt))}`;
}

function drawQueue() {
  const list = $('queue');
  const shown = snap.queue.filter(matches);
  $('next-sum').textContent = snap.queue.length
    ? `${snap.queue.length} run${snap.queue.length === 1 ? '' : 's'} · ≈ ${dur(snap.totals.queuedSeconds)}${snap.runner.paused ? ' · times assume the pause ends now' : ''}`
    : '';

  if (!snap.queue.length) {
    list.innerHTML = '<li class="empty">The queue is empty.</li>';
    return;
  }
  if (!shown.length) {
    list.innerHTML = '<li class="empty">No queued run matches.</li>';
    return;
  }

  // a redraw keeps the explanations somebody opened open
  const open = new Set([...list.querySelectorAll('details[open]')].map((d) => d.closest('li').id));

  list.innerHTML = shown.map((j) => {
    const start = time(j.etaStart);
    return `
    <li class="job${query ? ' hit' : ''}" id="job-${esc(j.id)}">
      <div class="slot" title="Position in the queue"><b>${j.position}</b></div>
      <div class="eta" title="Estimated start: ${esc(fullFmt.format(new Date(start)))}"><b>${clock(start)}</b><span>${rel(start)}</span></div>
      <div class="main">
        <div class="title">${prLink(j)}</div>
        <div class="meta">${who(j.requester)}${entries(j)}</div>
        <div class="meta">${flags(j)}<span>${esc(what(j))}</span></div>
      </div>
      <div class="right"><span class="dur" title="Estimated length">≈ ${dur(j.estimateSeconds)}</span>${badges(j)}</div>
      <details class="why"${open.has(`job-${j.id}`) ? ' open' : ''}><summary>Why here?</summary><p>${why(j)}</p></details>
      ${controls(j, j.position === 1, j.position === snap.queue.length)}
    </li>`;
  }).join('');
}

function drawShare() {
  const list = $('share-list');
  const rows = snap.usage;
  if (!rows.length) {
    list.innerHTML = '<li class="empty">No benchmark has used the bench host in the last 7 days.</li>';
    return;
  }
  const top = Math.max(...rows.map((u) => u.decayedHours), 0.1);
  list.innerHTML = rows.map((u) => `
    <li title="${u.runs} benchmark${u.runs === 1 ? '' : 's'}, ${hours(u.hours)} in 7 days; counts ${hours(u.decayedHours)} now">
      ${who(u.login)}
      <span class="bar"><i style="width:${Math.max(2, (u.decayedHours / top) * 100)}%"></i></span>
      <span class="h">${hours(u.decayedHours)}</span>
    </li>`).join('');
}

function drawRules() {
  const r = snap.rules;
  document.querySelectorAll('[data-rule="credit"]').forEach((e) => { e.textContent = `${r.creditHours} hours`; });
  document.querySelectorAll('[data-rule="penalty"]').forEach((e) => { e.textContent = r.penaltyPerHour === 1 ? '1 hour' : `${r.penaltyPerHour} hours`; });
  document.querySelectorAll('[data-rule="half"]').forEach((e) => { e.textContent = r.halfLifeHours % 24 === 0 ? `${r.halfLifeHours / 24} days` : `${r.halfLifeHours} hours`; });
  document.querySelectorAll('[data-rule="whitelist"]').forEach((e) => {
    e.innerHTML = r.whitelist.length ? r.whitelist.map((l) => `<b>${esc(l)}</b>`).join(', ') : 'nobody else';
  });
}

const RESULT = {
  done: ['g', 'Done'], failed: ['r', 'Failed'], cancelled: ['', 'Cancelled'],
  rejected: ['r', 'Refused'], superseded: ['', 'Replaced']
};

function drawRecent() {
  const body = $('recent-body');
  const shown = snap.recent.filter(matches);
  $('recent-sum').textContent = 'last 7 days';
  if (!shown.length) {
    body.innerHTML = `<tr><td colspan="7" class="empty">${snap.recent.length ? 'Nothing recent matches.' : 'Nothing finished in the last 7 days.'}</td></tr>`;
    return;
  }
  body.innerHTML = shown.map((j) => {
    const [led, label] = RESULT[j.state] || ['', j.state];
    const took = j.startedAt && j.finishedAt ? (time(j.finishedAt) - time(j.startedAt)) / 1e3 : null;
    const off = took != null && j.estimateSeconds ? (took - j.estimateSeconds) / j.estimateSeconds : null;
    const run = safeUrl(j.runUrl), req = safeUrl(j.commentUrl);
    return `
    <tr id="job-${esc(j.id)}">
      <td><span class="res"><i class="led ${led}"></i>${label}</span>${j.note ? `<span class="sub">${esc(j.note)}</span>` : ''}</td>
      <td>${prLink(j)}<span class="sub">${j.entries.slice(0, 4).map((e) => esc(e.name)).join(', ')}${j.entries.length > 4 ? ` +${j.entries.length - 4}` : ''} · ${esc(what(j))}</span></td>
      <td>${who(j.requester)}</td>
      <td class="n">${took != null ? dur(took, true) : '—'}</td>
      <td class="n">${off != null ? `<span class="${Math.abs(off) <= 0.15 ? 'on-est' : 'off'}" title="Estimated ${dur(j.estimateSeconds)}">${off >= 0 ? '+' : '−'}${Math.round(Math.abs(off) * 100)}%</span>` : '—'}</td>
      <td title="${esc(fullFmt.format(new Date(time(j.finishedAt))))}">${clock(time(j.finishedAt))}</td>
      <td>${run ? `<a href="${esc(run)}">log</a>` : req ? `<a href="${esc(req)}">request</a>` : ''}</td>
    </tr>`;
  }).join('');
}

function draw() {
  if (!snap) return;
  drawStatus();
  drawNow();
  drawQueue();
  drawShare();
  drawRules();
  drawRecent();
  const hits = query ? [...snap.queue, ...snap.recent, ...snap.active].filter(matches).length : null;
  $('find-note').textContent = query ? `${hits} match${hits === 1 ? '' : 'es'}` : '';
}

// ── finding a run ─────────────────────────────────────────────────────────────

function fromHash() {
  const h = decodeURIComponent(location.hash.slice(1));
  const m = h.match(/^(?:pr-(\d+)|u-([A-Za-z0-9-]+)|job-([a-z0-9]+))$/);
  if (!m) return;
  query = m[1] ? m[1] : m[2] ? m[2] : m[3];
  $('find').value = m[1] ? `#${m[1]}` : m[2] ? `@${m[2]}` : m[3];
}

$('find').addEventListener('input', (e) => {
  query = e.target.value.trim();
  draw();
});

window.addEventListener('hashchange', () => { fromHash(); draw(); });
fromHash();

// ── theme ─────────────────────────────────────────────────────────────────────

$('theme').addEventListener('click', () => {
  const root = document.documentElement;
  const dark = root.dataset.theme ? root.dataset.theme === 'dark' : matchMedia('(prefers-color-scheme: dark)').matches;
  root.dataset.theme = dark ? 'light' : 'dark';
  try { localStorage.setItem('theme', root.dataset.theme); } catch { /* private mode */ }
});

// ── the stream ────────────────────────────────────────────────────────────────

const live = $('live');
const stream = new EventSource('events');

stream.addEventListener('message', (event) => {
  snap = JSON.parse(event.data);
  skew = time(snap.now) - Date.now();
  draw();
});

function status() {
  const on = stream.readyState === EventSource.OPEN;
  live.classList.toggle('on', on);
  live.lastElementChild.textContent = on ? 'Live' : 'Reconnecting';
}

stream.addEventListener('open', status);
stream.addEventListener('error', status);

setInterval(tickNow, 1000);
setInterval(draw, 30000);

// a key kept from before opens the controls again, if it still does
let kept = null;
try { kept = sessionStorage.getItem('queue-key') || localStorage.getItem('queue-key'); } catch { /* private mode */ }
if (kept) unlock(kept, localStorage.getItem('queue-key') === kept).then((ok) => { if (!ok) lock(); });
