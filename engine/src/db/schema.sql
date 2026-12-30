-- Current OtterTrove schema. The engine records its version in SQLite after initialization.

CREATE TABLE IF NOT EXISTS settings (
    id INTEGER PRIMARY KEY CHECK(id=1),
    revision INTEGER NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS libraries (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    root TEXT NOT NULL UNIQUE
);

CREATE TABLE IF NOT EXISTS media (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES libraries(id),
    identifier TEXT NOT NULL,
    group_key TEXT NOT NULL UNIQUE,
    metadata TEXT NOT NULL DEFAULT '{}',
    reviewed TEXT NOT NULL DEFAULT '{}',
    origins TEXT NOT NULL DEFAULT '{}',
    revision INTEGER NOT NULL DEFAULT 1,
    organized INTEGER NOT NULL DEFAULT 0,
    identification TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(identification)),
    grouping_state TEXT NOT NULL DEFAULT 'ready',
    review_provenance TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(review_provenance)),
    queue_removal TEXT
);

CREATE INDEX IF NOT EXISTS media_library ON media(library_id);
CREATE INDEX IF NOT EXISTS media_removed ON media(queue_removal) WHERE queue_removal IS NOT NULL;

CREATE TABLE IF NOT EXISTS files (
    id TEXT PRIMARY KEY,
    media_id TEXT NOT NULL REFERENCES media(id),
    path TEXT NOT NULL UNIQUE,
    size INTEGER NOT NULL,
    modified TEXT NOT NULL,
    kind TEXT NOT NULL,
    disc INTEGER,
    language TEXT,
    presence TEXT NOT NULL DEFAULT 'present',
    grouping_locked INTEGER NOT NULL DEFAULT 0,
    source_stem TEXT,
    raw_suffix TEXT
);

