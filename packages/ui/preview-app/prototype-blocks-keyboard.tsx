// PROTOTYPE — throwaway. The console in the keyboard ledger style (C3), shaped like the real app.
// Keyboard stays ordinary: ⌘K opens the command menu, ↑ ↓ move, Enter opens, Esc goes back.
import { useEffect, useMemo, useRef, useState } from "react";
import {
  RiArrowRightSLine,
  RiDashboardLine,
  RiFileCopyLine,
  RiGlobalLine,
  RiMailLine,
  RiRefreshLine,
  RiSearchLine,
  RiSettings3Line,
} from "@remixicon/react";
import { toast } from "sonner";
import { Button } from "@haku/ui/components/button";
import { Dialog, DialogContent, DialogTitle } from "@haku/ui/components/dialog";
import { Input } from "@haku/ui/components/input";
import { Kbd, KbdGroup } from "@haku/ui/components/kbd";
import { Toaster } from "@haku/ui/components/sonner";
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
} from "./prototype-shared";

export type View = "overview" | "domains" | "accounts" | "settings";
export const nav: { key: View; label: string; icon: typeof RiGlobalLine; count?: number }[] = [
  { key: "overview", label: "Overview", icon: RiDashboardLine },
  { key: "domains", label: "Domains", icon: RiGlobalLine, count: domains.length },
  { key: "accounts", label: "Mail accounts", icon: RiMailLine, count: accounts.length },
  { key: "settings", label: "Settings", icon: RiSettings3Line },
];

const Sep = () => <span className="text-border">/</span>;

/** A ledger: rows of text with a caret on the selected one. */
function Ledger({
  head,
  rows,
  selected,
  onSelect,
  onOpen,
  cols,
}: {
  head: string[];
  rows: React.ReactNode[][];
  selected?: number;
  onSelect?: (i: number) => void;
  onOpen?: (i: number) => void;
  cols: string;
}) {
  return (
    <div className="border border-border" role="grid">
      <div
        className={`grid items-center gap-4 border-b border-border px-4 py-2 text-xs text-muted-foreground uppercase ${cols}`}
      >
        <span />
        {head.map((h) => (
          <span key={h}>{h}</span>
        ))}
      </div>
      {rows.map((cells, i) => (
        <div
          key={i}
          role="row"
          aria-selected={i === selected}
          onClick={() => (onSelect?.(i), onOpen?.(i))}
          className={`grid items-center gap-4 px-4 py-2.5 ${cols} ${onOpen ? "cursor-pointer" : ""} ${
            i === selected ? "bg-muted/60" : "hover:bg-muted/30"
          }`}
        >
          <span className="text-muted-foreground">{i === selected ? "›" : ""}</span>
          {cells.map((c, j) => (
            <span key={j} className="min-w-0 truncate">
              {c}
            </span>
          ))}
        </div>
      ))}
    </div>
  );
}

function PageHead({
  crumbs,
  title,
  children,
}: {
  crumbs: { label: string; go?: () => void }[];
  title: string;
  children?: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-3">
      <div className="flex items-center gap-2 text-xs text-muted-foreground">
        {crumbs.map((c, i) => (
          <span key={c.label} className="flex items-center gap-2">
            {i > 0 && <Sep />}
            {c.go ? (
              <button onClick={c.go} className="hover:text-foreground">
                {c.label}
              </button>
            ) : (
              <span className="text-foreground">{c.label}</span>
            )}
          </span>
        ))}
      </div>
      <div className="flex items-center gap-4">
        <h1 className="kicker text-base">{title}</h1>
        <div className="ml-auto flex items-center gap-3">{children}</div>
      </div>
    </div>
  );
}

