DO $$
DECLARE
    p text;
BEGIN
    IF NOT EXISTS (
        SELECT FROM repositories r
        JOIN git_instances i ON r.instance_id=i.id
        JOIN webhooks h ON h.repo_id=r.id
        JOIN writebacks w ON w.repo_id=r.id
        JOIN review_runs a ON a.snapshot_id=w.snapshot_id
        WHERE i.provider='gitea' AND h.remote_id=77 AND NOT h.recreate_on_rebind
          AND w.status='SENT' AND w.remote_id='100' AND a.decision='FAIL'
    ) THEN
        RAISE EXCEPTION 'existing repository data changed';
    END IF;
    FOREACH p IN ARRAY ARRAY['gitlab','github','forgejo','gogs','generic'] LOOP
        INSERT INTO git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities)
        SELECT space_id,owner_id,p,'https://example.invalid','1','fixture','1','{}'
        FROM git_instances WHERE provider='gitea';
    END LOOP;
    BEGIN
        UPDATE git_instances SET provider='unknown' WHERE provider='generic';
        RAISE EXCEPTION 'unknown provider accepted';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    BEGIN
        UPDATE writebacks SET status='LOCAL_ONLY' WHERE remote_id IS NOT NULL;
        RAISE EXCEPTION 'local report contains a remote delivery';
    EXCEPTION WHEN check_violation THEN NULL;
    END;
    INSERT INTO writebacks(space_id,repo_id,snapshot_id,target,marker,purpose,version,status)
    SELECT space_id,repo_id,id,target,'local','summary',2,'LOCAL_ONLY' FROM review_snapshots;
END $$;
