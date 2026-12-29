CREATE TABLE IF NOT EXISTS documents (
  id UUID PRIMARY KEY,
  locator TEXT NOT NULL UNIQUE,
  fingerprint TEXT NOT NULL,
  availability TEXT NOT NULL DEFAULT 'available',
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE TABLE IF NOT EXISTS bindings (
  id UUID PRIMARY KEY,
  object_id UUID NOT NULL REFERENCES objects(id),
  document_id UUID NOT NULL REFERENCES documents(id),
  role TEXT NOT NULL DEFAULT 'body',
  UNIQUE (object_id, document_id, role)
);
