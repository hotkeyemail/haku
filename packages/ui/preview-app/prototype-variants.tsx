// PROTOTYPE — throwaway. Not part of @haku/ui.
// Question: what should switches, tabs, the records table (status + row actions),
// separators and ASCII detailing look like in Haku, and how far should uppercase go?
// Three structurally different variants, switchable via ?variant=A|B|C, plus
// five uppercase systems via ?case=1..5. Winners get rewritten into src/components.
import { useEffect, useState, type ReactNode } from "react";
import {
  RiArrowLeftSLine,
  RiArrowRightSLine,
  RiCheckLine,
  RiDeleteBinLine,
  RiFileCopyLine,
  RiGlobalLine,
  RiInboxLine,
  RiMailLine,
  RiRefreshLine,
  RiServerLine,
  RiShieldCheckLine,
  RiTerminalBoxLine,
} from "@remixicon/react";
import { Button } from "@haku/ui/components/button";
import { Card } from "@haku/ui/components/card";

type State = "ok" | "pending" | "failing";
type Rec = { type: string; name: string; value: string; state: State; checked: string };

const records: Rec[] = [
  { type: "MX", name: "example.com", value: "10 mx.haku.example", state: "ok", checked: "2m ago" },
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
    checked: "checking",
  },
  { type: "TXT", name: "_dmarc", value: "v=DMARC1; p=none", state: "failing", checked: "5m ago" },
];

const stateColor: Record<State, string> = {
  ok: "text-success",
  pending: "text-warning",
  failing: "text-destructive",
};
const stateWord: Record<State, string> = {
  ok: "Verified",
  pending: "Checking",
  failing: "Missing",
};

const HAKU = String.raw`
 _           _
| |__   __ _| | ___   _
| '_ \ / _' | |/ / | | |
| | | | (_| |   <| |_| |
|_| |_|\__,_|_|\_\\__,_|.`;

const MAILBOX = String.raw`
   ____________
  /           /|
 /  @  ----  / |
/___________/  |
|  _______  |  /
| |_______| | /
|___________|/`;

const SPIN = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

function useTick(ms: number) {
  const [n, setN] = useState(0);
  useEffect(() => {
    if (window.matchMedia("(prefers-reduced-motion: reduce)").matches) return;
    const id = setInterval(() => setN((x) => x + 1), ms);
    return () => clearInterval(id);
  }, [ms]);
  return n;
}

function Spinner() {
  const n = useTick(90);
  return <span className="text-warning">{SPIN[n % SPIN.length]}</span>;
}

function Dot({ state }: { state: State }) {
  return <span className={`inline-block size-2 status-glow bg-current ${stateColor[state]}`} />;
}

function Kicker({ children }: { children: ReactNode }) {
  return <h2 className="kicker text-muted-foreground">{children}</h2>;
}

/* ───────────────────────────── Variant A: Terminal ───────────────────────────── */

function AsciiSwitch({ label }: { label: string }) {
  const [on, setOn] = useState(true);
  return (
    <button
      role="switch"
      aria-checked={on}
      onClick={() => setOn(!on)}
      className="group flex items-center gap-3 text-sm focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
    >
      <span className="text-muted-foreground group-hover:text-foreground">
        [
        <span className={on ? "text-success" : "text-muted-foreground"}>
          {on ? "■■ on " : " off ■"}
        </span>
        ]
      </span>
      {label}
    </button>
  );
}

function AsciiTabs({ tabs }: { tabs: string[] }) {
  const [i, setI] = useState(0);
  return (
    <div className="flex flex-col">
      <div role="tablist" className="flex gap-1 text-sm">
        {tabs.map((t, k) => (
          <button
            key={t}
            role="tab"
            aria-selected={k === i}
            onClick={() => setI(k)}
            className={`label px-2 py-1 ${k === i ? "text-foreground" : "text-muted-foreground hover:text-foreground"}`}
          >
            {k === i ? `[ ${t} ]` : `  ${t}  `}
          </button>
        ))}
      </div>
      <pre aria-hidden className="overflow-hidden text-xs leading-none text-border select-none">
        {"─".repeat(240)}
      </pre>
    </div>
  );
}