export function KeyboardBlocks() {
  const [view, setView] = useState<View>("overview");
  const [dom, setDom] = useState(0);
  const [detail, setDetail] = useState(false);
  const [rec, setRec] = useState(0);
  const [acc, setAcc] = useState(0);
  const [toggles, setToggles] = useState<boolean[]>(settingsRows.map((s) => s.on));
  const [menu, setMenu] = useState(false);

  const domain = domains[dom] ?? domains[0]!;
  const go = (v: View) => (setView(v), setDetail(false));

  // ↑ ↓ move inside whichever list the page shows; Enter opens; Esc goes back.
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "k")
        return (e.preventDefault(), setMenu((m) => !m));
      if (isTyping(e) || menu) return;
      const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
      if (d) e.preventDefault();
      if (view === "domains" && !detail) {
        if (d) setDom((x) => clamp(x + d, domains.length));
        if (e.key === "Enter") {
          setDetail(true);
          setRec(0);
        }
      } else if (view === "domains" && detail) {
        if (d) setRec((x) => clamp(x + d, domain.records.length));
        if (e.key === "Escape") setDetail(false);
      } else if (view === "accounts" && d) setAcc((x) => clamp(x + d, accounts.length));
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, detail, domain, menu]);

  const counts = countStates(domain.records.map((r) => r.state));
  const done = setupSteps.filter((s) => s.done).length;
  const record = domain.records[rec];

  return (
    <>
      <Toaster theme="system" position="bottom-left" />
      <div className="grid min-h-dvh grid-rows-[auto_1fr_auto] bg-background text-sm text-foreground">
        {/* Top bar */}
        <header className="flex items-center gap-4 border-b border-border px-5 py-3">
          <span className="font-bold">haku.</span>
          <span className="flex items-center gap-2 text-muted-foreground">
            acme <Sep /> <span className="text-foreground">main</span>
            <RiArrowRightSLine className="size-3.5 rotate-90" />
          </span>
          <button
            onClick={() => setMenu(true)}
            className="ml-auto flex w-80 items-center gap-3 border border-border px-3 py-1.5 text-muted-foreground hover:border-input"
          >
            <RiSearchLine className="size-4" />
            <span className="flex-1 text-left whitespace-nowrap">Search or run a command</span>
            <KbdGroup>
              <Kbd>⌘</Kbd>
              <Kbd>K</Kbd>
            </KbdGroup>
          </button>
        </header>

        <div className="grid grid-cols-[15rem_1fr]">
          {/* Sidebar */}
          <nav className="flex flex-col gap-0.5 border-r border-border p-3">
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
            <pre
              aria-hidden
              className="mt-auto text-[0.6rem] leading-tight text-border select-none"
            >
              {MAILBOX}
            </pre>
          </nav>

          <main className="mx-auto flex w-full max-w-5xl flex-col gap-8 p-8">
            {view === "overview" && (
              <>
                <PageHead crumbs={[{ label: "main" }]} title="Overview" />

                <section className="flex flex-col gap-3">
                  <h2 className="kicker text-xs text-muted-foreground">Setup</h2>
                  <div className="border border-border p-5">
                    <div className="flex items-center gap-4 text-xs">
                      <span className="text-muted-foreground">
                        {asciiBar(done, setupSteps.length, 32)}
                      </span>
                      <span>
                        {done} of {setupSteps.length}
                      </span>
                    </div>
                    <ul className="mt-4 grid grid-cols-2 gap-x-8 gap-y-2">
                      {setupSteps.map((s) => (
                        <li
                          key={s.label}
                          className={s.done ? "text-muted-foreground line-through" : ""}
                        >
                          <span className="mr-3 text-muted-foreground">[{s.done ? "x" : " "}]</span>
                          {s.label}
                        </li>
                      ))}
                    </ul>
                  </div>
                </section>

                <section>
                  <div className="flex flex-col gap-3">
                    <h2 className="kicker text-xs text-muted-foreground">Activity</h2>
                    <div className="border border-border">
                      {activity.map((a) => (
                        <div
                          key={a.at + a.text}
                          className="grid grid-cols-[3.5rem_1.25rem_1fr] items-center gap-3 border-b border-border px-4 py-2.5 last:border-b-0"
                        >
                          <span className="text-xs text-muted-foreground">{a.at}</span>
                          <StateMark state={a.state} word={false} />
                          <span className={a.state === "failing" ? "text-destructive" : ""}>
                            {a.text}
                          </span>
                        </div>
                      ))}
                    </div>
                  </div>
                </section>
              </>
            )}

            {view === "domains" && !detail && (
              <>
                <PageHead crumbs={[{ label: "main" }, { label: "domains" }]} title="Domains">
                  <Button variant="bracket" onClick={() => setMenu(true)}>
                    Add domain
                  </Button>
                </PageHead>
                <Ledger
                  cols="grid-cols-[1rem_1fr_9rem_6rem_6rem]"
                  head={["Domain", "Status", "Records", "Instance"]}
                  selected={dom}
                  onSelect={setDom}
                  onOpen={() => (setDetail(true), setRec(0))}
                  rows={domains.map((d) => [
                    d.name,
                    <StateMark state={d.state} />,
                    <span className="text-muted-foreground">{d.records.length}</span>,
                    <span className="text-muted-foreground">{d.instance}</span>,
                  ])}
                />
                <Hints
                  keys={[
                    ["↑ ↓", "move"],
                    ["enter", "open"],
                  ]}
                />
              </>
            )}

            {view === "domains" && detail && (
              <>
                <PageHead
                  crumbs={[
                    { label: "main" },
                    { label: "domains", go: () => setDetail(false) },
                    { label: domain.name },
                  ]}
                  title={domain.name}
                >
                  <span className="flex items-center gap-3 text-xs text-muted-foreground">
                    {counts.ok} verified <Sep />
                    {counts.pending > 0 && (
                      <>
                        <Spinner /> {counts.pending} checking <Sep />
                      </>
                    )}
                    <span className={counts.failing ? "text-destructive" : ""}>
                      {counts.failing} missing
                    </span>
                  </span>
                </PageHead>

                <Ledger
                  cols="grid-cols-[1rem_4rem_10rem_8rem_1fr]"
                  head={["Type", "Name", "Status", "Value"]}
                  selected={rec}
                  onSelect={setRec}
                  rows={domain.records.map((r) => [
                    r.type,
                    r.name,
                    <StateMark state={r.state} />,
                    <span className="text-muted-foreground">{r.value}</span>,
                  ])}
                />

                {record && (
                  <section className="flex flex-col gap-3">
                    <h2 className="kicker text-xs text-muted-foreground">
                      {record.type} {record.name}
                    </h2>
                    <div className="flex flex-col gap-4 border border-border p-5">
                      {record.state === "failing" && (
                        <p className="text-destructive">
                          Haku could not find this record. Add it at your DNS provider; Haku checks
                          again every five minutes.
                        </p>
                      )}
                      <pre className="overflow-x-auto border border-dashed border-border px-4 py-3 text-xs">
                        {`type   ${record.type}\nname   ${record.name}\nvalue  ${record.value}\nttl    3600`}
                      </pre>
                      <div className="flex items-center gap-3">
                        <Button
                          variant="bracket"
                          onClick={() => toast.success(`Copied ${record.type} value`)}
                        >
                          <RiFileCopyLine data-icon="inline-start" />
                          Copy value
                        </Button>
                        <Button
                          variant="bracket"
                          onClick={() => toast(`Checking ${record.type} ${record.name}…`)}
                        >
                          <RiRefreshLine data-icon="inline-start" />
                          Check again
                        </Button>
                        <span className="ml-auto text-xs text-muted-foreground">
                          checked {record.checked}
                        </span>
                      </div>
                    </div>
                  </section>
                )}
                <Hints
                  keys={[
                    ["↑ ↓", "move"],
                    ["esc", "back"],
                  ]}
                />
              </>
            )}

            {view === "accounts" && (
              <>
                <PageHead
                  crumbs={[{ label: "main" }, { label: "mail accounts" }]}
                  title="Mail accounts"
                >
                  <Button variant="bracket">Create mail account</Button>
                </PageHead>
                <Ledger
                  cols="grid-cols-[1rem_1fr_7rem_6rem_8rem]"
                  head={["Address", "Instance", "Size", "Last sign-in"]}
                  selected={acc}
                  onSelect={setAcc}
                  rows={accounts.map((a) => [
                    a.address,
                    <span className="text-muted-foreground">{a.instance}</span>,
                    <span className="text-muted-foreground">{a.size}</span>,
                    <span className={a.last === "never" ? "text-warning" : "text-muted-foreground"}>
                      {a.last}
                    </span>,
                  ])}
                />
                <div className="flex items-center gap-8 border border-dashed border-border p-6">
                  <pre
                    aria-hidden
                    className="text-xs leading-tight text-muted-foreground select-none"
                  >
                    {MAILBOX}
                  </pre>
                  <div className="flex flex-col gap-2">
                    <span>support@mail.studio has never signed in</span>
                    <span className="text-xs text-muted-foreground">
                      Send the person their sign-in details, or remove the account.
                    </span>
                  </div>
                </div>
              </>
            )}

            {view === "settings" && (
              <>
                <PageHead crumbs={[{ label: "main" }, { label: "settings" }]} title="Settings" />
                <div className="border border-border">
                  {settingsRows.map((s, i) => {
                    const disabled = "disabled" in s && s.disabled;
                    const on = toggles[i];
                    return (
                      <button
                        key={s.label}
                        role="switch"
                        aria-checked={on}
                        disabled={disabled}
                        onClick={() => setToggles((t) => t.map((v, j) => (j === i ? !v : v)))}
                        className="grid w-full grid-cols-[1fr_5rem] items-center gap-6 border-b border-border px-5 py-4 text-left last:border-b-0 hover:bg-muted/30 disabled:hover:bg-transparent"
                      >
                        <span className="flex flex-col gap-1">
                          <span className={disabled ? "text-muted-foreground" : ""}>{s.label}</span>
                          <span
                            className={`text-xs ${disabled ? "text-warning" : "text-muted-foreground"}`}
                          >
                            {s.hint}
                          </span>
                        </span>
                        <span className="text-right text-xs">
                          {disabled ? (
                            <span className="text-muted-foreground">[ — ]</span>
                          ) : on ? (
                            <span>[ on ]</span>
                          ) : (
                            <span className="text-muted-foreground">[ off ]</span>
                          )}
                        </span>
                      </button>
                    );
                  })}
                </div>
              </>
            )}
          </main>
        </div>

        {/* Status line */}
        <footer className="flex items-center gap-5 border-t border-border px-5 py-2 text-xs text-muted-foreground">
          <span>acme / main</span>
          <span className="ml-auto flex items-center gap-2">
            <Kbd>⌘K</Kbd> commands
          </span>
        </footer>

        <CommandMenu open={menu} onOpenChange={setMenu} onGo={go} />
      </div>
    </>
  );
}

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

