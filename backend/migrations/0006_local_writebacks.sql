-- A completed local report is never proof of a remote delivery.
ALTER TABLE writebacks DROP CONSTRAINT writebacks_status_check;
ALTER TABLE writebacks ADD CONSTRAINT writebacks_status_check CHECK (
    status IN ('PENDING','SENT','ERROR','SUPERSEDED')
    OR (status = 'LOCAL_ONLY' AND remote_id IS NULL AND last_error IS NULL)
);
