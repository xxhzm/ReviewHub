INSERT INTO webhooks(space_id,repo_id,secret_cipher,remote_id)
SELECT space_id,id,'fixture',77 FROM repositories;
INSERT INTO writebacks(space_id,repo_id,snapshot_id,target,marker,purpose,version,status,remote_id)
SELECT space_id,repo_id,id,target,'fixture','summary',1,'SENT','100' FROM review_snapshots;
