insert into companies (name) values ('Airtel')
on conflict (name) do nothing;

insert into entry_points
  (company_id, issue_kind, channel, department, level, expected_wait_s, ask_template)
select c.id, v.issue_kind, v.channel, v.department, v.level, v.expected_wait_s, v.ask_template
from companies c
cross join (values
  ('broadband_outage', 'airtel:bb-tech', 'broadband technical', 1::smallint, 420,
   'a line test and a credit note for the outage days'),
  ('broadband_outage', 'airtel:retention', 'retention', 1::smallint, 180,
   'a credit note for the outage days and a retention offer'),
  ('broadband_outage', 'airtel:care', 'general care', 1::smallint, 900,
   'a complaint reference and a resolution date for the outage'),
  ('broadband_outage', 'airtel:nodal-bb', 'broadband nodal', 2::smallint, 300,
   'a resolution date and an engineer visit for the outage'),
  ('broadband_outage', 'airtel:appellate-bb', 'broadband appellate', 3::smallint, 120,
   'an escalation reference and a written resolution date for the outage')
) as v(issue_kind, channel, department, level, expected_wait_s, ask_template)
where c.name = 'Airtel'
on conflict (company_id, channel) do nothing;
