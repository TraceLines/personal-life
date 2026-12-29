CREATE TABLE IF NOT EXISTS applicability (
  id UUID PRIMARY KEY,
  constraint_id UUID NOT NULL REFERENCES objects(id),
  applies_to UUID NOT NULL REFERENCES objects(id),
  valid_from TIMESTAMPTZ NOT NULL DEFAULT now(),
  valid_until TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE UNIQUE INDEX IF NOT EXISTS one_active_applicability
  ON applicability (constraint_id, applies_to) WHERE valid_until IS NULL;