function VariantA() {
  const tick = useTick(1600);
  return (
    <div className="flex flex-col gap-10">
      <div className="flex items-end justify-between gap-6">
        <pre aria-hidden className="text-xs leading-tight text-muted-foreground select-none">
          {HAKU}
        </pre>
        <pre className="text-right text-xs leading-relaxed text-muted-foreground">
          {`edge     `}
          <span className="text-success">● up</span>
          {`\ncompute  `}
          <span className="text-success">● up</span>
          {`\nworker   `}
          <span className="text-warning">{tick % 2 ? "◐" : "◑"} sync</span>
        </pre>
      </div>

      <section className="flex flex-col gap-4">
        <Kicker>Switch</Kicker>
        <AsciiSwitch label="Send DMARC reports" />
        <AsciiSwitch label="Accept mail for unknown addresses" />
      </section>

      <section className="flex flex-col gap-4">
        <Kicker>Tabs and records</Kicker>
        <AsciiTabs tabs={["DNS records", "Mail accounts", "Settings"]} />
        <div className="text-sm">
          <div className="label grid grid-cols-[2rem_5rem_11rem_1fr_9rem_auto] gap-4 px-2 pb-2 text-muted-foreground">
            <span />
            <span>Type</span>
            <span>Name</span>
            <span>Value</span>
            <span>Checked</span>
            <span />
          </div>
          {records.map((r) => (
            <div
              key={r.name + r.type}
              className="group grid grid-cols-[2rem_5rem_11rem_1fr_9rem_auto] items-center gap-4 border-t border-dashed border-border px-2 py-3 hover:bg-muted/40"
            >
              <span className={stateColor[r.state]}>
                {r.state === "pending" ? <Spinner /> : r.state === "ok" ? "✓" : "✕"}
              </span>
              <span>{r.type}</span>
              <span>{r.name}</span>
              <span className="truncate text-muted-foreground">{r.value}</span>
              <span className="text-muted-foreground">{r.checked}</span>
              <span className="flex gap-3 text-muted-foreground opacity-0 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
                <button className="hover:text-foreground">[copy]</button>
                <button className="hover:text-foreground">[recheck]</button>
                <button className="hover:text-destructive">[x]</button>
              </span>
            </div>
          ))}
          <pre className="border-t border-dashed border-border px-2 pt-3 text-xs text-muted-foreground">
            {`2 verified · 1 checking · 1 missing      last full check ${tick % 2 ? "11:02:07" : "11:02:08"}`}
          </pre>
        </div>
      </section>

      <section className="flex flex-col gap-4">
        <Kicker>Separators</Kicker>
        <div className="flex items-center gap-4 text-sm text-muted-foreground">
          <span>example.com</span>
          <span aria-hidden className="text-border">
            │
          </span>
          <span>3 accounts</span>
          <span aria-hidden className="text-border">
            │
          </span>
          <span>eu-west</span>
        </div>
        <pre aria-hidden className="overflow-hidden text-xs text-border select-none">
          {"┄".repeat(240)}
        </pre>
        <pre aria-hidden className="overflow-hidden text-xs text-muted-foreground select-none">
          {"──── "}
          <span className="label">Danger zone</span>
          {" " + "─".repeat(240)}
        </pre>
      </section>
    </div>
  );
}

/* ─────────────────────────── Variant B: Instrument panel ─────────────────────────── */

function BlockSwitch({ label, hint }: { label: string; hint: string }) {
  const [on, setOn] = useState(true);
  return (
    <div className="flex items-center justify-between gap-6 border border-border p-4">
      <div className="flex flex-col gap-1">
        <span className="text-sm">{label}</span>
        <span className="text-xs text-muted-foreground">{hint}</span>
      </div>
      <button
        role="switch"
        aria-checked={on}
        onClick={() => setOn(!on)}
        className="label grid h-8 w-24 grid-cols-2 border border-input text-[0.7rem] focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring"
      >
        <span
          className={`grid place-items-center ${!on ? "bg-muted text-foreground" : "text-muted-foreground"}`}
        >
          Off
        </span>
        <span
          className={`grid place-items-center ${on ? "bg-primary text-primary-foreground" : "text-muted-foreground"}`}
        >
          On
        </span>
      </button>
    </div>
  );
}

