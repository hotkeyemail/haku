CREATE TYPE "sending_connection_kind" AS ENUM('external_smtp', 'haku_relay');--> statement-breakpoint
CREATE TYPE "test_send_state" AS ENUM('queued', 'running', 'passed', 'failed', 'interrupted');--> statement-breakpoint
CREATE TYPE "sending_verification_status" AS ENUM('ready', 'missing_connection', 'settings_mismatch', 'secret_mismatch');--> statement-breakpoint
CREATE SEQUENCE "public"."outbox_flag_version" INCREMENT BY 1 MINVALUE 1 MAXVALUE 9223372036854775807 START WITH 1 CACHE 1;--> statement-breakpoint
CREATE TABLE "completed_jobs" (
	"job_id" uuid PRIMARY KEY,
	"instance_id" uuid NOT NULL,
	"outbox_version" bigint NOT NULL
);
--> statement-breakpoint
CREATE TABLE "instance_outbox_flags" (
	"instance_id" uuid PRIMARY KEY,
	"version" bigint DEFAULT nextval('outbox_flag_version') NOT NULL,
	"flagged_at" timestamp with time zone DEFAULT now()
);
--> statement-breakpoint
CREATE TABLE "jobs" (
	"job_id" uuid PRIMARY KEY,
	"instance_id" uuid NOT NULL,
	"domain" text NOT NULL,
	"mail_account_id" text NOT NULL,
	"submission_id" text,
	"test_id" uuid,
	"outbox_version" bigint,
	"format_version" integer DEFAULT 1 NOT NULL,
	"message_object" text,
	"message_size" bigint,
	"requires_8bit_mime" boolean DEFAULT false NOT NULL,
	"envelope_sender" text,
	"recipients" jsonb NOT NULL,
	"pending_compute_updates" jsonb DEFAULT '[]' NOT NULL,
	"possible_handoff" jsonb,
	"checkpointed_attempt_id" uuid,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"due_at" timestamp with time zone DEFAULT now() NOT NULL,
	"expires_at" timestamp with time zone NOT NULL,
	"claim_generation" bigint DEFAULT 0 NOT NULL,
	"claim_expires_at" timestamp with time zone,
	"claimed_by" uuid,
	"completed_at" timestamp with time zone,
	CONSTRAINT "jobs_one_source" CHECK (num_nonnulls("submission_id", "test_id") = 1),
	CONSTRAINT "jobs_claim_owner_expiry" CHECK (("claimed_by" IS NULL) = ("claim_expires_at" IS NULL)),
	CONSTRAINT "jobs_active_has_message" CHECK ("completed_at" IS NOT NULL OR ("message_object" IS NOT NULL AND "message_size" IS NOT NULL AND "envelope_sender" IS NOT NULL))
);
--> statement-breakpoint
CREATE TABLE "sending_activations" (
	"domain" text,
	"instance_id" uuid,
	"connection_name" text NOT NULL,
	"connection_kind" "sending_connection_kind" NOT NULL,
	"connection_settings" jsonb NOT NULL,
	"credential_fingerprint" text NOT NULL,
	"credential_salt" text NOT NULL,
	"activation_generation" bigint NOT NULL,
	"activated_at" timestamp with time zone DEFAULT now() NOT NULL,
	"verified_generation" bigint,
	"verified_status" "sending_verification_status",
	"verified_at" timestamp with time zone,
	"verified_worker_id" uuid,
	CONSTRAINT "sending_activations_pkey" PRIMARY KEY("domain","instance_id"),
	CONSTRAINT "sending_activations_positive_generation" CHECK ("activation_generation" > 0)
);
--> statement-breakpoint
CREATE TABLE "sending_catalog" (
	"singleton" boolean PRIMARY KEY DEFAULT true,
	"connections" jsonb NOT NULL,
	"assignments" jsonb NOT NULL,
	"refreshed_at" timestamp with time zone NOT NULL,
	"worker_id" uuid NOT NULL,
	CONSTRAINT "sending_catalog_singleton" CHECK ("singleton")
);
--> statement-breakpoint
CREATE TABLE "test_send_results" (
	"test_id" uuid PRIMARY KEY,
	"domain" text NOT NULL,
	"instance_id" uuid NOT NULL,
	"connection_name" text NOT NULL,
	"connection_kind" "sending_connection_kind" NOT NULL,
	"connection_settings" jsonb NOT NULL,
	"credential_fingerprint" text,
	"credential_salt" text,
	"starting_activation_generation" bigint,
	"state" "test_send_state" DEFAULT 'queued'::"test_send_state" NOT NULL,
	"failed_stage" text,
	"smtp_code" integer,
	"enhanced_status" text,
	"smtp_reply_summary" text,
	"activated" boolean DEFAULT false NOT NULL,
	"activation_failure_reason" text,
	"delivery_uncertain" boolean DEFAULT false NOT NULL,
	"created_at" timestamp with time zone DEFAULT now() NOT NULL,
	"completed_at" timestamp with time zone
);
--> statement-breakpoint
CREATE INDEX "completed_jobs_outbox_version" ON "completed_jobs" ("instance_id","outbox_version");--> statement-breakpoint
CREATE INDEX "instance_outbox_flags_open" ON "instance_outbox_flags" ("flagged_at") WHERE "flagged_at" IS NOT NULL;--> statement-breakpoint
CREATE INDEX "jobs_due" ON "jobs" ("due_at") WHERE "completed_at" IS NULL;--> statement-breakpoint
CREATE INDEX "jobs_instance_claims" ON "jobs" ("instance_id","claim_expires_at") WHERE "claim_expires_at" IS NOT NULL AND "completed_at" IS NULL;--> statement-breakpoint
CREATE INDEX "jobs_submission_id" ON "jobs" ("submission_id");--> statement-breakpoint
CREATE UNIQUE INDEX "jobs_test_id" ON "jobs" ("test_id");--> statement-breakpoint
CREATE UNIQUE INDEX "test_send_results_open_domain" ON "test_send_results" ("domain") WHERE "state" IN ('queued', 'running');--> statement-breakpoint
ALTER TABLE "completed_jobs" ADD CONSTRAINT "completed_jobs_instance_id_instances_id_fkey" FOREIGN KEY ("instance_id") REFERENCES "instances"("id");--> statement-breakpoint
ALTER TABLE "instance_outbox_flags" ADD CONSTRAINT "instance_outbox_flags_instance_id_instances_id_fkey" FOREIGN KEY ("instance_id") REFERENCES "instances"("id");--> statement-breakpoint
ALTER TABLE "jobs" ADD CONSTRAINT "jobs_instance_id_instances_id_fkey" FOREIGN KEY ("instance_id") REFERENCES "instances"("id");--> statement-breakpoint
ALTER TABLE "jobs" ADD CONSTRAINT "jobs_test_id_test_send_results_test_id_fkey" FOREIGN KEY ("test_id") REFERENCES "test_send_results"("test_id");--> statement-breakpoint
ALTER TABLE "sending_activations" ADD CONSTRAINT "sending_activations_domain_domains_name_fkey" FOREIGN KEY ("domain") REFERENCES "domains"("name") ON DELETE CASCADE;--> statement-breakpoint
ALTER TABLE "sending_activations" ADD CONSTRAINT "sending_activations_instance_id_instances_id_fkey" FOREIGN KEY ("instance_id") REFERENCES "instances"("id");--> statement-breakpoint
ALTER TABLE "test_send_results" ADD CONSTRAINT "test_send_results_instance_id_instances_id_fkey" FOREIGN KEY ("instance_id") REFERENCES "instances"("id");