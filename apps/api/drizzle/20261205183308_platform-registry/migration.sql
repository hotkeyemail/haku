CREATE TABLE "domains" (
	"name" text PRIMARY KEY,
	"instance_id" uuid NOT NULL
);
--> statement-breakpoint
CREATE TABLE "instances" (
	"id" uuid PRIMARY KEY
);
--> statement-breakpoint
ALTER TABLE "domains" ADD CONSTRAINT "domains_instance_id_instances_id_fkey" FOREIGN KEY ("instance_id") REFERENCES "instances"("id");--> statement-breakpoint
CREATE VIEW "domain_routes" AS (select "name" as "domain", "instance_id" from "domains");