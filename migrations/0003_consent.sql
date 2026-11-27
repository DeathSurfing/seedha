alter table requests
  add column consent_granted boolean not null default false,
  add column consent_recording boolean not null default false,
  add column consent_at timestamptz;

alter table requests
  add constraint requests_consent_recording_requires_grant
  check (not consent_recording or consent_granted);

alter table requests
  add constraint requests_consent_granted_has_time
  check (not consent_granted or consent_at is not null);
