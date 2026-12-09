// Fake data for the playground. Not part of the library.
import type { StatusMarkState } from "@haku/ui/components/status-mark";

export const stateWord: Record<StatusMarkState, string> = {
  ok: "Verified",
  pending: "Checking",
  failing: "Missing",
  info: "Info",
};

export type DnsRecord = {
  type: string;
  name: string;
  value: string;
  state: StatusMarkState;
  checked: string;
};
export type Domain = {
  name: string;
  instance: string;
  state: StatusMarkState;
  records: DnsRecord[];
};

export const domains: Domain[] = [
  {
    name: "example.com",
    instance: "main",
    state: "failing",
    records: [
      {
        type: "MX",
        name: "example.com",
        value: "10 mx.haku.example",
        state: "ok",
        checked: "2m ago",
      },
      {
        type: "TXT",
        name: "example.com",
        value: "v=spf1 include:haku.example ~all",
        state: "ok",
        checked: "2m ago",
      },
      {
        type: "CNAME",
        name: "haku._domainkey",
        value: "dkim.haku.example",
        state: "pending",
        checked: "now",
      },
      {
        type: "TXT",
        name: "_dmarc",
        value: "v=DMARC1; p=none",
        state: "failing",
        checked: "5m ago",
      },
    ],
  },
  {
    name: "acme.dev",
    instance: "main",
    state: "ok",
    records: [
      { type: "MX", name: "acme.dev", value: "10 mx.haku.example", state: "ok", checked: "1h ago" },
      {
        type: "TXT",
        name: "acme.dev",
        value: "v=spf1 include:haku.example ~all",
        state: "ok",
        checked: "1h ago",
      },
    ],
  },
  {
    name: "mail.studio",
    instance: "support",
    state: "pending",
    records: [
      {
        type: "MX",
        name: "mail.studio",
        value: "10 mx.haku.example",
        state: "pending",
        checked: "now",
      },
    ],
  },
];

const people = ["ada", "bruno", "chloe", "dev", "elif", "farid", "grace", "hana", "ivan", "june"];
const sites = ["example.com", "acme.dev", "mail.studio"];

export const accounts = [
  { address: "hello@example.com", size: "1.2 GB", last: "3m ago" },
  { address: "billing@example.com", size: "240 MB", last: "1d ago" },
  { address: "support@mail.studio", size: "12 MB", last: "never" },
  // The rest exist so the list has more than one page.
  ...Array.from({ length: 29 }, (_, i) => ({
    address: `${people[i % people.length]}${i < people.length ? "" : i}@${sites[i % sites.length]}`,
    size: `${(((i * 37) % 900) + 20).toString()} MB`,
    last: ["2h ago", "5h ago", "1d ago", "3d ago", "1w ago"][i % 5],
  })),
];

/** Names offered when picking the domain of a new mail account. */
export const domainNames = [...domains.map((d) => d.name), "northwind.io", "studio.example"];

export const activity: { at: string; text: string; state: StatusMarkState }[] = [
  { at: "12:04", text: "Checking DKIM for example.com", state: "pending" },
  { at: "12:01", text: "DMARC record missing on example.com", state: "failing" },
  { at: "11:58", text: "hello@example.com signed in", state: "ok" },
  { at: "11:40", text: "acme.dev verified", state: "ok" },
  { at: "09:12", text: "Instance support created", state: "ok" },
];

const activityMore: typeof activity = [
  { at: "08:55", text: "support@mail.studio created", state: "ok" },
  { at: "08:30", text: "SPF record verified on acme.dev", state: "ok" },
  { at: "08:12", text: "Mail for unknown@example.com was rejected", state: "info" },
  { at: "07:40", text: "DKIM key rotated for acme.dev", state: "ok" },
  { at: "07:02", text: "billing@example.com changed its password", state: "info" },
  { at: "Tue", text: "mail.studio added", state: "ok" },
  { at: "Tue", text: "MX record not found on mail.studio", state: "failing" },
];
export const allActivity = [...activity, ...activityMore];

export const setupSteps = [
  { label: "Create an instance", done: true },
  { label: "Add a domain", done: true },
  { label: "Publish the DNS records", done: false },
  { label: "Create a mail account", done: true },
  { label: "Send a test message", done: false },
];

export const settings = [
  {
    group: "Mail",
    label: "Send DMARC reports",
    hint: "Daily aggregate reports to postmaster@example.com.",
    on: true,
  },
  {
    group: "Mail",
    label: "Accept mail for unknown addresses",
    hint: "Deliver to the catch-all account.",
    on: false,
  },
  {
    group: "Sign-in",
    label: "Sign in with GitHub",
    hint: "Set GITHUB_CLIENT_SECRET, then restart Haku.",
    on: false,
    disabled: true,
  },
];

export const MAILBOX = String.raw`
   ____________
  /           /|
 /  @  ----  / |
/___________/  |
|  _______  |  /
| |_______| | /
|___________|/`;

/** Mail received per day over the last 14 days. */
export const received14 = [
  812, 940, 880, 1020, 760, 410, 380, 905, 1100, 1042, 988, 1210, 1150, 1284,
];

export type RangeKey = "24h" | "7d" | "30d";

/** Deterministic pseudo-random series, so the charts look the same on every load. */
function series(length: number, base: number, spread: number, seed: number) {
  let x = seed;
  return Array.from({ length }, () => {
    x = (x * 1103515245 + 12345) % 2147483648;
    return Math.round(base + (x / 2147483648 - 0.5) * spread);
  });
}

/** The overview numbers for each time range. */
export const ranges: Record<
  RangeKey,
  { title: string; total: string; data: number[]; label: string; delta: string }
> = {
  "24h": {
    title: "Received today",
    total: "1,284",
    data: series(24, 54, 60, 7),
    label: "Mail received per hour, last 24 hours",
    delta: "+12% on yesterday",
  },
  "7d": {
    title: "Received this week",
    total: "7,812",
    data: received14.slice(-7),
    label: "Mail received per day, last 7 days",
    delta: "+4% on last week",
  },
  "30d": {
    title: "Received this month",
    total: "31,406",
    data: series(30, 1040, 500, 21),
    label: "Mail received per day, last 30 days",
    delta: "-2% on last month",
  },
};

/** The mail in the paged ledger of the components page. */
export const messages = Array.from({ length: 312 }, (_, i) => ({
  id: i + 1,
  from: `${people[i % people.length]}@${["northwind.io", "example.org", "studio.example"][i % 3]}`,
  subject: [
    "Invoice for March",
    "Re: DNS records",
    "Welcome to the team",
    "Your report is ready",
    "Meeting notes",
    "Quick question about billing",
  ][i % 6],
  at: `${String(23 - (i % 24)).padStart(2, "0")}:${String((i * 7) % 60).padStart(2, "0")}`,
}));
