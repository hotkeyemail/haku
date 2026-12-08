// PROTOTYPE — throwaway. The console as blocks in the keyboard ledger style (C3).
// Keys: 1/2/3 switch views, j/k move, o or Enter open, space toggle, : command, ? help, Esc close.
import { useEffect, useRef, useState } from "react";
import { RiGlobalLine, RiMailLine, RiSettings3Line, RiTerminalBoxLine } from "@remixicon/react";
import { Button } from "@haku/ui/components/button";
import {
  accounts,
  domains,
  isTyping,
  Kbd,
  MAILBOX,
  services,
  Spinner,
  StateMark,
  type State,
} from "./prototype-shared";

type View = "domains" | "accounts" | "settings";
const views: { key: View; label: string; icon: typeof RiGlobalLine }[] = [
  { key: "domains", label: "Domains", icon: RiGlobalLine },
  { key: "accounts", label: "Mail accounts", icon: RiMailLine },
  { key: "settings", label: "Settings", icon: RiSettings3Line },
];

const settingsRows = [
  { label: "Send DMARC reports", hint: "Daily aggregate reports to postmaster@example.com." },
  { label: "Accept mail for unknown addresses", hint: "Deliver to the catch-all account." },
  { label: "Sign in with GitHub", hint: "Disabled: set GITHUB_CLIENT_SECRET, then restart." },
];

const commands = ["add domain", "check dns", "create mail account", "toggle theme"];

