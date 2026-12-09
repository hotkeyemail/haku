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

export const accounts = [
  { address: "hello@example.com", size: "1.2 GB", last: "3m ago" },
  { address: "billing@example.com", size: "240 MB", last: "1d ago" },
  { address: "support@mail.studio", size: "12 MB", last: "never" },
];

export const activity: { at: string; text: string; state: StatusMarkState }[] = [
  { at: "12:04", text: "Checking DKIM for example.com", state: "pending" },
  { at: "12:01", text: "DMARC record missing on example.com", state: "failing" },
  { at: "11:58", text: "hello@example.com signed in", state: "ok" },
  { at: "11:40", text: "acme.dev verified", state: "ok" },
  { at: "09:12", text: "Instance support created", state: "ok" },
];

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
