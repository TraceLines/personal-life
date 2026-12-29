CREATE TABLE IF NOT EXISTS objects (
  id UUID PRIMARY KEY,
  kind TEXT NOT NULL,
  policy_id TEXT NOT NULL DEFAULT 'private',
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  revision BIGINT NOT NULL DEFAULT 1,
  archived_at TIMESTAMPTZ
);
CREATE TABLE IF NOT EXISTS concepts (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  name TEXT NOT NULL,
  short_definition TEXT
);
CREATE TABLE IF NOT EXISTS inbox_items (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  item_kind TEXT NOT NULL DEFAULT 'question',
  text TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'open'
);
CREATE TABLE IF NOT EXISTS events (
  id UUID PRIMARY KEY,
  action TEXT NOT NULL,
  subject_id UUID NOT NULL,
  actor TEXT NOT NULL DEFAULT 'owner',
  occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  recorded_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  command_id TEXT NOT NULL,
  UNIQUE (command_id, action, subject_id)
);
CREATE TABLE IF NOT EXISTS command_receipts (
  command_id TEXT PRIMARY KEY,
  payload_hash TEXT NOT NULL,
  response JSONB NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