CREATE TABLE IF NOT EXISTS jobs (
    id TEXT PRIMARY KEY,
    kind TEXT NOT NULL,
    status TEXT NOT NULL,
    payload TEXT NOT NULL,
    config TEXT NOT NULL,
    config_revision INTEGER NOT NULL,
    attempt INTEGER NOT NULL DEFAULT 0,
    cancel_requested INTEGER NOT NULL DEFAULT 0,
    result TEXT,
    error TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    idempotency_key TEXT NOT NULL UNIQUE,
    request_hash TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS jobs_status ON jobs(status, created_at);

CREATE TABLE IF NOT EXISTS steps (
    job_id TEXT NOT NULL REFERENCES jobs(id),
    name TEXT NOT NULL,
    status TEXT NOT NULL,
    detail TEXT NOT NULL,
    PRIMARY KEY(job_id, name)
);

CREATE TABLE IF NOT EXISTS events (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id TEXT,
    kind TEXT NOT NULL,
    data TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE IF NOT EXISTS source_results (
    media_id TEXT NOT NULL REFERENCES media(id),
    source TEXT NOT NULL,
    status TEXT NOT NULL,
    data TEXT NOT NULL,
    error TEXT,
    updated_at INTEGER NOT NULL DEFAULT (unixepoch()),
    PRIMARY KEY(media_id,source)
);

CREATE TABLE IF NOT EXISTS source_health (
    source TEXT PRIMARY KEY,
    failures INTEGER NOT NULL DEFAULT 0,
    cooldown_until INTEGER NOT NULL DEFAULT 0,
    status TEXT NOT NULL,
    error TEXT,
    observed_at INTEGER
);

CREATE TABLE IF NOT EXISTS plans (
    id TEXT PRIMARY KEY,
    media_id TEXT NOT NULL REFERENCES media(id),
    media_revision INTEGER NOT NULL,
    config_revision INTEGER NOT NULL,
    status TEXT NOT NULL,
    value TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    config TEXT NOT NULL CHECK(json_valid(config))
);

CREATE UNIQUE INDEX IF NOT EXISTS one_active_plan ON plans(media_id) WHERE status IN ('confirmed','executing');

CREATE TABLE IF NOT EXISTS operations (
    plan_id TEXT NOT NULL REFERENCES plans(id),
    position INTEGER NOT NULL,
    status TEXT NOT NULL,
    digest TEXT,
    detail TEXT NOT NULL DEFAULT '{}',
    PRIMARY KEY(plan_id,position)
);

CREATE TABLE IF NOT EXISTS admin (
    id INTEGER PRIMARY KEY CHECK(id=1),
    password_hash TEXT NOT NULL,
    allow_local INTEGER NOT NULL DEFAULT 0 CHECK (allow_local IN (0, 1))
);

CREATE TABLE IF NOT EXISTS sessions (
    token_hash TEXT PRIMARY KEY,
    expires_at INTEGER NOT NULL
);

CREATE TABLE IF NOT EXISTS path_reservations (
    path_key TEXT PRIMARY KEY,
    plan_id TEXT NOT NULL REFERENCES plans(id),
    target TEXT NOT NULL
);

CREATE INDEX IF NOT EXISTS reserved_by_plan ON path_reservations(plan_id);

CREATE TABLE IF NOT EXISTS restore_checks (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    plan_id TEXT NOT NULL REFERENCES plans(id),
    position INTEGER NOT NULL,
    checked_at INTEGER NOT NULL DEFAULT (unixepoch()),
    error TEXT
);

CREATE TRIGGER IF NOT EXISTS protect_executing_review BEFORE UPDATE OF reviewed,identifier ON media
WHEN EXISTS(SELECT 1 FROM plans WHERE media_id=OLD.id AND status IN ('executing','needs_attention'))
BEGIN SELECT RAISE(ABORT,'media has an unfinished organization plan'); END;

CREATE TABLE IF NOT EXISTS scan_errors (
    id INTEGER PRIMARY KEY AUTOINCREMENT,
    job_id TEXT NOT NULL REFERENCES jobs(id),
    library_id TEXT NOT NULL REFERENCES libraries(id),
    path TEXT NOT NULL,
    kind TEXT NOT NULL,
    error TEXT NOT NULL,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE TABLE IF NOT EXISTS media_artifacts (
    path TEXT PRIMARY KEY,
    media_id TEXT NOT NULL REFERENCES media(id),
    plan_id TEXT NOT NULL REFERENCES plans(id),
    digest TEXT,
    kind TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS source_runs (
    id TEXT PRIMARY KEY,
    media_id TEXT REFERENCES media(id),
    source TEXT NOT NULL,
    job_id TEXT REFERENCES jobs(id),
    status TEXT NOT NULL,
    raw TEXT NOT NULL CHECK(json_valid(raw)),
    normalized TEXT NOT NULL CHECK(json_valid(normalized)),
    error TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS source_runs_media ON source_runs(media_id,created_at);

CREATE TABLE IF NOT EXISTS metadata_revisions (
    media_id TEXT NOT NULL REFERENCES media(id),
    revision INTEGER NOT NULL,
    reason TEXT NOT NULL,
    job_id TEXT REFERENCES jobs(id),
    metadata TEXT NOT NULL CHECK(json_valid(metadata)),
    reviewed TEXT NOT NULL CHECK(json_valid(reviewed)),
    origins TEXT NOT NULL CHECK(json_valid(origins)),
    created_at INTEGER NOT NULL DEFAULT (unixepoch()),
    review_provenance TEXT NOT NULL DEFAULT '{}' CHECK(json_valid(review_provenance)),
    PRIMARY KEY(media_id,revision)
);

CREATE TABLE IF NOT EXISTS translation_runs (
    id TEXT PRIMARY KEY,
    media_id TEXT NOT NULL REFERENCES media(id),
    job_id TEXT REFERENCES jobs(id),
    status TEXT NOT NULL,
    value TEXT NOT NULL CHECK(json_valid(value)),
    error TEXT,
    created_at INTEGER NOT NULL DEFAULT (unixepoch())
);

CREATE INDEX IF NOT EXISTS translation_runs_media ON translation_runs(media_id,created_at);

CREATE INDEX IF NOT EXISTS files_media_presence ON files(media_id, presence);

CREATE INDEX IF NOT EXISTS plans_media_status ON plans(media_id, status);

CREATE INDEX IF NOT EXISTS jobs_recent ON jobs(created_at);

CREATE TABLE IF NOT EXISTS archived_work_directories (
    id TEXT PRIMARY KEY REFERENCES libraries(id)
);

CREATE TABLE IF NOT EXISTS media_libraries (
    id TEXT PRIMARY KEY,
    name TEXT NOT NULL,
    path TEXT NOT NULL UNIQUE,
    is_default INTEGER NOT NULL DEFAULT 0 CHECK(is_default IN (0,1)),
    last_indexed INTEGER,
    index_error TEXT
);

CREATE UNIQUE INDEX IF NOT EXISTS media_libraries_one_default ON media_libraries(is_default) WHERE is_default=1;

CREATE TABLE IF NOT EXISTS library_movies (
    id TEXT PRIMARY KEY,
    library_id TEXT NOT NULL REFERENCES media_libraries(id) ON DELETE CASCADE,
    directory TEXT NOT NULL,
    movie_key TEXT NOT NULL,
    title TEXT NOT NULL,
    original_title TEXT NOT NULL,
    identifier TEXT NOT NULL,
    metadata TEXT NOT NULL,
    nfo_path TEXT,
    nfo_error TEXT,
    poster_path TEXT,
    files TEXT NOT NULL,
    poster_revision INTEGER NOT NULL DEFAULT 0,
    UNIQUE(library_id,directory,movie_key)
);

CREATE INDEX IF NOT EXISTS library_movies_list ON library_movies(library_id,title,id);

CREATE TABLE IF NOT EXISTS video_probes (
    path TEXT PRIMARY KEY,
    size INTEGER NOT NULL,
    modified TEXT NOT NULL,
    value TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS pending_library_updates (
    plan_id TEXT PRIMARY KEY REFERENCES plans(id)
);

CREATE TABLE IF NOT EXISTS external_jobs (
    job_id TEXT PRIMARY KEY REFERENCES jobs(id) ON DELETE CASCADE
);

INSERT INTO settings (id, revision, value)
VALUES (1, 1, '{"sources":["airav","javdatabase","javbus"],"concurrency":2,"timeout_seconds":30,"retries":2,"minimum_size":243269632,"proxy":null,"naming":"{num} - {title}","mode":"copy","nfo":true,"fanart":true,"poster":true,"extra_fanart":false,"ai_crop":false,"translation":null}')
ON CONFLICT(id) DO NOTHING;
