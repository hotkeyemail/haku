CREATE VIEW "sending_readiness" AS (select "domain", "instance_id", "connection_name", "activation_generation", "verified_at", CASE
        WHEN "verified_generation" IS DISTINCT FROM "activation_generation"
          OR "verified_status" IS NULL THEN 'not_verified'
        ELSE "verified_status"::text
      END as "readiness" from "sending_activations");