export function KeyboardBlocks() {
  const [view, setView] = useState<View>("domains");
  const [dom, setDom] = useState(0);
  const [rec, setRec] = useState(3);
  const [focus, setFocus] = useState<"domains" | "records">("records");
  const [open, setOpen] = useState(true);
  const [acc, setAcc] = useState(0);
  const [set, setSet] = useState(0);
  const [toggles, setToggles] = useState([true, false, false]);
  const [cmd, setCmd] = useState<string | null>(null);
  const [help, setHelp] = useState(false);
  const [log, setLog] = useState("ready");
  const cmdRef = useRef<HTMLInputElement>(null);

  const domain = domains[dom] ?? domains[0]!;
  const record = domain.records[Math.min(rec, domain.records.length - 1)];

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (isTyping(e)) return;
      const k = e.key;
      if (k === ":") {
        e.preventDefault();
        setCmd("");
        setTimeout(() => cmdRef.current?.focus());
        return;
      }
      if (k === "?") return setHelp((h) => !h);
      if (k === "Escape") return (setHelp(false), setOpen(false));
      if (k === "1") return setView("domains");
      if (k === "2") return setView("accounts");
      if (k === "3") return setView("settings");
      const d = k === "j" ? 1 : k === "k" ? -1 : 0;
      if (view === "domains") {
        if (k === "h") return setFocus("domains");
        if (k === "l") return setFocus("records");
        if (d && focus === "domains")
          return (setDom((x) => clamp(x + d, domains.length)), setRec(0));
        if (d) return setRec((x) => clamp(x + d, domain.records.length));
        if (k === "o" || k === "Enter") return setOpen((x) => !x);
        if (k === "r") return setLog(`checking ${record?.type} ${record?.name}…`);
        if (k === "c") return setLog(`copied ${record?.value}`);
      }
      if (view === "accounts" && d) return setAcc((x) => clamp(x + d, accounts.length));
      if (view === "settings") {
        if (d) return setSet((x) => clamp(x + d, settingsRows.length));
        if (k === " " && set !== 2) {
          e.preventDefault();
          setToggles((t) => t.map((v, i) => (i === set ? !v : v)));
        }
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, focus, domain, record, set]);

  const counts = countStates(domain.records.map((r) => r.state));

  return (
    <div className="flex min-h-dvh flex-col bg-background text-sm text-foreground">
      {/* Top bar */}
      <header className="flex items-center gap-4 border-b border-border px-5 py-3">
        <span className="font-bold">haku.</span>
        <span className="text-muted-foreground">
          acme <span className="text-border">/</span> {domain.instance}{" "}
          <span className="text-border">/</span> <span className="text-foreground">{view}</span>
        </span>
        <span className="ml-auto flex items-center gap-4 text-xs text-muted-foreground">
          {services.map((s) => (
            <span key={s.name} className="flex items-center gap-2">
              {s.name.toLowerCase()} <StateMark state={s.state} word={false} />
            </span>
          ))}
          <span className="text-border">│</span>
          <span>
            <Kbd>?</Kbd> help
          </span>
        </span>
      </header>

      <div className="grid flex-1 grid-cols-[14rem_1fr]">
        {/* Sidebar */}
        <nav className="flex flex-col gap-1 border-r border-border p-3">
          {views.map((v, i) => (
            <button
              key={v.key}
              onClick={() => setView(v.key)}
              className={`flex items-center gap-3 px-3 py-2 text-left ${
                view === v.key
                  ? "bg-muted/60 text-foreground"
                  : "text-muted-foreground hover:text-foreground"
              }`}
            >
              <span className="w-2">{view === v.key ? "›" : ""}</span>
              <v.icon className="size-4" />
              <span className="flex-1">{v.label}</span>
              <Kbd>{String(i + 1)}</Kbd>
            </button>
          ))}
          <pre aria-hidden className="mt-auto text-[0.6rem] leading-tight text-border select-none">
            {MAILBOX}
          </pre>
        </nav>

        <main className="flex flex-col gap-8 p-6">
          {view === "domains" && (
            <>
              <section className="flex flex-col gap-3">
                <h2 className="kicker text-muted-foreground">Domains</h2>
                <div className={`border ${focus === "domains" ? "border-input" : "border-border"}`}>
                  {domains.map((d, i) => (
                    <button
                      key={d.name}
                      onClick={() => (setDom(i), setRec(0), setFocus("domains"))}
                      className={`grid w-full grid-cols-[1.5rem_14rem_8rem_1fr] items-center gap-4 px-4 py-2.5 text-left ${
                        i === dom ? "bg-muted/60" : "hover:bg-muted/30"
                      }`}
                    >
                      <span>{i === dom ? "›" : ""}</span>
                      <span>{d.name}</span>
                      <StateMark state={d.state} />
                      <span className="text-xs text-muted-foreground">
                        {d.records.length} records · instance {d.instance}
                      </span>
                    </button>
                  ))}
                </div>
              </section>

              <section className="flex flex-col gap-3">
                <div className="flex items-center gap-3">
                  <h2 className="kicker text-muted-foreground">DNS records</h2>
                  <span className="ml-auto flex items-center gap-3 text-xs text-muted-foreground">
                    <Kbd>h</Kbd>
                    <Kbd>l</Kbd> panes <Kbd>j</Kbd>
                    <Kbd>k</Kbd> move <Kbd>o</Kbd> open
                  </span>
                </div>
                <div className={`border ${focus === "records" ? "border-input" : "border-border"}`}>
                  <div className="flex items-center gap-2 border-b border-border px-4 py-2.5 text-muted-foreground">
                    <RiTerminalBoxLine className="size-4" />
                    {domain.name} <span className="text-border">/</span>
                    <span className="text-foreground">records</span>
                  </div>
                  {domain.records.map((r, i) => {
                    const active = i === rec && focus === "records";
                    return (
                      <div key={r.type + r.name} onClick={() => (setRec(i), setFocus("records"))}>
                        <div
                          className={`grid grid-cols-[1.5rem_4rem_11rem_8rem_1fr] items-center gap-4 px-4 py-2.5 ${
                            active ? "bg-muted/60" : "hover:bg-muted/30"
                          }`}
                        >
                          <span>{active ? "›" : ""}</span>
                          <span>{r.type}</span>
                          <span>{r.name}</span>
                          <StateMark state={r.state} />
                          <span className="truncate text-xs text-muted-foreground">{r.value}</span>
                        </div>
                        {active && open && (
                          <div className="flex items-center gap-5 border-y border-dashed border-border px-4 py-2.5 pl-14 text-xs text-muted-foreground">
                            <span>
                              <Kbd>c</Kbd> copy value
                            </span>
                            <span>
                              <Kbd>r</Kbd> check again
                            </span>
                            <span className="hover:text-destructive">
                              <Kbd>⌫</Kbd> remove
                            </span>
                            <span className="ml-auto">checked {r.checked}</span>
                          </div>
                        )}
                      </div>
                    );
                  })}
                  <div className="flex items-center gap-3 border-t border-border px-4 py-2.5 text-xs text-muted-foreground">
                    {counts.ok} verified <span className="text-border">/</span>
                    {counts.pending > 0 && (
                      <>
                        <Spinner /> {counts.pending} checking <span className="text-border">/</span>
                      </>
                    )}
                    <span className={counts.failing ? "text-destructive" : ""}>
                      {counts.failing} missing
                    </span>
                  </div>
                </div>
              </section>
            </>
          )}

          {view === "accounts" && (
            <section className="flex flex-col gap-3">
              <h2 className="kicker text-muted-foreground">Mail accounts</h2>
              <div className="border border-input">
                {accounts.map((a, i) => (
                  <div
                    key={a.address}
                    onClick={() => setAcc(i)}
                    className={`grid grid-cols-[1.5rem_16rem_8rem_6rem_1fr] items-center gap-4 px-4 py-2.5 ${
                      i === acc ? "bg-muted/60" : "hover:bg-muted/30"
                    }`}
                  >
                    <span>{i === acc ? "›" : ""}</span>
                    <span>{a.address}</span>
                    <span className="text-muted-foreground">{a.instance}</span>
                    <span className="text-muted-foreground">{a.size}</span>
                    <span className="text-xs text-muted-foreground">last sign-in {a.last}</span>
                  </div>
                ))}
              </div>
              <div className="flex flex-col items-center gap-3 border border-dashed border-border py-8 text-center">
                <pre
                  aria-hidden
                  className="text-xs leading-tight text-muted-foreground select-none"
                >
                  {MAILBOX}
                </pre>
                <span>No mail accounts in instance support yet</span>
                <span className="text-xs text-muted-foreground">
                  Press <Kbd>:</Kbd> and run{" "}
                  <span className="text-foreground">create mail account</span>.
                </span>
              </div>
            </section>
          )}

          {view === "settings" && (
            <section className="flex flex-col gap-3">
              <h2 className="kicker text-muted-foreground">Settings</h2>
              <div className="border border-input">
                {settingsRows.map((s, i) => {
                  const disabled = i === 2;
                  const on = toggles[i];
                  return (
                    <div
                      key={s.label}
                      onClick={() => (
                        setSet(i),
                        !disabled && setToggles((t) => t.map((v, j) => (j === i ? !v : v)))
                      )}
                      className={`grid grid-cols-[1.5rem_2.5rem_1fr_auto] items-center gap-3 px-4 py-3 ${
                        i === set ? "bg-muted/60" : "hover:bg-muted/30"
                      } ${disabled ? "text-muted-foreground" : ""}`}
                    >
                      <span>{i === set ? "›" : ""}</span>
                      <span className="text-muted-foreground">
                        {disabled ? (
                          "(-)"
                        ) : (
                          <>
                            (<span className={on ? "text-foreground" : "text-transparent"}>•</span>)
                          </>
                        )}
                      </span>
                      <span className="flex flex-col gap-0.5">
                        <span>{s.label}</span>
                        <span
                          className={`text-xs ${disabled ? "text-warning" : "text-muted-foreground"}`}
                        >
                          {s.hint}
                        </span>
                      </span>
                      <span className="text-xs text-muted-foreground">
                        {disabled ? "disabled" : on ? "on" : "off"}
                      </span>
                    </div>
                  );
                })}
              </div>
              <span className="text-xs text-muted-foreground">
                <Kbd>space</Kbd> toggles the selected setting.
              </span>
            </section>
          )}
        </main>
      </div>

      {/* Command line / status line */}
      {cmd !== null ? (
        <form
          onSubmit={(e) => (e.preventDefault(), setLog(`ran: ${cmd || "nothing"}`), setCmd(null))}
          className="flex items-center gap-2 border-t border-input px-5 py-2"
        >
          <span>:</span>
          <input
            ref={cmdRef}
            value={cmd}
            onChange={(e) => setCmd(e.target.value)}
            onKeyDown={(e) => e.key === "Escape" && setCmd(null)}
            className="flex-1 bg-transparent outline-none"
            aria-label="Command"
          />
          <span className="flex gap-3 text-xs text-muted-foreground">
            {commands
              .filter((c) => c.startsWith(cmd))
              .map((c) => (
                <span key={c}>{c}</span>
              ))}
          </span>
        </form>
      ) : (
        <footer className="flex items-center gap-4 border-t border-border px-5 py-2 text-xs text-muted-foreground">
          <span className="bg-foreground px-1.5 text-background">NORMAL</span>
          <span>{domain.name}</span>
          <span className="text-border">│</span>
          <span>{log}</span>
          <span className="ml-auto">
            <Kbd>:</Kbd> command
          </span>
        </footer>
      )}

      {help && (
        <div
          className="fixed inset-0 z-40 grid place-items-center bg-background/80"
          onClick={() => setHelp(false)}
        >
          <div
            className="w-96 border border-input bg-popover p-5"
            onClick={(e) => e.stopPropagation()}
          >
            <h2 className="kicker mb-4 text-muted-foreground">Keys</h2>
            <pre className="text-xs leading-relaxed">
              {`1 2 3     switch view
j k       move down / up
h l       domains / records pane
o enter   open the selected row
c         copy value
r         check again
space     toggle setting
:         command
?         this help
esc       close`}
            </pre>
            <div className="mt-4 flex justify-end">
              <Button variant="bracket" onClick={() => setHelp(false)}>
                Close
              </Button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
}

function clamp(x: number, n: number) {
  return Math.max(0, Math.min(n - 1, x));
}

function countStates(states: State[]) {
  return {
    ok: states.filter((s) => s === "ok").length,
    pending: states.filter((s) => s === "pending").length,
    failing: states.filter((s) => s === "failing").length,
  };
}
