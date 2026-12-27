-- Only for the disposable databases in test-restore.sh and test-git-upgrade.sh.
DO $$
DECLARE
 u uuid; s uuid; r uuid; i uuid; a uuid; v uuid; sn uuid;
BEGIN
 IF current_database() <> 'reviewhub_demo' OR EXISTS (SELECT FROM users) THEN
   RAISE EXCEPTION 'fresh demo database required';
 END IF;
 INSERT INTO users(email) VALUES ('restore@example.test') RETURNING id INTO u;
 INSERT INTO spaces(name,kind,owner_id) VALUES ('fixture','team',u) RETURNING id INTO s;
 INSERT INTO git_instances(space_id,owner_id,provider,base_url,actor_id,token_cipher,api_version,capabilities)
 VALUES (s,u,'gitea','http://invalid.test','1','fixture','1','{}') RETURNING id INTO i;
 INSERT INTO repositories(space_id,instance_id,external_id,path,default_branch,owner_id,mode)
 VALUES (s,i,'1','fixture/example','main',u,'team') RETURNING id INTO r;
 INSERT INTO policy_versions(space_id,repo_id,version,config) VALUES (s,r,1,'{}');
 INSERT INTO review_resources(space_id,kind,name,version,config,owner_id)
 VALUES (s,'documents','fixture',1,'{"text":"sample"}',u);
 INSERT INTO agents(space_id,name,draft) VALUES (s,'fixture','{}') RETURNING id INTO a;
 INSERT INTO agent_versions(space_id,agent_id,version,config) VALUES (s,a,1,'{}') RETURNING id INTO v;
 INSERT INTO review_snapshots(space_id,repo_id,target,head,base,source,target_branch,author_id,url,commits,policy_version,policy,input_digest,epoch)
 VALUES (s,r,'commit','abc','def','branch','main','1','','{}',1,'{}','sample',1) RETURNING id INTO sn;
 INSERT INTO review_runs(space_id,repo_id,snapshot_id,stage,sha,agent_version_id,agent_name,agent_version,mode,status,decision)
 VALUES (s,r,sn,'commit','abc',v,'fixture',1,'required','DONE','FAIL');
 INSERT INTO audit_events(space_id,repo_id,action) VALUES (s,r,'restore.fixture');
 INSERT INTO outbox_events(space_id,repo_id,kind,dedupe_key) VALUES (s,r,'writebacks','restore.fixture');
END $$;
