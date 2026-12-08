// PROTOTYPE — throwaway. The mix: the panel's layout (sidebar, page headers, tables, cards, dialogs)
// dressed in the keyboard ledger's details (› caret, text progress bar, [x] steps, braille spinner,
// key hints, ⌘K command menu, ASCII empty state).
import { useEffect, useState } from "react";
import {
  RiAddLine,
  RiAlertLine,
  RiArrowRightSLine,
  RiDeleteBinLine,
  RiFileCopyLine,
  RiRefreshLine,
  RiSearchLine,
} from "@remixicon/react";
import { toast } from "sonner";
import { Button } from "@haku/ui/components/button";
import { Card } from "@haku/ui/components/card";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@haku/ui/components/dialog";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@haku/ui/components/field";
import { Input } from "@haku/ui/components/input";
import { Kbd, KbdGroup } from "@haku/ui/components/kbd";
import { Toaster } from "@haku/ui/components/sonner";
import { CommandMenu, nav, type View } from "./prototype-blocks-keyboard";
import { BlockSwitch, PageHeader, Section } from "./prototype-blocks-panel";
import {
  accounts,
  activity,
  asciiBar,
  countStates,
  domains,
  isTyping,
  MAILBOX,
  settingsRows,
  setupSteps,
  Spinner,
  StateMark,
  stateColor,
} from "./prototype-shared";

const Sep = () => <span className="text-border">/</span>;

function Hints({ keys }: { keys: [string, string][] }) {
  return (
    <div className="flex gap-5 text-xs text-muted-foreground">
      {keys.map(([k, label]) => (
        <span key={k} className="flex items-center gap-2">
          <Kbd>{k}</Kbd> {label}
        </span>
      ))}
    </div>
  );
}

/** Table with a header row and a › caret on the selected row. */
function Ledger({
  cols,
  head,
  rows,
  selected,
  onSelect,
  onOpen,
}: {
  cols: string;
  head: string[];
  rows: { key: string; cells: React.ReactNode[]; bar?: string; actions?: React.ReactNode }[];
  selected?: number;
  onSelect?: (i: number) => void;
  onOpen?: (i: number) => void;
}) {
  return (
    <Card className="gap-0 py-0" role="grid">
      <div
        className={`grid items-center gap-4 border-b border-border px-5 py-2.5 text-xs text-muted-foreground uppercase ${cols}`}
      >
        <span />
        {head.map((h, i) => (
          <span key={i}>{h}</span>
        ))}
      </div>
      {rows.map((r, i) => (
        <div
          key={r.key}
          role="row"
          aria-selected={i === selected}
          onMouseEnter={() => onSelect?.(i)}
          onClick={() => onOpen?.(i)}
          className={`group relative grid items-center gap-4 border-b border-border px-5 py-3 last:border-b-0 ${cols} ${
            onOpen ? "cursor-pointer" : ""
          } ${i === selected ? "bg-muted/50" : ""}`}
        >
          {r.bar && <span className={`absolute inset-y-0 left-0 w-px bg-current ${r.bar}`} />}
          <span className="text-muted-foreground">{i === selected ? "›" : ""}</span>
          {r.cells.map((c, j) => (
            <span key={j} className="min-w-0 truncate">
              {c}
            </span>
          ))}
          {r.actions}
        </div>
      ))}
    </Card>
  );
}

