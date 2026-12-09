-- Gives Compute and Worker access to their registry tables. Safe to run on every start.
SELECT 'CREATE ROLE compute_reader LOGIN'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'compute_reader') \gexec
ALTER ROLE compute_reader PASSWORD :'compute_password';
GRANT SELECT ON domain_routes TO compute_reader;

SELECT 'CREATE ROLE worker LOGIN'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'worker') \gexec
ALTER ROLE worker PASSWORD :'worker_password';
GRANT SELECT, INSERT, UPDATE ON sending_catalog TO worker;
