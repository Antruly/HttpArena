# Tests

## What has to keep working

| Behaviour | Request | Expected |
|---|---|---|
| The page | `GET ./` | 200, HTML with the title "Benchmark queue – HttpArena" |
| The snapshot | `GET api/queue` | 200, `{ now, runner: { state, paused }, active, queue, recent, usage, rules: { whitelist, ... }, totals }` |
| The stream | `GET events` | 200, `text/event-stream`, first a message whose data is the snapshot |
| The key | any `api/ops/` route without `X-Queue-Key` / with a wrong one | 401 / 403 |
| Queue | `POST api/ops/jobs` with id, commit, units and signature | 200 with its position and ETA; it is in `queue` at once |
| Same run asked again | a second request for the same run | the older one is `superseded` |
| Order | a flagship request after an experimental one | the flagship one is placed first (4 h credit) |
| Fair share | a second benchmark by somebody who just ran one | a fair-share wait; none for `spec`/`resilience`, none for the whitelist |
| Whitelist | `PUT api/ops/whitelist { logins }` | saved, sorted; names only |
| Move, pin, waive | `POST .../move { direction }`, `.../pin { on }`, `.../waive { on }` | one place up or down; first; no wait |
| Cancel | `POST .../cancel` on a waiting job / one on the bench host | gone / `cancelRequested` until queue.yml cancels its run |
| Claim | `POST api/ops/claim` | the first job of the queue, with its signature; `busy` while one is dispatched or running; `paused` while paused; `empty` |
| Start, finish | `POST .../start`, `.../finish` with timings | running, then done/failed/cancelled; the timings change later estimates |
| Requeue | `POST .../requeue` on a dispatched job | back in `queue` |

## Against any address: read only

    node tests/smoke.mjs https://http-arena-queue.genhttp.run/

## The whole flow: against a preview only

It writes jobs, so never against the live lambda. Create a feature, set the feature's own
`QUEUE_KEY` secret, deploy the feature and run:

    QUEUE_KEY=<the feature's key> node tests/flow.mjs https://www.genhttp.dev/features/<feature>/

Node 18 or later, nothing else. It ends with 0 when everything passed.

The workflow side (`scripts/bench_queue.py` in the repository) has unit tests in
`scripts/tests/test_bench_queue.py`: the log parser, the signature, resolving entries and tests.

## Saving a version from the repository

From HttpArena's root, with the editor key:

    cd site/queue && zip -qr /tmp/queue.zip . -x 'tests/node_modules/*' && cd -
    curl -X POST --data-binary @/tmp/queue.zip -H 'Content-Type: application/zip' \
      "https://genhttp.dev/api/v1/lambdas/$EDITOR_KEY/versions/zip?deploy=true&change=..."
