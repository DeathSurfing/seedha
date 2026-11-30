create extension if not exists pgcrypto;

create table companies (
  id uuid primary key default gen_random_uuid(),
  name text not null unique
);

create table entry_points (
  id uuid primary key default gen_random_uuid(),
  company_id uuid not null references companies(id),
  issue_kind text not null,
  channel text not null,
  department text not null,
  level smallint not null check (level between 1 and 3),
  expected_wait_s integer not null check (expected_wait_s >= 0),
  opens_at smallint not null default 0 check (opens_at between 0 and 24),
  closes_at smallint not null default 24 check (closes_at between 0 and 24),
  ask_template text not null default '',
  active boolean not null default true,
  updated_at timestamptz not null default now()
);

create table observations (
  id bigserial primary key,
  entry_point_id uuid not null references entry_points(id),
  observed_at timestamptz not null default now(),
  wait_s integer not null,
  reached_human boolean not null,
  right_department boolean not null,
  resolved boolean not null
);

create table requests (
  id uuid primary key default gen_random_uuid(),
  user_phone text not null,
  company text not null,
  issue_kind text not null,
  account_ref text,
  ask text not null,
  stage smallint not null default 1,
  status text not null default 'created',
  created_at timestamptz not null default now()
);

create table call_legs (
  id uuid primary key default gen_random_uuid(),
  request_id uuid not null references requests(id) on delete cascade,
  entry_point_id uuid not null references entry_points(id),
  state text not null,
  started_at timestamptz not null default now(),
  human_at timestamptz,
  ended_at timestamptz,
  end_reason text
);

create table call_events (
  id bigserial primary key,
  leg_id uuid not null references call_legs(id) on delete cascade,
  at timestamptz not null default now(),
  kind text not null,
  payload jsonb not null default '{}'::jsonb
);

create table outcomes (
  id uuid primary key default gen_random_uuid(),
  request_id uuid not null references requests(id) on delete cascade,
  complaint_id text,
  promised_at timestamptz,
  resolution text,
  follow_up_at timestamptz,
  created_at timestamptz not null default now()
);

create index observations_entry_recent
  on observations (entry_point_id, observed_at desc);

create index call_events_leg_time
  on call_events (leg_id, at);

create index call_legs_request
  on call_legs (request_id);

create unique index entry_points_company_channel
  on entry_points (company_id, channel);

create unique index outcomes_request
  on outcomes (request_id);
