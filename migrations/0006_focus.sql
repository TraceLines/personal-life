CREATE EXTENSION IF NOT EXISTS btree_gist;
CREATE TABLE IF NOT EXISTS focus_sessions (
  id UUID PRIMARY KEY,
  target_id UUID REFERENCES objects(id),
  mode TEXT NOT NULL DEFAULT 'count_up' CHECK (mode IN ('count_up','count_down')),
  countdown_seconds BIGINT,
  status TEXT NOT NULL DEFAULT 'running' CHECK (status IN ('running','paused','ended')),
  started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  ended_at TIMESTAMPTZ,
  revision BIGINT NOT NULL DEFAULT 1
);
CREATE UNIQUE INDEX IF NOT EXISTS one_running_session
  ON focus_sessions ((1)) WHERE status = 'running';
CREATE TABLE IF NOT EXISTS time_blocks (
  id UUID PRIMARY KEY,
  session_id UUID REFERENCES focus_sessions(id),
  target_id UUID REFERENCES objects(id),
  span TSTZRANGE NOT NULL,
  status TEXT NOT NULL DEFAULT 'confirmed'
    CHECK (status IN ('open','confirmed','pending_review','excluded')),
  source TEXT NOT NULL DEFAULT 'timer',
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  EXCLUDE USING gist (span WITH &&) WHERE (status IN ('open','confirmed'))
);
