-- Gives Compute and Worker access to their registry tables. Safe to run on every start.
SELECT 'CREATE ROLE compute_reader LOGIN'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'compute_reader') \gexec
ALTER ROLE compute_reader PASSWORD :'compute_password';
GRANT SELECT ON domain_routes TO compute_reader;

SELECT 'CREATE ROLE worker LOGIN'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'worker') \gexec
ALTER ROLE worker PASSWORD :'worker_password';
GRANT SELECT, INSERT, UPDATE ON sending_catalog TO worker;
GRANT EXECUTE ON FUNCTION public.lock_sending_domain(text) TO compute_reader, worker;
GRANT SELECT ON sending_catalog, sending_activations, test_send_results TO compute_reader;
GRANT SELECT ON sending_readiness TO compute_reader;
GRANT INSERT ON test_send_results, jobs TO compute_reader;
GRANT SELECT, INSERT, UPDATE ON instance_outbox_flags TO compute_reader;
GRANT USAGE ON SEQUENCE outbox_flag_version TO compute_reader;
GRANT SELECT (job_id, test_id, instance_id, message_object, completed_at),
      UPDATE (message_object, message_size) ON jobs TO compute_reader;

GRANT SELECT, UPDATE ON jobs, test_send_results TO worker;
GRANT DELETE ON jobs TO worker;
GRANT SELECT, INSERT, UPDATE ON sending_activations TO worker;

GRANT SELECT (job_id) ON completed_jobs TO compute_reader;
GRANT SELECT (job_id), INSERT ON completed_jobs TO worker;
GRANT SELECT ON domain_routes TO worker;
