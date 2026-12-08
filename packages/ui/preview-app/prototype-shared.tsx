// PROTOTYPE — throwaway. Shared fake data and helpers for the block prototypes.
import { useEffect, useState } from "react";

export type State = "ok" | "pending" | "failing";

export const stateColor: Record<State, string> = {
  ok: "text-success",
  pending: "text-warning",
  failing: "text-destructive",
};
export const stateWord: Record<State, string> = {
  ok: "Verified",
  pending: "Checking",
  failing: "Missing",
};

export type DnsRecord = {
  type: string;
  name: string;
  value: string;
  state: State;
  checked: string;
};
export type Domain = { name: string; instance: string; state: State; records: DnsRecord[] };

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
  { address: "hello@example.com", instance: "main", size: "1.2 GB", last: "3m ago" },
  { address: "billing@example.com", instance: "main", size: "240 MB", last: "1d ago" },
  { address: "support@mail.studio", instance: "support", size: "12 MB", last: "never" },
];

export const MAILBOX = String.raw`
   ____________
  /           /|
 /  @  ----  / |
/___________/  |
|  _______  |  /
| |_______| | /
|___________|/`;

export const SPIN = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

export function useTick(ms: number) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const id = setInterval(() => setN((x) => x + 1), ms);
    return () => clearInterval(id);
  }, [ms]);
  return n;
}

export function Spinner() {
  const n = useTick(90);
  return <span className="text-warning">{SPIN[n % SPIN.length]}</span>;
}

export function Dot({ state }: { state: State }) {
  return (
    <span className={`inline-block size-2 shrink-0 status-glow bg-current ${stateColor[state]}`} />
  );
}

export function StateMark({ state, word = true }: { state: State; word?: boolean }) {
  return (
    <span className={`flex items-center gap-2 text-xs ${stateColor[state]}`}>
      {state === "pending" ? <Spinner /> : <Dot state={state} />}
      {word && stateWord[state]}
    </span>
  );
}

export function isTyping(e: KeyboardEvent) {
  return (e.target as HTMLElement).closest("input, textarea, select, [contenteditable]") !== null;
}

export const activity: { at: string; text: string; state: State }[] = [
  { at: "12:04", text: "Checking DKIM for example.com", state: "pending" },
  { at: "12:01", text: "DMARC record missing on example.com", state: "failing" },
  { at: "11:58", text: "hello@example.com signed in from 84.12.x.x", state: "ok" },
  { at: "11:40", text: "acme.dev verified", state: "ok" },
  { at: "09:12", text: "Instance support created", state: "ok" },
];

export const setupSteps: { label: string; done: boolean }[] = [
  { label: "Create an instance", done: true },
  { label: "Add a domain", done: true },
  { label: "Publish the DNS records", done: false },
  { label: "Create a mail account", done: true },
  { label: "Send a test message", done: false },
];

export const settingsRows = [
  {
    label: "Send DMARC reports",
    hint: "Daily aggregate reports to postmaster@example.com.",
    on: true,
  },
  {
    label: "Accept mail for unknown addresses",
    hint: "Deliver to the catch-all account.",
    on: false,
  },
  {
    label: "Sign in with GitHub",
    hint: "Set GITHUB_CLIENT_SECRET, then restart Haku.",
    on: false,
    disabled: true,
  },
] as const;

export function asciiBar(done: number, total: number, width = 20) {
  const n = Math.round((done / total) * width);
  return "█".repeat(n) + "░".repeat(width - n);
}

export function countStates(states: State[]) {
  return {
    ok: states.filter((s) => s === "ok").length,
    pending: states.filter((s) => s === "pending").length,
    failing: states.filter((s) => s === "failing").length,
  };
}