function IndexTabs({ tabs }: { tabs: { name: string; count: number }[] }) {
  const [i, setI] = useState(0);
  return (
    <div role="tablist" className="grid grid-cols-3 border border-border">
      {tabs.map((t, k) => (
        <button
          key={t.name}
          role="tab"
          aria-selected={k === i}
          onClick={() => setI(k)}
          className={`relative flex flex-col items-start gap-2 border-r border-border p-4 text-left last:border-r-0 ${
            k === i ? "bg-muted/60" : "text-muted-foreground hover:text-foreground"
          }`}
        >
          {k === i && <span className="absolute inset-x-0 top-0 h-px bg-foreground" />}
          <span className="text-xs text-muted-foreground">{String(k + 1).padStart(2, "0")}</span>
          <span className="label text-sm">{t.name}</span>
          <span className="text-xs text-muted-foreground">{t.count} items</span>
        </button>
      ))}
    </div>
  );
}

function VariantB() {
  return (
    <div className="flex flex-col gap-10">
      <div className="grid grid-cols-3 border border-border">
        {[
          { icon: RiGlobalLine, name: "Edge", v: "up", s: "ok" as State },
          { icon: RiServerLine, name: "Compute", v: "up", s: "ok" as State },
          { icon: RiInboxLine, name: "Worker", v: "syncing", s: "pending" as State },
        ].map(({ icon: Icon, name, v, s }) => (
          <div
            key={name}
            className="flex items-center gap-3 border-r border-border p-4 last:border-r-0"
          >
            <Icon className="size-5 text-muted-foreground" />
            <span className="label text-sm">{name}</span>
            <span className="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
              <Dot state={s} />
              {v}
            </span>
          </div>
        ))}
      </div>

      <section className="flex flex-col gap-4">
        <Kicker>Switch</Kicker>
        <BlockSwitch
          label="Send DMARC reports"
          hint="Daily aggregate reports to postmaster@example.com."
        />
      </section>

      <section className="flex flex-col gap-4">
        <Kicker>Tabs and records</Kicker>
        <IndexTabs
          tabs={[
            { name: "DNS records", count: 4 },
            { name: "Mail accounts", count: 3 },
            { name: "Settings", count: 6 },
          ]}
        />
        <Card className="gap-0 py-0">
          {records.map((r) => (
            <div
              key={r.name + r.type}
              className="group relative grid grid-cols-[6rem_1fr_auto] items-center gap-6 border-b border-border px-5 py-4 last:border-b-0 hover:bg-muted/40"
            >
              <span
                className={`absolute inset-y-0 left-0 w-px bg-current ${stateColor[r.state]}`}
              />
              <div className="flex flex-col gap-1">
                <span className="text-sm">{r.type}</span>
                <span className={`flex items-center gap-2 text-xs ${stateColor[r.state]}`}>
                  <Dot state={r.state} />
                  {stateWord[r.state]}
                </span>
              </div>
              <div className="flex min-w-0 flex-col gap-1">
                <span className="text-sm">{r.name}</span>
                <span className="truncate text-xs text-muted-foreground">
                  {r.value}
                  <span className="text-border"> ·········· </span>
                  {r.checked}
                </span>
              </div>
              <div className="flex gap-1 opacity-40 transition-opacity group-hover:opacity-100 group-focus-within:opacity-100">
                <Button variant="outline" size="icon-sm" aria-label="Copy value">
                  <RiFileCopyLine />
                </Button>
                <Button variant="outline" size="icon-sm" aria-label="Check again">
                  <RiRefreshLine />
                </Button>
                <Button variant="destructive" size="icon-sm" aria-label="Remove">
                  <RiDeleteBinLine />
                </Button>
              </div>
            </div>
          ))}
        </Card>
      </section>

      <section className="flex flex-col gap-4">
        <Kicker>Separators</Kicker>
        <div className="flex items-center gap-3">
          <span className="h-px flex-1 bg-[repeating-linear-gradient(90deg,var(--border)_0_6px,transparent_6px_10px)]" />
          <span className="label text-xs text-muted-foreground">Danger zone</span>
          <span className="h-px flex-1 bg-[repeating-linear-gradient(90deg,var(--border)_0_6px,transparent_6px_10px)]" />
        </div>
        <div className="flex h-9 items-center border border-border text-sm">
          {["example.com", "3 accounts", "eu-west"].map((t) => (
            <span
              key={t}
              className="flex h-full items-center border-r border-border px-4 last:border-r-0 text-muted-foreground"
            >
              {t}
            </span>
          ))}
        </div>
      </section>
    </div>
  );
}

