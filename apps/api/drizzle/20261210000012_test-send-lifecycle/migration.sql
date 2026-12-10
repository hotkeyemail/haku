ALTER TABLE "test_send_results" ADD COLUMN "failure_reason" text;--> statement-breakpoint
CREATE INDEX "jobs_test_objects_to_release" ON "jobs" ("completed_at") WHERE "test_id" IS NOT NULL AND "completed_at" IS NOT NULL AND "message_object" IS NOT NULL;
--> statement-breakpoint
-- Hold ownership stable through the queue, handoff or activation decision.
-- Compute and Worker can lock a Domain without permission to modify ownership.
CREATE FUNCTION public.lock_sending_domain(domain_name text) RETURNS uuid
  LANGUAGE sql SECURITY DEFINER SET search_path = pg_catalog, pg_temp
  AS $$ SELECT instance_id FROM public.domains WHERE name = domain_name FOR SHARE $$;
--> statement-breakpoint
REVOKE ALL ON FUNCTION public.lock_sending_domain(text) FROM PUBLIC;
