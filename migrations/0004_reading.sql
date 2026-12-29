CREATE TABLE IF NOT EXISTS books (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  title TEXT NOT NULL,
  author TEXT,
  category TEXT,
  estimate_seconds BIGINT
);
CREATE TABLE IF NOT EXISTS reading_plans (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  name TEXT NOT NULL,
  purpose TEXT
);
CREATE TABLE IF NOT EXISTS reading_plan_entries (
  plan_id UUID NOT NULL REFERENCES objects(id),
  book_id UUID NOT NULL REFERENCES objects(id),
  purpose TEXT,
  estimate_seconds BIGINT,
  sort_order INT NOT NULL DEFAULT 0,
  PRIMARY KEY (plan_id, book_id)
);
CREATE TABLE IF NOT EXISTS readings (
  id UUID PRIMARY KEY,
  book_id UUID NOT NULL REFERENCES objects(id),
  status TEXT NOT NULL DEFAULT 'reading'
    CHECK (status IN ('reading','completed','shelved','abandoned','browsed')),
  purpose TEXT,
  estimate_seconds BIGINT,
  started_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  ended_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS one_active_reading_per_book
  ON readings (book_id) WHERE status = 'reading';
CREATE TABLE IF NOT EXISTS excerpts (
  id UUID PRIMARY KEY,
  book_id UUID NOT NULL REFERENCES objects(id),
  reading_id UUID REFERENCES readings(id),
  text TEXT NOT NULL,
  locator TEXT,
  annotation TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS reading_reflections (
  id UUID PRIMARY KEY,
  book_id UUID NOT NULL REFERENCES objects(id),
  reading_id UUID REFERENCES readings(id),
  refers_to UUID REFERENCES reading_reflections(id),
  content TEXT NOT NULL,
  written_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
