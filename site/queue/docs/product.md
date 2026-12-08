# HttpArena benchmark queue

The live queue of HttpArena's benchmark runs: what is on the bench host now, what runs next, and
when each pull request's run is estimated to start. It also decides that order.

## Who it is for

- **Contributors** who asked for a run on their pull request (a benchmark, the compliance suites or
  the resilience suite) and want to know when it will happen, instead of watching GitHub's Actions tab.
- **Maintainers**, who keep the queue fair: they see the backlog and who uses the bench host, and
  with the queue key they reorder, pin, waive or cancel runs.

## What it does

- **Queues every run the moment it is asked for.** A comment on a pull request puts the run in
  the queue straight away, with no approval; the pull request gets a comment saying where it
  landed and when it should start. The bench host runs one job at a time, and the next one starts
  by itself when the last one ends.
- **Orders the queue fairly.** A run is placed by when it was asked for, moved earlier when every
  entry in it is a flagship or emerging framework. For benchmark requests, the more of the bench
  host somebody's benchmarks used lately, the later their next one is placed (hours halve every
  two days; a week back at most), and their own benchmarks already waiting count too.
  Compliance and resilience requests have no such limit, and neither do the users on the
  whitelist (MDA2AV to start with). A newer request for the same run replaces the older one.
- **Lets maintainers steer it.** With the queue key, the page shows controls on every run: move it
  up or down, pin it to the front ("Run next"), take away its fair-share wait ("No wait"), or
  cancel it - a run already on the bench host is cancelled on GitHub within minutes. The
  whitelist is edited there too.
- **Estimates when each run starts and ends,** from what each test took for that entry the last
  times it ran, learned from the runs' logs, plus the CPU cool-downs benchmark.sh takes between
  tests and runs. The estimates sharpen as runs finish.
- **Shows it live:** the run on the bench host with a countdown, the queue with start times and
  why each run sits where it does, who used the bench host lately, and what finished in the last
  week with how close its estimate was.
- **Finds your run:** search by pull request number, GitHub user or entry name, or link straight to
  `#pr-1844`, `#u-login` or `#job-<id>`.
- **Holds while maintainers use the bench host by hand** (GitHub's `RUNNER_LOCAL` variable):
  requests still queue, and the page says it is paused.

## What it does not do

- It never decides *what* runs. Every job is signed on GitHub when it is queued, with a key this
  lambda never has, and only signed jobs start; see decisions.md.
- It does not run anything or call GitHub. HttpArena's workflows report to it and ask it what is next.
- No accounts: one key opens the maintainer controls. Everything shown is public on GitHub already.
- Runs started by hand outside the queue (the manual Benchmark workflow) are not shown, though they
  occupy the bench host.