/* ─────────────────────────────── Variant C: Ledger ─────────────────────────────── */

function ParenSwitch({ label }: { label: string }) {
  const [on, setOn] = useState(false);
  return (
    <label className="flex cursor-pointer items-center gap-3 text-sm">
      <input type="checkbox" className="peer sr-only" checked={on} onChange={() => setOn(!on)} />
      <span className="text-muted-foreground peer-focus-visible:outline-2 peer-focus-visible:outline-ring">
        (<span className={on ? "text-foreground" : "text-transparent"}>•</span>)
      </span>
      <span className={on ? "" : "text-muted-foreground"}>{label}</span>
      <span className="text-xs text-muted-foreground">{on ? "— on" : "— off"}</span>
    </label>
  );
}

function PathTabs({ tabs }: { tabs: string[] }) {
  const [i, setI] = useState(0);
  return (
    <div role="tablist" className="flex items-center gap-2 text-sm">
      <RiTerminalBoxLine className="size-4 text-muted-foreground" />
      <span className="text-muted-foreground">example.com /</span>
      {tabs.map((t, k) => (
        <button
          key={t}
          role="tab"
          aria-selected={k === i}
          onClick={() => setI(k)}
          className={`label ${k === i ? "text-foreground underline decoration-dotted underline-offset-4" : "text-muted-foreground hover:text-foreground"}`}
        >
          {t}
          {k < tabs.length - 1 && <span className="ml-2 text-border">·</span>}
        </button>
      ))}
    </div>
  );
}

function VariantC() {
  const [open, setOpen] = useState<string | null>("_dmarc");
  return (
    <div className="flex flex-col gap-10">
      <div className="flex items-center gap-8">
        <pre aria-hidden className="text-xs leading-tight text-muted-foreground select-none">
          {MAILBOX}
        </pre>
        <div className="flex flex-col gap-2 text-sm">
          <span className="flex items-center gap-2">
            <RiMailLine className="size-4" /> example.com
          </span>
          <span className="text-xs text-muted-foreground">
            2 of 4 records verified. Add the missing DMARC record.
          </span>
        </div>
      </div>

      <section className="flex flex-col gap-4">
        <Kicker>Switch</Kicker>
        <ParenSwitch label="Send DMARC reports" />
        <ParenSwitch label="Accept mail for unknown addresses" />
      </section>

      <section className="flex flex-col gap-4">
        <Kicker>Tabs and records</Kicker>
        <PathTabs tabs={["records", "accounts", "settings"]} />
        <div className="text-sm">
          <div className="text-muted-foreground">example.com</div>
          {records.map((r, k) => {
            const last = k === records.length - 1;
            const id = r.name + r.type;
            return (
              <div key={id}>
                <button
                  onClick={() => setOpen(open === id ? null : id)}
                  className="group flex w-full items-center gap-3 py-1.5 text-left hover:text-foreground"
                >
                  <span className="text-border">{last ? "└──" : "├──"}</span>
                  <span className="w-14">{r.type}</span>
                  <span className="w-44">{r.name}</span>
                  <span className={`flex items-center gap-2 ${stateColor[r.state]}`}>
                    {r.state === "pending" ? <Spinner /> : <Dot state={r.state} />}
                    <span className="text-xs">{stateWord[r.state].toLowerCase()}</span>
                  </span>
                  <span className="ml-auto text-muted-foreground opacity-0 group-hover:opacity-100">
                    {open === id ? "▾" : "▸"}
                  </span>
                </button>
                {open === id && (
                  <div className="flex items-center gap-4 py-2 pl-6 text-xs text-muted-foreground">
                    <span className="text-border">{last ? "    " : "│   "}</span>
                    <code className="border border-dashed border-border px-2 py-1 text-foreground">
                      {r.value}
                    </code>
                    <button className="flex items-center gap-1 hover:text-foreground">
                      <RiFileCopyLine className="size-3.5" /> copy
                    </button>
                    <button className="flex items-center gap-1 hover:text-foreground">
                      <RiRefreshLine className="size-3.5" /> check again
                    </button>
                    <button className="flex items-center gap-1 hover:text-destructive">
                      <RiDeleteBinLine className="size-3.5" /> remove
                    </button>
                  </div>
                )}
              </div>
            );
          })}
        </div>
      </section>

      <section className="flex flex-col gap-4">
        <Kicker>Separators</Kicker>
        <div className="text-center text-xs tracking-[1em] text-border select-none">· · · · ·</div>
        <div className="flex items-center gap-3 text-sm text-muted-foreground">
          <RiShieldCheckLine className="size-4" /> DKIM
          <span className="text-border">/</span>
          <RiCheckLine className="size-4 text-success" /> SPF
          <span className="text-border">/</span>
          <span className="text-destructive">✕</span> DMARC
        </div>
      </section>
    </div>
  );
}

