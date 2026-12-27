-- Expand the existing allow-list without rewriting historical migrations.
ALTER TABLE git_instances DROP CONSTRAINT git_instances_provider_check;
ALTER TABLE git_instances ADD CONSTRAINT git_instances_provider_check
    CHECK (provider IN ('gitea', 'gitlab', 'github', 'forgejo', 'gogs', 'generic'));

-- Gogs 0.13 cannot change a secret with PATCH. Keep the old hook ID until
-- a rebind can remove the verified old hook and durably record its removal.
ALTER TABLE webhooks ADD COLUMN recreate_on_rebind boolean NOT NULL DEFAULT false;
