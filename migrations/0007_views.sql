CREATE TABLE IF NOT EXISTS saved_views (
  id UUID PRIMARY KEY,
  name TEXT NOT NULL,
  view_kind TEXT NOT NULL DEFAULT 'objects',
  filter JSONB NOT NULL DEFAULT '{}'::jsonb,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