/* ─────────────────────────────── Switcher ─────────────────────────────── */

export const variants = { A: VariantA, B: VariantB, C: VariantC } as const;
const variantNames = { A: "Terminal", B: "Instrument panel", C: "Ledger" } as const;
const cases = {
  "1": "Buttons only",
  "2": "Buttons and labels",
  "3": "Tiny caps meta",
  "4": "Lowercase terminal",
  "5": "Headings only",
} as const;
type V = keyof typeof variants;
type C = keyof typeof cases;

function param<T extends string>(name: string, allowed: readonly T[], fallback: T): T {
  const v = new URLSearchParams(location.search).get(name);
  return allowed.includes(v as T) ? (v as T) : fallback;
}

export function usePrototype() {
  const vKeys = Object.keys(variants) as V[];
  const cKeys = Object.keys(cases) as C[];
  const [v, setV] = useState<V>(() => param("variant", vKeys, "A"));
  const [c, setC] = useState<C>(() => param("case", cKeys, "2"));

  useEffect(() => {
    const url = new URL(location.href);
    url.searchParams.set("variant", v);
    url.searchParams.set("case", c);
    history.replaceState(null, "", url);
    document.documentElement.dataset.case = c;
  }, [v, c]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      const t = e.target as HTMLElement;
      if (t.closest("input, textarea, [contenteditable]")) return;
      const step = (keys: string[], cur: string, d: number) =>
        keys[(keys.indexOf(cur) + d + keys.length) % keys.length];
      if (e.key === "ArrowRight") setV((x) => step(vKeys, x, 1) as V);
      if (e.key === "ArrowLeft") setV((x) => step(vKeys, x, -1) as V);
      if (e.key === "ArrowUp") setC((x) => step(cKeys, x, -1) as C);
      if (e.key === "ArrowDown") setC((x) => step(cKeys, x, 1) as C);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, []);

  const step = <T extends string>(keys: T[], cur: T, d: number) =>
    keys[(keys.indexOf(cur) + d + keys.length) % keys.length] as T;

  const bar = import.meta.env.PROD ? null : (
    <div className="fixed bottom-4 left-1/2 z-50 flex -translate-x-1/2 items-center gap-1 bg-foreground px-2 py-1.5 text-xs text-background shadow-2xl [text-transform:none] [letter-spacing:0]">
      <button
        aria-label="Previous variant"
        onClick={() => setV(step(vKeys, v, -1))}
        className="p-1"
      >
        <RiArrowLeftSLine className="size-4" />
      </button>
      <span className="w-44 text-center">
        {v} · {variantNames[v]}
      </span>
      <button aria-label="Next variant" onClick={() => setV(step(vKeys, v, 1))} className="p-1">
        <RiArrowRightSLine className="size-4" />
      </button>
      <span className="mx-2 h-4 w-px bg-background/30" />
      <button aria-label="Previous case" onClick={() => setC(step(cKeys, c, -1))} className="p-1">
        <RiArrowLeftSLine className="size-4" />
      </button>
      <span className="w-48 text-center">
        case {c} · {cases[c]}
      </span>
      <button aria-label="Next case" onClick={() => setC(step(cKeys, c, 1))} className="p-1">
        <RiArrowRightSLine className="size-4" />
      </button>
    </div>
  );

  return { Variant: variants[v], bar };
}
