-- Feature bundles per workspace (see planio_core::models::features).
-- No row: the owner has not finished onboarding yet.
CREATE TABLE workspace_features (
  workspace_id varchar(64) PRIMARY KEY REFERENCES workspaces (id) ON DELETE CASCADE,
  enabled text[] NOT NULL DEFAULT '{}',
  onboarded_at timestamptz NOT NULL DEFAULT now(),
  updated_at timestamptz NOT NULL DEFAULT now(),
  updated_by varchar(64) REFERENCES teammates (id) ON DELETE SET NULL
);

-- Workspaces from before onboarding keep everything they had.
INSERT INTO workspace_features (workspace_id, enabled)
SELECT id, ARRAY['views', 'files_docs', 'team', 'fields', 'automation', 'integrations']
FROM workspaces;