export function CommandMenu({
  open,
  onOpenChange,
  onGo,
}: {
  open: boolean;
  onOpenChange: (o: boolean) => void;
  onGo: (v: View) => void;
}) {
  const [q, setQ] = useState("");
  const [i, setI] = useState(0);
  const inputRef = useRef<HTMLInputElement>(null);
  const items = useMemo(
    () =>
      [
        ...nav.map((n) => ({ group: "Go to", label: n.label, run: () => onGo(n.key) })),
        { group: "Actions", label: "Add domain", run: () => toast("Add domain…") },
        {
          group: "Actions",
          label: "Create mail account",
          run: () => toast("Create mail account…"),
        },
        { group: "Actions", label: "Check all DNS records", run: () => toast("Checking DNS…") },
      ].filter((x) => x.label.toLowerCase().includes(q.toLowerCase())),
    [q, onGo],
  );

  useEffect(() => {
    if (!open) return;
    setQ("");
    setI(0);
  }, [open]);

  const run = (k: number) => {
    items[k]?.run();
    onOpenChange(false);
  };

  return (
    <Dialog open={open} onOpenChange={onOpenChange}>
      <DialogContent
        showCloseButton={false}
        className="gap-0 p-0 sm:max-w-lg"
        initialFocus={inputRef}
      >
        <DialogTitle className="sr-only">Command menu</DialogTitle>
        <div className="flex items-center gap-3 border-b border-border px-4">
          <RiSearchLine className="size-4 text-muted-foreground" />
          <Input
            ref={inputRef}
            value={q}
            onChange={(e) => (setQ(e.target.value), setI(0))}
            onKeyDown={(e) => {
              const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
              if (d) {
                e.preventDefault();
                setI((x) => clamp(x + d, items.length));
              }
              if (e.key === "Enter") run(i);
            }}
            placeholder="Search or run a command"
            className="border-0 px-0 focus-visible:border-0"
          />
        </div>
        <div className="max-h-80 overflow-y-auto py-2">
          {items.length === 0 && (
            <p className="px-4 py-6 text-center text-xs text-muted-foreground">Nothing matches.</p>
          )}
          {items.map((it, k) => (
            <div key={it.label}>
              {(k === 0 || items[k - 1]?.group !== it.group) && (
                <div className="px-4 pt-2 pb-1 text-xs text-muted-foreground uppercase">
                  {it.group}
                </div>
              )}
              <button
                onMouseEnter={() => setI(k)}
                onClick={() => run(k)}
                className={`flex w-full items-center gap-3 px-4 py-2 text-left ${
                  k === i ? "bg-muted/60" : ""
                }`}
              >
                <span className="w-2 text-muted-foreground">{k === i ? "›" : ""}</span>
                {it.label}
              </button>
            </div>
          ))}
        </div>
        <div className="flex gap-5 border-t border-border px-4 py-2 text-xs text-muted-foreground">
          <span className="flex items-center gap-2">
            <Kbd>↑ ↓</Kbd> move
          </span>
          <span className="flex items-center gap-2">
            <Kbd>enter</Kbd> run
          </span>
          <span className="flex items-center gap-2">
            <Kbd>esc</Kbd> close
          </span>
        </div>
      </DialogContent>
    </Dialog>
  );
}

function clamp(x: number, n: number) {
  return Math.max(0, Math.min(n - 1, x));
}
