-- The queue: every run asked for on a pull request, from the moment it is asked for until it
-- finished, was turned down or was replaced. Applied once, by Evolve; a change is a new file.

CREATE TABLE jobs
(
    id              TEXT             NOT NULL PRIMARY KEY,
    state           TEXT             NOT NULL,             -- pending queued dispatched running done failed cancelled rejected superseded
    pr              INTEGER          NOT NULL,
    pr_title        TEXT             NOT NULL DEFAULT '',
    pr_author       TEXT             NOT NULL DEFAULT '',
    requester       TEXT             NOT NULL DEFAULT '',  -- who commented
    association     TEXT             NOT NULL DEFAULT '',  -- their author_association on the comment
    command         TEXT             NOT NULL,             -- benchmark benchmark-multiple benchmark-test spec resilience
    framework       TEXT             NOT NULL DEFAULT '',  -- as benchmark-pr.yml takes it: names, or "all"
    profile         TEXT             NOT NULL DEFAULT '',  -- "" for every test
    save            INTEGER          NOT NULL DEFAULT 0,
    compare         TEXT             NOT NULL DEFAULT '',
    spec_only       INTEGER          NOT NULL DEFAULT 0,
    resilience_only INTEGER          NOT NULL DEFAULT 0,
    comment_url     TEXT             NOT NULL DEFAULT '',
    request_url     TEXT             NOT NULL DEFAULT '',  -- the PR Commands run, where it is approved
    units           TEXT             NOT NULL DEFAULT '[]', -- JSON: each entry with its type and tests
    sha             TEXT             NOT NULL DEFAULT '',  -- the commit that was approved
    signature       TEXT             NOT NULL DEFAULT '',  -- made by GitHub, checked by GitHub
    note            TEXT             NOT NULL DEFAULT '',
    requested_at    TEXT             NOT NULL,
    approved_at     TEXT,
    dispatched_at   TEXT,
    started_at      TEXT,
    finished_at     TEXT,
    bumped_at       TEXT,
    run_id          BIGINT,
    run_url         TEXT             NOT NULL DEFAULT '',
    conclusion      TEXT             NOT NULL DEFAULT ''
);

CREATE INDEX jobs_state ON jobs (state);
CREATE INDEX jobs_finished ON jobs (finished_at);

-- What a test, a build or a whole run took, as learned from the runs' logs: "{entry}|{test}"
-- for one entry, "*|{test}" across all of them. "@build", "@spec", "@resilience" and "@job"
-- are the parts that are not a test.
CREATE TABLE timings
(
    key        TEXT             NOT NULL PRIMARY KEY,
    seconds    DOUBLE PRECISION NOT NULL,
    samples    INTEGER          NOT NULL DEFAULT 0,
    updated_at TEXT             NOT NULL
);

-- A few values of the queue's own: whether the bench host is paused, when the workflow last
-- looked in.
CREATE TABLE settings
(
    name  TEXT NOT NULL PRIMARY KEY,
    value TEXT NOT NULL DEFAULT ''
);
