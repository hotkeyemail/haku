// PROTOTYPE — throwaway. The console as blocks in the instrument panel style (B).
import { useState } from "react";
import {
  RiAddLine,
  RiAlertLine,
  RiDeleteBinLine,
  RiFileCopyLine,
  RiGlobalLine,
  RiInboxLine,
  RiMailLine,
  RiRefreshLine,
  RiServerLine,
  RiSettings3Line,
} from "@remixicon/react";
import { Button } from "@haku/ui/components/button";
import { Card } from "@haku/ui/components/card";
import { Input } from "@haku/ui/components/input";
import {
  accounts,
  domains,
  Dot,
  MAILBOX,
  services,
  StateMark,
  stateColor,
} from "./prototype-shared";

const serviceIcons = { Edge: RiGlobalLine, Compute: RiServerLine, Worker: RiInboxLine } as const;

const tabs = [
  { key: "domains", name: "Domains", count: domains.length, icon: RiGlobalLine },
  { key: "accounts", name: "Mail accounts", count: accounts.length, icon: RiMailLine },
  { key: "settings", name: "Settings", count: 3, icon: RiSettings3Line },
] as const;
type Tab = (typeof tabs)[number]["key"];

function BlockSwitch({
  label,
  hint,
  initial,
  disabled = false,
}: {
  label: string;
  hint: string;
  initial: boolean;
  disabled?: boolean;
}) {
  const [on, setOn] = useState(initial);
  return (
    <div className="flex items-center justify-between gap-6 border-b border-border px-5 py-4 last:border-b-0">
      <div className="flex flex-col gap-1">
        <span className={disabled ? "text-muted-foreground" : ""}>{label}</span>
        <span className={`text-xs ${disabled ? "text-warning" : "text-muted-foreground"}`}>
          {hint}
        </span>
      </div>
      <button
        role="switch"
        aria-checked={on}
        disabled={disabled}
        onClick={() => setOn(!on)}
        className="grid h-8 w-24 shrink-0 grid-cols-2 border border-input text-xs focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:border-dashed disabled:opacity-50"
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

export function PanelBlocks() {
  const [tab, setTab] = useState<Tab>("domains");
  const [dom, setDom] = useState(0);
  const domain = domains[dom] ?? domains[0]!;

  return (
    <div className="mx-auto flex min-h-dvh max-w-6xl flex-col gap-8 bg-background p-8 text-sm text-foreground">
      {/* Header */}
      <header className="flex items-center gap-4">
        <span className="font-bold">haku.</span>
        <span className="text-muted-foreground">
          acme <span className="text-border">/</span> main
        </span>
        <span className="ml-auto">
          <Button>
            <RiAddLine data-icon="inline-start" />
            Add domain
          </Button>
        </span>
      </header>

      {/* Services + stats */}
      <div className="grid grid-cols-3 border border-border lit-edge">
        {services.map((s) => {
          const Icon = serviceIcons[s.name as keyof typeof serviceIcons];
          return (
            <div
              key={s.name}
              className="flex items-center gap-3 border-r border-border p-4 last:border-r-0"
            >
              <Icon className="size-5 text-muted-foreground" />
              <span>{s.name}</span>
              <span className="ml-auto flex items-center gap-2 text-xs text-muted-foreground">
                <StateMark state={s.state} word={false} />
                {s.detail}
              </span>
            </div>
          );
        })}
      </div>
      <div className="grid grid-cols-4 border border-border">
        {[
          ["Domains", "3", "1 needs attention"],
          ["Mail accounts", "3", "2 instances"],
          ["Received today", "1,284", "+12% on yesterday"],
          ["Storage", "1.4 GB", "of 10 GB"],
        ].map(([k, v, d]) => (
          <div key={k} className="flex flex-col gap-2 border-r border-border p-4 last:border-r-0">
            <span className="text-xs text-muted-foreground">{k}</span>
            <span className="text-2xl">{v}</span>
            <span className="text-xs text-muted-foreground">{d}</span>
          </div>
        ))}
      </div>

      {/* Notice */}
      <div className="flex items-center gap-4 border border-destructive/40 px-5 py-3">
        <RiAlertLine className="size-5 text-destructive" />
        <div className="flex flex-col gap-0.5">
          <span>example.com is missing its DMARC record</span>
          <span className="text-xs text-muted-foreground">
            Add the TXT record below at your DNS provider. Haku checks again every five minutes.
          </span>
        </div>
        <Button
          variant="bracket"
          className="ml-auto"
          onClick={() => (setTab("domains"), setDom(0))}
        >
          View records
        </Button>
      </div>

      {/* Index tabs */}
      <div role="tablist" className="grid grid-cols-3 border border-border">
        {tabs.map((t, k) => (
          <button
            key={t.key}
            role="tab"
            aria-selected={tab === t.key}
            onClick={() => setTab(t.key)}
            className={`relative flex items-center gap-4 border-r border-border p-4 text-left last:border-r-0 ${
              tab === t.key ? "bg-muted/60" : "text-muted-foreground hover:text-foreground"
            }`}
          >
            {tab === t.key && <span className="absolute inset-x-0 top-0 h-px bg-foreground" />}
            <span className="text-xs text-muted-foreground">{String(k + 1).padStart(2, "0")}</span>
            <t.icon className="size-4" />
            <span className="flex-1">{t.name}</span>
            <span className="text-xs text-muted-foreground">{t.count}</span>
          </button>
        ))}
      </div>

      {tab === "domains" && (
        <div className="grid grid-cols-[18rem_1fr] gap-6">
          <Card className="gap-0 self-start py-0">
            {domains.map((d, i) => (
              <button
                key={d.name}
                onClick={() => setDom(i)}
                className={`relative flex flex-col gap-1 border-b border-border px-5 py-4 text-left last:border-b-0 ${
                  i === dom ? "bg-muted/60" : "hover:bg-muted/30"
                }`}
              >
                <span
                  className={`absolute inset-y-0 left-0 w-px bg-current ${stateColor[d.state]}`}
                />
                <span>{d.name}</span>
                <span className="flex items-center gap-3 text-xs text-muted-foreground">
                  <StateMark state={d.state} />
                  {d.records.length} records
                </span>
              </button>
            ))}
          </Card>

          <div className="flex flex-col gap-4">
            <h2 className="kicker text-muted-foreground">{domain.name} · DNS records</h2>
            <Card className="gap-0 py-0">
              {domain.records.map((r) => (
                <div
                  key={r.type + r.name}
                  className="group relative grid grid-cols-[6rem_1fr_auto] items-center gap-6 border-b border-border px-5 py-4 last:border-b-0 hover:bg-muted/40"
                >
                  <span
                    className={`absolute inset-y-0 left-0 w-px bg-current ${stateColor[r.state]}`}
                  />
                  <div className="flex flex-col gap-1">
                    <span>{r.type}</span>
                    <StateMark state={r.state} />
                  </div>
                  <div className="flex min-w-0 flex-col gap-1">
                    <span>{r.name}</span>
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

            <h2 className="kicker mt-4 text-muted-foreground">Add a domain</h2>
            <Card className="gap-0 py-0">
              <div className="flex items-end gap-3 p-5">
                <label className="flex flex-1 flex-col gap-2">
                  <span className="text-xs text-muted-foreground">Domain</span>
                  <Input placeholder="example.org" />
                </label>
                <label className="flex w-40 flex-col gap-2">
                  <span className="text-xs text-muted-foreground">Instance</span>
                  <Input defaultValue="main" />
                </label>
                <Button>Add domain</Button>
              </div>
            </Card>
          </div>
        </div>
      )}

      {tab === "accounts" && (
        <Card className="gap-0 py-0">
          <div className="grid grid-cols-[1fr_8rem_6rem_8rem_auto] gap-6 border-b border-border px-5 py-3 text-xs text-muted-foreground">
            <span>Address</span>
            <span>Instance</span>
            <span>Size</span>
            <span>Last sign-in</span>
            <span className="w-[6.5rem]" />
          </div>
          {accounts.map((a) => (
            <div
              key={a.address}
              className="group grid grid-cols-[1fr_8rem_6rem_8rem_auto] items-center gap-6 border-b border-border px-5 py-3 last:border-b-0 hover:bg-muted/40"
            >
              <span className="flex items-center gap-3">
                <Dot state={a.last === "never" ? "pending" : "ok"} />
                {a.address}
              </span>
              <span className="text-muted-foreground">{a.instance}</span>
              <span className="text-muted-foreground">{a.size}</span>
              <span className="text-muted-foreground">{a.last}</span>
              <div className="flex gap-1 opacity-40 group-hover:opacity-100">
                <Button variant="outline" size="icon-sm" aria-label="Copy address">
                  <RiFileCopyLine />
                </Button>
                <Button variant="destructive" size="icon-sm" aria-label="Delete">
                  <RiDeleteBinLine />
                </Button>
              </div>
            </div>
          ))}
          <div className="flex items-center gap-8 border-t border-dashed border-border p-6">
            <pre aria-hidden className="text-xs leading-tight text-muted-foreground select-none">
              {MAILBOX}
            </pre>
            <div className="flex flex-col gap-2">
              <span>Instance support has one mail account</span>
              <span className="text-xs text-muted-foreground">
                Create more to receive mail at mail.studio.
              </span>
              <Button variant="bracket" className="mt-2 self-start">
                Create mail account
              </Button>
            </div>
          </div>
        </Card>
      )}

      {tab === "settings" && (
        <Card className="gap-0 py-0">
          <BlockSwitch
            label="Send DMARC reports"
            hint="Daily aggregate reports to postmaster@example.com."
            initial
          />
          <BlockSwitch
            label="Accept mail for unknown addresses"
            hint="Deliver to the catch-all account."
            initial={false}
          />
          <BlockSwitch
            label="Sign in with GitHub"
            hint="Disabled: set GITHUB_CLIENT_SECRET, then restart."
            initial={false}
            disabled
          />
        </Card>
      )}
    </div>
  );
}
