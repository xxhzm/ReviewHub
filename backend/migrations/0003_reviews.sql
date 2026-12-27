-- ReviewHub. Versions are append-only. Resource changes require publishing a
-- new version and rebinding agents, or explicit withdrawal (fail closed).
create table review_resources (
 id uuid primary key default gen_random_uuid(),
 space_id uuid not null references spaces(id),
 repo_id uuid,
 kind text not null check (kind in ('models','tools','knowledge-bases','documents')),
 name text not null, version bigint not null, config jsonb not null, secret_ref text,
 active boolean not null default true, owner_id uuid not null references users(id),
 created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 unique(space_id,id), unique(space_id,kind,name,version),
 foreign key(space_id,repo_id) references repositories(space_id,id)
);
create table agents (
 id uuid primary key default gen_random_uuid(), space_id uuid not null references spaces(id),
 name text not null, builtin text, draft jsonb not null, version bigint not null default 1,
 active boolean not null default true, owner_id uuid references users(id),
 created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 unique(space_id,id), unique(space_id,builtin)
);
create table agent_versions (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, agent_id uuid not null,
 version bigint not null, config jsonb not null, created_at timestamptz not null default now(),
 unique(space_id,id), unique(agent_id,version),
 foreign key(space_id,agent_id) references agents(space_id,id)
);
create table policy_versions (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 version bigint not null, config jsonb not null, owner_id uuid references users(id),
 created_at timestamptz not null default now(), unique(repo_id,version),
 foreign key(space_id,repo_id) references repositories(space_id,id)
);
-- One current snapshot per target. Epochs distinguish retries and reversions.
create table review_snapshots (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 target text not null, number bigint, head text not null, base text not null, source text not null, target_branch text not null,
 author_id text not null, url text not null, commits text[] not null, delivery_id uuid,
 policy_version bigint not null, policy jsonb not null, input_digest text not null, epoch bigint not null,
 current boolean not null default true, dirty boolean not null default false, checked_at timestamptz not null default now(),
 gate text not null default 'PENDING' check(gate in ('PENDING','ERROR','BLOCKED','REVIEW','ALLOWED','PERSONAL_OVERRIDE','APPROVED_EXCEPTION','SUPERSEDED','MERGED','CLOSED')),
 version bigint not null default 1, created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 unique(space_id,repo_id,id), unique(repo_id,target,epoch),
 foreign key(space_id,repo_id) references repositories(space_id,id)
);
create unique index review_current on review_snapshots(repo_id,target) where current;
create index review_check on review_snapshots(checked_at) where current and number is not null;
create table review_runs (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 snapshot_id uuid not null, stage text not null check(stage in ('commit','pr','premerge')),
 sha text not null, agent_version_id uuid not null, agent_name text not null, agent_version bigint not null,
 mode text not null check(mode in ('hint','manual','required')),
 status text not null default 'PENDING' check(status in ('PENDING','DONE','SKIPPED','SUPERSEDED')),
 decision text check(decision in ('PASS','FAIL','REVIEW','ERROR','TIMEOUT')),
 summary text, evidence jsonb, recommendations jsonb, usage jsonb, duration_ms bigint, input_digest text,
 created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 unique(snapshot_id,stage,sha,agent_version_id), unique(space_id,repo_id,id),
 foreign key(space_id,repo_id,snapshot_id) references review_snapshots(space_id,repo_id,id),
 foreign key(space_id,agent_version_id) references agent_versions(space_id,id)
);
create index review_history on review_runs(repo_id,created_at desc);
create index review_wait on review_runs(status,updated_at) where status='PENDING';
create table writebacks (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 snapshot_id uuid not null, target text not null, marker text not null, purpose text not null,
 version bigint not null, remote_id text, digest text, status text not null default 'PENDING'
 check(status in ('PENDING','SENT','ERROR','SUPERSEDED')), last_error text,
 created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 unique(snapshot_id,version,purpose), unique(space_id,repo_id,id),
 foreign key(space_id,repo_id,snapshot_id) references review_snapshots(space_id,repo_id,id)
);
create index review_writes on writebacks(repo_id,created_at desc);
create table writeback_attempts (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null, writeback_id uuid not null,
 job_id uuid not null, attempt int not null, status text not null, created_at timestamptz not null default now(),
 unique(job_id,attempt), foreign key(space_id,repo_id,writeback_id) references writebacks(space_id,repo_id,id)
);
create table manual_reviews (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 run_id uuid not null unique, snapshot_id uuid not null,
 status text not null default 'PENDING' check(status in ('PENDING','APPROVED','REJECTED','EXPIRED')),
 reviewer_id uuid references users(id), opinion text, version bigint not null default 1,
 created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 foreign key(space_id,repo_id,run_id) references review_runs(space_id,repo_id,id),
 foreign key(space_id,repo_id,snapshot_id) references review_snapshots(space_id,repo_id,id)
);
create index review_todo on manual_reviews(repo_id,status,created_at);
create table exceptions (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 code bigint generated always as identity unique, snapshot_id uuid not null, number bigint not null,
 applicant_id uuid not null references users(id), approver_id uuid references users(id),
 head text not null, base text not null, failures jsonb not null, failure_digest text not null,
 reason text not null, plan text not null, opinion text,
 status text not null default 'PENDING' check(status in ('PENDING','APPROVED','REJECTED','WITHDRAWN','REVOKED','EXPIRED','USED')),
 expires_at timestamptz not null, version bigint not null default 1,
 created_at timestamptz not null default now(), updated_at timestamptz not null default now(),
 unique(space_id,repo_id,id),
 foreign key(space_id,repo_id,snapshot_id) references review_snapshots(space_id,repo_id,id)
);
create unique index active_exception on exceptions(snapshot_id) where status in ('PENDING','APPROVED');
create index review_expiry on exceptions(expires_at) where status in ('PENDING','APPROVED');
create index review_approval on exceptions(approver_id,status);
create table exception_events (
 id uuid primary key default gen_random_uuid(), space_id uuid not null, repo_id uuid not null,
 exception_id uuid not null, actor_id uuid references users(id), status text not null, opinion text, comment_id text,
 created_at timestamptz not null default now(), unique(repo_id,comment_id),
 foreign key(space_id,repo_id,exception_id) references exceptions(space_id,repo_id,id)
);
create table review_receipts (
 space_id uuid not null, repo_id uuid not null, receipt text not null,
 created_at timestamptz not null default now(), primary key(repo_id,receipt),
 foreign key(space_id,repo_id) references repositories(space_id,id)
);
create table review_requests (
 space_id uuid not null references spaces(id), user_id uuid not null references users(id),
 key text not null, digest text not null, response jsonb, created_at timestamptz not null default now(),
 primary key(user_id,key)
);
-- Invalidate local authority synchronously even if Redis is unavailable.
create function review_invalidate() returns trigger language plpgsql as $$
declare sid uuid; rid uuid;
begin
 if tg_table_name='auth_identities' then
   select space_id into sid from git_instances where id=old.instance_id;
 else
   sid:=old.space_id;
   if tg_table_name='repo_members' then rid:=old.repo_id;
   elsif tg_table_name='repositories' then rid:=old.id; end if;
 end if;
 update review_snapshots set dirty=true,gate='PENDING',updated_at=now()
 where space_id=sid and current and number is not null and (rid is null or repo_id=rid);
 return null;
end $$;
create trigger review_members_changed after update of role,active or delete on memberships for each row execute function review_invalidate();
create trigger review_grants_changed after update of role,active or delete on repo_members for each row execute function review_invalidate();
create trigger review_identity_changed after update of user_id,external_id or delete on auth_identities for each row execute function review_invalidate();
create trigger review_repo_changed after update of mode,status,owner_id on repositories for each row
 when (old.mode is distinct from new.mode or old.status is distinct from new.status or old.owner_id is distinct from new.owner_id)
 execute function review_invalidate();

create function review_role_changed() returns trigger language plpgsql as $$
begin
 update review_snapshots set dirty=true,gate='PENDING',updated_at=now()
 where current and number is not null and repo_id=coalesce(new.repo_id,old.repo_id);
 return null;
end $$;
create trigger review_role_changed after insert or update or delete on role_permissions for each row execute function review_role_changed();
