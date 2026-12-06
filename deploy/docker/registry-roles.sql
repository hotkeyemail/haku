-- Gives Compute its read-only registry role. Safe to run on every start.
SELECT 'CREATE ROLE compute_reader LOGIN'
WHERE NOT EXISTS (SELECT FROM pg_roles WHERE rolname = 'compute_reader') \gexec
ALTER ROLE compute_reader PASSWORD :'compute_password';
GRANT SELECT ON domain_routes TO compute_reader;