export function MixBlocks() {
  const [view, setView] = useState<View>("overview");
  const [sel, setSel] = useState(0);
  const [dom, setDom] = useState<number | null>(null);
  const [menu, setMenu] = useState(false);
  const [adding, setAdding] = useState(false);
  const [toggles, setToggles] = useState<boolean[]>(settingsRows.map((s) => s.on));

  const go = (v: View) => {
    setView(v);
    setDom(null);
    setSel(0);
  };
  const domain = dom === null ? null : domains[dom];
  const done = setupSteps.filter((s) => s.done).length;

  // Ordinary keys: ⌘K menu, ↑ ↓ move, Enter open, Esc back.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "k") {
        e.preventDefault();
        setMenu((m) => !m);
        return;
      }
      if (isTyping(e) || menu || adding) return;
      const len =
        view === "domains" && dom === null
          ? domains.length
          : view === "accounts"
            ? accounts.length
            : 0;
      const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
      if (d && len) {
        e.preventDefault();
        setSel((x) => Math.max(0, Math.min(len - 1, x + d)));
      }
      if (e.key === "Enter" && view === "domains" && dom === null) setDom(sel);
      if (e.key === "Escape" && dom !== null) setDom(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, dom, sel, menu, adding]);

  return (
    <>
      <Toaster theme="system" position="bottom-left" />
      <div className="grid min-h-dvh grid-cols-[16rem_1fr] bg-background text-sm text-foreground">
        {/* Sidebar */}
        <aside className="flex flex-col gap-5 border-r border-border p-4">
          <span className="px-2 pt-1 font-bold">haku.</span>

          <button className="flex items-center gap-3 border border-border p-3 text-left hover:border-input">
            <span className="grid size-8 place-items-center border border-input text-xs">M</span>
            <span className="flex flex-1 flex-col">
              <span>main</span>
              <span className="text-xs text-muted-foreground">acme · instance</span>
            </span>
            <RiArrowRightSLine className="size-4 rotate-90 text-muted-foreground" />
          </button>

          <button
            onClick={() => setMenu(true)}
            className="flex items-center gap-3 border border-border px-3 py-2 text-muted-foreground hover:border-input"
          >
            <RiSearchLine className="size-4" />
            <span className="flex-1 text-left whitespace-nowrap">Search</span>
            <KbdGroup>
              <Kbd>⌘</Kbd>
              <Kbd>K</Kbd>
            </KbdGroup>
          </button>

          <nav className="flex flex-col gap-0.5">
            {nav.map((n) => (
              <button
                key={n.key}
                onClick={() => go(n.key)}
                aria-current={view === n.key ? "page" : undefined}
                className={`flex items-center gap-3 px-3 py-2 text-left ${
                  view === n.key
                    ? "bg-muted/60 text-foreground"
                    : "text-muted-foreground hover:text-foreground"
                }`}
              >
                <span className="w-2">{view === n.key ? "›" : ""}</span>
                <n.icon className="size-4" />
                <span className="flex-1">{n.label}</span>
                {n.count !== undefined && <span className="text-xs">{n.count}</span>}
              </button>
            ))}
          </nav>

          <div className="mt-auto flex items-center gap-3 border-t border-border px-2 pt-4 text-xs text-muted-foreground">
            <span className="grid size-7 place-items-center border border-input text-foreground">
              P
            </span>
            <span className="flex-1">you@acme.com</span>
          </div>
        </aside>

        <main className="mx-auto flex w-full max-w-4xl flex-col gap-10 px-10 py-8">
          {view === "overview" && (
            <>
              <PageHeader
                crumbs={[{ label: "main" }, { label: "Overview" }]}
                title="Overview"
                description="How instance main is doing, and what still needs your attention."
              />

              <div className="flex items-center gap-4 border border-destructive/40 px-5 py-4">
                <RiAlertLine className="size-5 shrink-0 text-destructive" />
                <div className="flex flex-col gap-1">
                  <span>example.com is missing its DMARC record</span>
                  <span className="text-xs text-muted-foreground">
                    Mail from this domain may land in spam until you add it.
                  </span>
                </div>
                <Button
                  variant="bracket"
                  className="ml-auto"
                  onClick={() => (setView("domains"), setDom(0))}
                >
                  Fix it
                </Button>
              </div>

              <div className="grid grid-cols-3 gap-4">
                {[
                  ["Received today", "1,284", "+12% on yesterday"],
                  ["Mail accounts", "3", "1 never signed in"],
                  ["Storage", "1.4 GB", asciiBar(1.4, 10, 14) + " of 10 GB"],
                ].map(([k, v, d]) => (
                  <Card key={k} className="gap-2 px-5 py-5">
                    <span className="text-xs text-muted-foreground">{k}</span>
                    <span className="text-2xl">{v}</span>
                    <span className="text-xs text-muted-foreground">{d}</span>
                  </Card>
                ))}
              </div>

              <div className="grid grid-cols-2 gap-8">
                <Section title="Setup" description={`${done} of ${setupSteps.length} steps done`}>
                  <Card className="gap-4 px-5 py-5">
                    <span className="text-xs text-muted-foreground">
                      {asciiBar(done, setupSteps.length, 28)}
                    </span>
                    <ul className="flex flex-col gap-2.5">
                      {setupSteps.map((s) => (
                        <li key={s.label} className="flex items-center gap-3">
                          <span className="text-muted-foreground">[{s.done ? "x" : " "}]</span>
                          <span className={s.done ? "text-muted-foreground line-through" : ""}>
                            {s.label}
                          </span>
                          {!s.done && <span className="ml-auto text-xs text-warning">to do</span>}
                        </li>
                      ))}
                    </ul>
                  </Card>
                </Section>
                <Section title="Activity" description="The last few things that happened">
                  <Card className="gap-0 py-0">
                    {activity.map((a) => (
                      <div
                        key={a.at + a.text}
                        className="grid grid-cols-[3rem_1rem_1fr] items-center gap-3 border-b border-border px-5 py-3 last:border-b-0"
                      >
                        <span className="text-xs text-muted-foreground">{a.at}</span>
                        <StateMark state={a.state} word={false} />
                        <span
                          className={`truncate ${a.state === "failing" ? "text-destructive" : ""}`}
                        >
                          {a.text}
                        </span>
                      </div>
                    ))}
                  </Card>
                </Section>
              </div>
            </>
          )}

          {view === "domains" && !domain && (
            <>
              <PageHeader
                crumbs={[{ label: "main" }, { label: "Domains" }]}
                title="Domains"
                description="Domains this instance receives mail for. Each one needs its DNS records published."
                action={
                  <Button onClick={() => setAdding(true)}>
                    <RiAddLine data-icon="inline-start" />
                    Add domain
                  </Button>
                }
              />
              <Ledger
                cols="grid-cols-[0.75rem_1fr_9rem_6rem_6rem_1rem]"
                head={["Domain", "Status", "Records", "Instance", ""]}
                selected={sel}
                onSelect={setSel}
                onOpen={setDom}
                rows={domains.map((d) => ({
                  key: d.name,
                  bar: stateColor[d.state],
                  cells: [
                    d.name,
                    <StateMark state={d.state} />,
                    <span className="text-muted-foreground">
                      {d.records.filter((r) => r.state === "ok").length} of {d.records.length}
                    </span>,
                    <span className="text-muted-foreground">{d.instance}</span>,
                    <RiArrowRightSLine className="size-4 text-muted-foreground" />,
                  ],
                }))}
              />
              <Hints
                keys={[
                  ["↑ ↓", "move"],
                  ["enter", "open"],
                ]}
              />
            </>
          )}

          {view === "domains" && domain && (
            <DomainDetail domain={domain} back={() => setDom(null)} />
          )}

          {view === "accounts" && (
            <>
              <PageHeader
                crumbs={[{ label: "main" }, { label: "Mail accounts" }]}
                title="Mail accounts"
                description="Mailboxes people sign in to. Each belongs to one domain."
                action={
                  <Button>
                    <RiAddLine data-icon="inline-start" />
                    Create mail account
                  </Button>
                }
              />
              <Ledger
                cols="grid-cols-[0.75rem_1fr_6rem_7rem_auto]"
                head={["Address", "Size", "Last sign-in", ""]}
                selected={sel}
                onSelect={setSel}
                rows={accounts.map((a) => ({
                  key: a.address,
                  cells: [
                    a.address,
                    <span className="text-muted-foreground">{a.size}</span>,
                    <span className={a.last === "never" ? "text-warning" : "text-muted-foreground"}>
                      {a.last}
                    </span>,
                  ],
                  actions: (
                    <span className="flex gap-1 opacity-40 group-hover:opacity-100 group-focus-within:opacity-100">
                      <Button
                        variant="outline"
                        size="icon-sm"
                        aria-label="Copy address"
                        onClick={() => toast.success("Copied address")}
                      >
                        <RiFileCopyLine />
                      </Button>
                      <Button variant="destructive" size="icon-sm" aria-label="Delete">
                        <RiDeleteBinLine />
                      </Button>
                    </span>
                  ),
                }))}
              />
              <Section title="Instance support">
                <div className="flex items-center gap-10 border border-dashed border-border p-8">
                  <pre
                    aria-hidden
                    className="text-xs leading-tight text-muted-foreground select-none"
                  >
                    {MAILBOX}
                  </pre>
                  <div className="flex flex-col gap-2">
                    <span>No mail accounts yet</span>
                    <span className="text-xs text-muted-foreground">
                      Create one to start receiving mail at mail.studio.
                    </span>
                    <Button variant="bracket" className="mt-3 self-start">
                      Create mail account
                    </Button>
                  </div>
                </div>
              </Section>
            </>
          )}

          {view === "settings" && (
            <>
              <PageHeader
                crumbs={[{ label: "main" }, { label: "Settings" }]}
                title="Settings"
                description="How instance main handles mail and sign-in."
              />
              {[
                { title: "Mail", hint: "Delivery and reporting.", rows: [0, 1] },
                { title: "Sign-in", hint: "Ways people sign in to the console.", rows: [2] },
              ].map((group) => (
                <div key={group.title} className="grid grid-cols-[14rem_1fr] gap-8">
                  <div className="flex flex-col gap-1">
                    <h2 className="kicker text-xs">{group.title}</h2>
                    <p className="text-xs text-muted-foreground">{group.hint}</p>
                  </div>
                  <Card className="gap-0 py-0">
                    {group.rows.map((i) => {
                      const s = settingsRows[i]!;
                      const disabled = "disabled" in s && s.disabled;
                      return (
                        <div
                          key={s.label}
                          className="flex items-center justify-between gap-6 border-b border-border px-5 py-4 last:border-b-0"
                        >
                          <div className="flex flex-col gap-1">
                            <span className={disabled ? "text-muted-foreground" : ""}>
                              {s.label}
                            </span>
                            <span
                              className={`text-xs ${disabled ? "text-warning" : "text-muted-foreground"}`}
                            >
                              {s.hint}
                            </span>
                          </div>
                          <BlockSwitch
                            label={s.label}
                            on={toggles[i] ?? false}
                            disabled={disabled}
                            onChange={() => setToggles((t) => t.map((v, j) => (j === i ? !v : v)))}
                          />
                        </div>
                      );
                    })}
                  </Card>
                </div>
              ))}
            </>
          )}
        </main>
      </div>

      <CommandMenu open={menu} onOpenChange={setMenu} onGo={go} />

      <Dialog open={adding} onOpenChange={setAdding}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Add a domain</DialogTitle>
            <DialogDescription>Haku gives you the DNS records to publish next.</DialogDescription>
          </DialogHeader>
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="mix-domain">Domain</FieldLabel>
              <Input id="mix-domain" placeholder="example.org" />
              <FieldDescription>Without www or a path.</FieldDescription>
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button variant="bracket" onClick={() => setAdding(false)}>
              Cancel
            </Button>
            <Button onClick={() => (setAdding(false), toast.success("Domain added"))}>
              Add domain
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>
    </>
  );
}

