CREATE TABLE IF NOT EXISTS products (
  object_id UUID PRIMARY KEY REFERENCES objects(id), name TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS projects (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  name TEXT NOT NULL,
  product_id UUID REFERENCES objects(id),
  parent_project_id UUID REFERENCES objects(id),
  delivery_condition TEXT,
  status TEXT NOT NULL DEFAULT 'active'
);
CREATE TABLE IF NOT EXISTS tasks (
  id UUID PRIMARY KEY,
  project_id UUID NOT NULL REFERENCES objects(id),
  title TEXT NOT NULL,
  status TEXT NOT NULL DEFAULT 'todo' CHECK (status IN ('todo','doing','done')),
  sort_order INT NOT NULL DEFAULT 0,
  completed_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS timeline_objects (
  object_id UUID PRIMARY KEY REFERENCES objects(id),
  title TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS timeline_entries (
  id UUID PRIMARY KEY,
  owner_id UUID NOT NULL REFERENCES objects(id),
  entry_kind TEXT NOT NULL DEFAULT 'note',
  text TEXT NOT NULL,
  occurred_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  recorded_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  seq BIGSERIAL
);
