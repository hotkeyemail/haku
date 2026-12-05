/** Platform registry tables and their mail routing projection. */

import { sql } from "drizzle-orm";
import { pgTable, pgView, text, uuid } from "drizzle-orm/pg-core";

/** Stable identities for isolated email environments. */
export const instances = pgTable("instances", {
  id: uuid("id").primaryKey(),
});

/** Domains admitted to mail routing, each owned by exactly one instance. */
export const domains = pgTable("domains", {
  name: text("name").primaryKey(),
  instanceId: uuid("instance_id")
    .notNull()
    .references(() => instances.id),
});

/** Canonical domain lookup for the mail engine's PostgreSQL readers. */
export const domainRoutes = pgView("domain_routes").as((query) =>
  query
    .select({ domain: sql<string>`${domains.name}`.as("domain"), instanceId: domains.instanceId })
    .from(domains),
);
