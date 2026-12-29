CREATE TABLE IF NOT EXISTS precise_references (
  id UUID PRIMARY KEY,
  from_object_id UUID NOT NULL REFERENCES objects(id),
  target_kind TEXT NOT NULL CHECK (target_kind IN
    ('reading','excerpt','decision_entry','risk_entry','constraint_entry')),
  target_id UUID NOT NULL,
  owner_id UUID NOT NULL,
  note TEXT,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  UNIQUE (from_object_id, target_kind, target_id)
);
CREATE TABLE IF NOT EXISTS promotions (
  id UUID PRIMARY KEY,
  source_kind TEXT NOT NULL,
  source_id UUID NOT NULL,
  target_object_id UUID NOT NULL REFERENCES objects(id),
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