function DomainDetail({ domain, back }: { domain: (typeof domains)[number]; back: () => void }) {
  const counts = countStates(domain.records.map((r) => r.state));
  return (
    <>
      <PageHeader
        crumbs={[{ label: "main" }, { label: "Domains", go: back }, { label: domain.name }]}
        title={domain.name}
        description="Publish these records at your DNS provider. Haku checks them every five minutes."
        action={
          <Button variant="bracket" onClick={() => toast("Checking all records…")}>
            <RiRefreshLine data-icon="inline-start" />
            Check now
          </Button>
        }
      />
      <div className="flex items-center gap-3 text-xs text-muted-foreground">
        <span className="text-success">{counts.ok} verified</span> <Sep />
        {counts.pending > 0 && (
          <>
            <Spinner /> <span className="text-warning">{counts.pending} checking</span> <Sep />
          </>
        )}
        <span className={counts.failing ? "text-destructive" : ""}>{counts.failing} missing</span>
      </div>

      <div className="flex flex-col gap-4">
        {domain.records.map((r) => (
          <Card
            key={r.type + r.name}
            className={`gap-0 py-0 ${r.state === "failing" ? "border-destructive/50" : ""}`}
          >
            <div className="flex items-center gap-4 border-b border-border px-5 py-3">
              <span className="w-14">{r.type}</span>
              <StateMark state={r.state} />
              <span className="ml-auto text-xs text-muted-foreground">checked {r.checked}</span>
            </div>
            <div className="flex items-start gap-4 px-5 py-4">
              <pre className="flex-1 overflow-x-auto border border-dashed border-border px-4 py-3 text-xs leading-relaxed">
                {`name   ${r.name}\nvalue  ${r.value}\nttl    3600`}
              </pre>
              <Button variant="bracket" onClick={() => toast.success(`Copied ${r.type} value`)}>
                <RiFileCopyLine data-icon="inline-start" />
                Copy
              </Button>
            </div>
            {r.state === "failing" && (
              <p className="border-t border-border px-5 py-3 text-xs text-destructive">
                Haku could not find this record. Without DMARC, receivers may reject or spam-folder
                your mail.
              </p>
            )}
          </Card>
        ))}
      </div>
      <Hints keys={[["esc", "back to domains"]]} />
    </>
  );
}
