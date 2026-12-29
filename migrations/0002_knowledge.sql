CREATE TABLE IF NOT EXISTS theories (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  name TEXT NOT NULL,
  layer INT NOT NULL CHECK (layer BETWEEN 1 AND 3),
  source_kind TEXT NOT NULL DEFAULT 'external',
  author TEXT,
  description TEXT
);
CREATE TABLE IF NOT EXISTS outline_entries (
  id UUID PRIMARY KEY,
  theory_id UUID NOT NULL REFERENCES objects(id),
  parent_id UUID REFERENCES outline_entries(id),
  concept_id UUID REFERENCES objects(id),
  group_name TEXT,
  sort_order INT NOT NULL DEFAULT 0,
  CHECK ((concept_id IS NULL) <> (group_name IS NULL))
);
CREATE TABLE IF NOT EXISTS relation_types (
  key TEXT PRIMARY KEY,
  forward_name TEXT NOT NULL,
  inverse_name TEXT NOT NULL,
  directed BOOLEAN NOT NULL DEFAULT TRUE
);
INSERT INTO relation_types VALUES
  ('concerns','涉及','被提问',TRUE),
  ('requires','需要前置','前置于',TRUE),
  ('applies','应用于','使用了',TRUE),
  ('belongs','被引用于','引用',TRUE)
ON CONFLICT (key) DO NOTHING;
CREATE TABLE IF NOT EXISTS relations (
  id UUID PRIMARY KEY,
  type_key TEXT NOT NULL REFERENCES relation_types(key),
  from_id UUID NOT NULL REFERENCES objects(id),
  to_id UUID NOT NULL REFERENCES objects(id),
  status TEXT NOT NULL DEFAULT 'confirmed',
  note TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (type_key, from_id, to_id, status)
);
CREATE TABLE IF NOT EXISTS comments (
  id UUID PRIMARY KEY,
  concept_id UUID NOT NULL REFERENCES objects(id),
  text TEXT NOT NULL,
  refers_to UUID REFERENCES comments(id),
  deleted_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS mastery_changes (
  id UUID PRIMARY KEY,
  concept_id UUID NOT NULL REFERENCES objects(id),
  level INT NOT NULL CHECK (level BETWEEN 0 AND 5),
  note TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
