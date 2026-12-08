// PROTOTYPE — throwaway. The console in the instrument panel style (B), with readable page layouts:
// sidebar shell, page header (breadcrumb, title, description, action), one main column per page.
import { useState } from "react";
import {
  RiAddLine,
  RiAlertLine,
  RiArrowRightSLine,
  RiDashboardLine,
  RiDeleteBinLine,
  RiFileCopyLine,
  RiGlobalLine,
  RiMailLine,
  RiRefreshLine,
  RiSettings3Line,
} from "@remixicon/react";
import { toast } from "sonner";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@haku/ui/components/breadcrumb";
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
import {
  Empty,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@haku/ui/components/empty";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@haku/ui/components/field";
import { Input } from "@haku/ui/components/input";
import { Progress } from "@haku/ui/components/progress";
import { Toaster } from "@haku/ui/components/sonner";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@haku/ui/components/table";
import {
  accounts,
  activity,
  domains,
  MAILBOX,
  settingsRows,
  setupSteps,
  StateMark,
  stateColor,
} from "./prototype-shared";

type View = "overview" | "domains" | "accounts" | "settings";
const nav: { key: View; label: string; icon: typeof RiGlobalLine; count?: number }[] = [
  { key: "overview", label: "Overview", icon: RiDashboardLine },
  { key: "domains", label: "Domains", icon: RiGlobalLine, count: domains.length },
  { key: "accounts", label: "Mail accounts", icon: RiMailLine, count: accounts.length },
  { key: "settings", label: "Settings", icon: RiSettings3Line },
];

export function PageHeader({
  crumbs,
  title,
  description,
  action,
}: {
  crumbs: { label: string; go?: () => void }[];
  title: React.ReactNode;
  description: string;
  action?: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-4 border-b border-border pb-6">
      <Breadcrumb>
        <BreadcrumbList>
          {crumbs.map((c, i) => (
            <span key={c.label} className="contents">
              {i > 0 && <BreadcrumbSeparator />}
              <BreadcrumbItem>
                {c.go ? (
                  <BreadcrumbLink render={<button onClick={c.go} />}>{c.label}</BreadcrumbLink>
                ) : (
                  <BreadcrumbPage>{c.label}</BreadcrumbPage>
                )}
              </BreadcrumbItem>
            </span>
          ))}
        </BreadcrumbList>
      </Breadcrumb>
      <div className="flex items-end gap-6">
        <div className="flex flex-col gap-2">
          <h1 className="text-xl">{title}</h1>
          <p className="max-w-xl text-muted-foreground">{description}</p>
        </div>
        {action && <div className="ml-auto">{action}</div>}
      </div>
    </div>
  );
}

export function Section({
  title,
  description,
  children,
}: {
  title: string;
  description?: string;
  children: React.ReactNode;
}) {
  return (
    <section className="flex flex-col gap-3">
      <div className="flex flex-col gap-1">
        <h2 className="kicker text-xs text-muted-foreground">{title}</h2>
        {description && <p className="text-xs text-muted-foreground">{description}</p>}
      </div>
      {children}
    </section>
  );
}

export function BlockSwitch({
  on,
  onChange,
  disabled = false,
  label,
}: {
  on: boolean;
  onChange: () => void;
  disabled?: boolean;
  label: string;
}) {
  return (
    <button
      role="switch"
      aria-checked={on}
      aria-label={label}
      disabled={disabled}
      onClick={onChange}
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
  );
}

export function PanelBlocks() {
  const [view, setView] = useState<View>("overview");
  const [dom, setDom] = useState<number | null>(null);
  const [adding, setAdding] = useState(false);
  const [toggles, setToggles] = useState<boolean[]>(settingsRows.map((s) => s.on));
  const go = (v: View) => (setView(v), setDom(null));
  const domain = dom === null ? null : domains[dom];
  const done = setupSteps.filter((s) => s.done).length;

  return (
    <>
      <Toaster theme="system" position="bottom-left" />
      <div className="grid min-h-dvh grid-cols-[16rem_1fr] bg-background text-sm text-foreground">
        {/* Sidebar */}
        <aside className="flex flex-col gap-6 border-r border-border p-4">
          <span className="px-2 pt-1 font-bold">haku.</span>

          <button className="flex items-center gap-3 border border-border p-3 text-left hover:border-input">
            <span className="grid size-8 place-items-center border border-input text-xs">M</span>
            <span className="flex flex-1 flex-col">
              <span>main</span>
              <span className="text-xs text-muted-foreground">acme · instance</span>
            </span>
            <RiArrowRightSLine className="size-4 rotate-90 text-muted-foreground" />
          </button>

          <nav className="flex flex-col gap-0.5">
            {nav.map((n) => (
              <button
                key={n.key}
                onClick={() => go(n.key)}
                aria-current={view === n.key ? "page" : undefined}
                className={`relative flex items-center gap-3 px-3 py-2 text-left ${
                  view === n.key ? "bg-muted/60" : "text-muted-foreground hover:text-foreground"
                }`}
              >
                {view === n.key && (
                  <span className="absolute inset-y-0 left-0 w-px bg-foreground" />
                )}
                <n.icon className="size-4" />
                <span className="flex-1">{n.label}</span>
                {n.count !== undefined && (
                  <span className="text-xs text-muted-foreground">{n.count}</span>
                )}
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
                  ["Storage", "1.4 GB", "of 10 GB"],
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
                    <Progress value={(done / setupSteps.length) * 100} />
                    <ul className="flex flex-col gap-2.5">
                      {setupSteps.map((s, i) => (
                        <li key={s.label} className="flex items-center gap-3">
                          <span className="w-5 text-xs text-muted-foreground">
                            {String(i + 1).padStart(2, "0")}
                          </span>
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
                        className="flex items-center gap-3 border-b border-border px-5 py-3 last:border-b-0"
                      >
                        <StateMark state={a.state} word={false} />
                        <span className="flex-1 truncate">{a.text}</span>
                        <span className="text-xs text-muted-foreground">{a.at}</span>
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
              <Card className="gap-0 py-0">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Domain</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead>Records</TableHead>
                      <TableHead>Instance</TableHead>
                      <TableHead />
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {domains.map((d, i) => (
                      <TableRow key={d.name} className="cursor-pointer" onClick={() => setDom(i)}>
                        <TableCell className="relative py-3">
                          <span
                            className={`absolute inset-y-0 left-0 w-px bg-current ${stateColor[d.state]}`}
                          />
                          {d.name}
                        </TableCell>
                        <TableCell>
                          <StateMark state={d.state} />
                        </TableCell>
                        <TableCell className="text-muted-foreground">
                          {d.records.filter((r) => r.state === "ok").length} of {d.records.length}
                        </TableCell>
                        <TableCell className="text-muted-foreground">{d.instance}</TableCell>
                        <TableCell className="text-right">
                          <RiArrowRightSLine className="ml-auto size-4 text-muted-foreground" />
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </Card>
            </>
          )}

          {view === "domains" && domain && (
            <>
              <PageHeader
                crumbs={[
                  { label: "main" },
                  { label: "Domains", go: () => setDom(null) },
                  { label: domain.name },
                ]}
                title={
                  <span className="flex items-center gap-4">
                    {domain.name} <StateMark state={domain.state} />
                  </span>
                }
                description="Publish these records at your DNS provider. Haku checks them every five minutes."
                action={
                  <Button variant="bracket" onClick={() => toast("Checking all records…")}>
                    <RiRefreshLine data-icon="inline-start" />
                    Check now
                  </Button>
                }
              />
              <div className="flex flex-col gap-4">
                {domain.records.map((r) => (
                  <Card
                    key={r.type + r.name}
                    className={`gap-0 py-0 ${r.state === "failing" ? "border-destructive/50" : ""}`}
                  >
                    <div className="flex items-center gap-4 border-b border-border px-5 py-3">
                      <span className="w-14">{r.type}</span>
                      <StateMark state={r.state} />
                      <span className="ml-auto text-xs text-muted-foreground">
                        checked {r.checked}
                      </span>
                    </div>
                    <dl className="grid grid-cols-[5rem_1fr_auto] items-center gap-x-4 gap-y-3 px-5 py-4">
                      <dt className="text-xs text-muted-foreground">Name</dt>
                      <dd>{r.name}</dd>
                      <span />
                      <dt className="text-xs text-muted-foreground">Value</dt>
                      <dd className="min-w-0 truncate border border-dashed border-border px-3 py-2 text-xs">
                        {r.value}
                      </dd>
                      <Button
                        variant="outline"
                        size="icon-sm"
                        aria-label="Copy value"
                        onClick={() => toast.success(`Copied ${r.type} value`)}
                      >
                        <RiFileCopyLine />
                      </Button>
                    </dl>
                    {r.state === "failing" && (
                      <p className="border-t border-border px-5 py-3 text-xs text-destructive">
                        Haku could not find this record. Without DMARC, receivers may reject or
                        spam-folder your mail.
                      </p>
                    )}
                  </Card>
                ))}
              </div>
              <Section title="Danger zone">
                <Card className="flex-row items-center gap-4 px-5 py-4">
                  <div className="flex flex-1 flex-col gap-1">
                    <span>Remove {domain.name}</span>
                    <span className="text-xs text-muted-foreground">
                      Mail accounts on this domain stop receiving mail.
                    </span>
                  </div>
                  <Button variant="destructive">
                    <RiDeleteBinLine data-icon="inline-start" />
                    Remove domain
                  </Button>
                </Card>
              </Section>
            </>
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
              <Card className="gap-0 py-0">
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Address</TableHead>
                      <TableHead>Size</TableHead>
                      <TableHead>Last sign-in</TableHead>
                      <TableHead />
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {accounts.map((a) => (
                      <TableRow key={a.address} className="group">
                        <TableCell className="py-3">{a.address}</TableCell>
                        <TableCell className="text-muted-foreground">{a.size}</TableCell>
                        <TableCell
                          className={a.last === "never" ? "text-warning" : "text-muted-foreground"}
                        >
                          {a.last}
                        </TableCell>
                        <TableCell className="text-right">
                          <span className="inline-flex gap-1 opacity-40 group-hover:opacity-100 group-focus-within:opacity-100">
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
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </Card>
              <Section title="Instance support">
                <Empty className="border border-border">
                  <pre
                    aria-hidden
                    className="text-xs leading-tight text-muted-foreground select-none"
                  >
                    {MAILBOX}
                  </pre>
                  <EmptyHeader>
                    <EmptyTitle>No mail accounts yet</EmptyTitle>
                    <EmptyDescription>
                      Create one to start receiving mail at mail.studio.
                    </EmptyDescription>
                  </EmptyHeader>
                  <EmptyContent>
                    <Button variant="bracket">Create mail account</Button>
                  </EmptyContent>
                </Empty>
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

        <Dialog open={adding} onOpenChange={setAdding}>
          <DialogContent>
            <DialogHeader>
              <DialogTitle>Add a domain</DialogTitle>
              <DialogDescription>Haku gives you the DNS records to publish next.</DialogDescription>
            </DialogHeader>
            <FieldGroup>
              <Field>
                <FieldLabel htmlFor="new-domain">Domain</FieldLabel>
                <Input id="new-domain" placeholder="example.org" />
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
      </div>
    </>
  );
}
