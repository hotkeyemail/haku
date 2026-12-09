// The console shell built only from @haku/ui components, for checking them together in context.
import { useEffect, useState } from "react";
import {
  RiAddLine,
  RiArrowRightSLine,
  RiExpandUpDownLine,
  RiDashboardLine,
  RiDeleteBinLine,
  RiFileCopyLine,
  RiGlobalLine,
  RiMailLine,
  RiRefreshLine,
  RiSearchLine,
  RiSettings3Line,
} from "@remixicon/react";
import { toast } from "sonner";
import { Alert, AlertAction, AlertDescription, AlertTitle } from "@haku/ui/components/alert";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@haku/ui/components/breadcrumb";
import {
  AlertDialog,
  AlertDialogAction,
  AlertDialogCancel,
  AlertDialogConfirmField,
  AlertDialogContent,
  AlertDialogDescription,
  AlertDialogFooter,
  AlertDialogHeader,
  AlertDialogTitle,
} from "@haku/ui/components/alert-dialog";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@haku/ui/components/combobox";
import { CopyField } from "@haku/ui/components/copy-field";
import {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationNext,
  PaginationPrevious,
  PaginationSummary,
  paginationRange,
} from "@haku/ui/components/pagination";
import { RadioGroup, RadioGroupItem } from "@haku/ui/components/radio-group";
import { SegmentedControl } from "@haku/ui/components/segmented-control";
import { Step, Steps } from "@haku/ui/components/steps";
import { Button } from "@haku/ui/components/button";
import { Card } from "@haku/ui/components/card";
import { Divider } from "@haku/ui/components/divider";
import { ProgressBar } from "@haku/ui/components/progress-bar";
import { Sparkline } from "@haku/ui/components/sparkline";
import { Checklist, ChecklistItem } from "@haku/ui/components/checklist";
import {
  CommandDialog,
  CommandEmpty,
  CommandFooter,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
} from "@haku/ui/components/command";
import {
  Dialog,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
} from "@haku/ui/components/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuGroup,
  DropdownMenuLabel,
  DropdownMenuRadioGroup,
  DropdownMenuRadioItem,
  DropdownMenuTrigger,
} from "@haku/ui/components/dropdown-menu";
import {
  Empty,
  EmptyArt,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@haku/ui/components/empty";
import { Field, FieldDescription, FieldGroup, FieldLabel } from "@haku/ui/components/field";
import { Input } from "@haku/ui/components/input";
import { Kbd, KbdGroup } from "@haku/ui/components/kbd";
import {
  Ledger,
  LedgerActions,
  LedgerCell,
  LedgerHeader,
  LedgerRow,
} from "@haku/ui/components/ledger";
import {
  PageHeader,
  PageHeaderActions,
  PageHeaderDescription,
  PageHeaderRow,
  PageHeaderTitle,
} from "@haku/ui/components/page-header";
import {
  Sidebar,
  SidebarContent,
  SidebarFooter,
  SidebarGroup,
  SidebarHeader,
  SidebarInset,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarProvider,
} from "@haku/ui/components/sidebar";
import { Skeleton } from "@haku/ui/components/skeleton";
import { StatusMark } from "@haku/ui/components/status-mark";
import { Switch } from "@haku/ui/components/switch";
import { Text } from "@haku/ui/components/text";
import {
  accounts,
  allActivity,
  domainNames,
  domains,
  MAILBOX,
  ranges,
  settings,
  setupSteps,
  stateWord,
  type RangeKey,
} from "./demo-data";

const ACCOUNT_PAGE_SIZE = 8;

type View = "overview" | "domains" | "accounts" | "settings";
const instances = ["main", "support"] as const;
type Instance = (typeof instances)[number];
const nav = [
  { key: "overview", label: "Overview", icon: RiDashboardLine },
  { key: "domains", label: "Domains", icon: RiGlobalLine, count: domains.length },
  { key: "accounts", label: "Mail accounts", icon: RiMailLine, count: accounts.length },
  { key: "settings", label: "Settings", icon: RiSettings3Line },
] as const;

function Crumbs({ items }: { items: { label: string; go?: () => void }[] }) {
  return (
    <Breadcrumb>
      <BreadcrumbList>
        {items.map((c, i) => (
          <span key={c.label} className="contents">
            {i > 0 && <BreadcrumbSeparator />}
            <BreadcrumbItem>
              {c.go ? (
                <BreadcrumbLink render={<button onClick={c.go} />}>{c.label}</BreadcrumbLink>
              ) : i === items.length - 1 ? (
                <BreadcrumbPage>{c.label}</BreadcrumbPage>
              ) : (
                <span>{c.label}</span>
              )}
            </BreadcrumbItem>
          </span>
        ))}
      </BreadcrumbList>
    </Breadcrumb>
  );
}

function Section({
  title,
  hint,
  children,
}: {
  title: string;
  hint?: string;
  children: React.ReactNode;
}) {
  return (
    <section className="flex flex-col gap-3">
      <div className="flex flex-col gap-1">
        <Text variant="kicker" tone="muted" render={<h2 />}>
          {title}
        </Text>
        {hint && (
          <Text variant="caption" render={<p />}>
            {hint}
          </Text>
        )}
      </div>
      {children}
    </section>
  );
}

/** True for a moment whenever `key` changes, to show the loading state. */
function useLoading(key: string) {
  const [loading, setLoading] = useState(true);
  useEffect(() => {
    setLoading(true);
    const t = setTimeout(() => setLoading(false), 1100);
    return () => clearTimeout(t);
  }, [key]);
  return loading;
}

function SettingsGroup({
  title,
  hint,
  divided = false,
  children,
}: {
  title: string;
  hint: string;
  divided?: boolean;
  children: React.ReactNode;
}) {
  return (
    <div className="flex flex-col gap-10">
      {divided && <Divider color="var(--foreground)" strength={0.35} decorative />}
      <div className="grid grid-cols-[14rem_1fr] gap-8">
        <div className="flex flex-col gap-1">
          <Text variant="kicker" render={<h2 />}>
            {title}
          </Text>
          <Text variant="caption" render={<p />}>
            {hint}
          </Text>
        </div>
        {children}
      </div>
    </div>
  );
}

function SettingRow({ setting: s }: { setting: (typeof settings)[number] }) {
  return (
    <div className="flex items-center justify-between gap-6 border-b border-border px-5 py-4 last:border-b-0">
      <div className="flex flex-col gap-1">
        <span className={s.disabled ? "text-muted-foreground" : ""}>{s.label}</span>
        <span className={`text-xs ${s.disabled ? "text-warning" : "text-muted-foreground"}`}>
          {s.hint}
        </span>
      </div>
      <Switch aria-label={s.label} defaultChecked={s.on} disabled={s.disabled ?? false} />
    </div>
  );
}

/** Where a domain is in its setup: 1 publish the records, 2 verify them, 3 ready. */
function domainStep(records: { state: string }[]) {
  if (records.every((r) => r.state === "ok")) return 3;
  if (records.some((r) => r.state === "pending")) return 2;
  return 1;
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

export function ConsoleDemo() {
  const [view, setView] = useState<View>("overview");
  const [sel, setSel] = useState(0);
  const [dom, setDom] = useState<number | null>(null);
  const [menu, setMenu] = useState(false);
  const [adding, setAdding] = useState(false);
  const [instance, setInstance] = useState<Instance>("main");
  const [range, setRange] = useState<RangeKey>("24h");
  const [accountPage, setAccountPage] = useState(1);
  const [deleteInstance, setDeleteInstance] = useState(false);
  const [creating, setCreating] = useState(false);
  const [deleting, setDeleting] = useState<string | null>(null);
  const [newDomain, setNewDomain] = useState<string | null>(null);
  const loading = useLoading(instance);

  const go = (v: View) => {
    setView(v);
    setDom(null);
    setSel(0);
    setAccountPage(1);
  };
  const domain = dom === null ? null : domains[dom];
  const pageCount = Math.ceil(accounts.length / ACCOUNT_PAGE_SIZE);
  const pageAccounts = accounts.slice(
    (accountPage - 1) * ACCOUNT_PAGE_SIZE,
    accountPage * ACCOUNT_PAGE_SIZE,
  );
  const stat = ranges[range];

  const done = setupSteps.filter((s) => s.done).length;

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if ((e.metaKey || e.ctrlKey) && e.key === "k") {
        e.preventDefault();
        setMenu((m) => !m);
        return;
      }
      const typing = (e.target as HTMLElement).closest(
        "input, textarea, select, [contenteditable]",
      );
      if (typing || menu || adding || creating || deleting) return;
      const len =
        view === "domains" && dom === null
          ? domains.length
          : view === "accounts"
            ? pageAccounts.length
            : 0;
      const d = e.key === "ArrowDown" ? 1 : e.key === "ArrowUp" ? -1 : 0;
      if (d && len) {
        e.preventDefault();
        setSel((x) => Math.max(0, Math.min(len - 1, x + d)));
      }
      if (
        e.key === "Enter" &&
        view === "domains" &&
        dom === null &&
        !(e.target as HTMLElement).closest("main button, a")
      ) {
        e.preventDefault();
        setDom(sel);
      }
      if (e.key === "Escape" && dom !== null) setDom(null);
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [view, dom, sel, menu, adding, creating, deleting, pageAccounts.length]);

  return (
    <SidebarProvider className="min-h-[calc(100dvh-2.5rem)] text-sm">
      <Sidebar className="top-10! h-[calc(100svh-2.5rem)]!">
        <SidebarHeader className="gap-4 p-4">
          <span className="px-2 pt-1 font-bold">haku.</span>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={<SidebarMenuButton size="lg" variant="outline" className="pl-3" />}
            >
              <span className="grid size-8 shrink-0 place-items-center border border-input text-xs text-foreground">
                {instance.charAt(0).toUpperCase()}
              </span>
              <span className="flex flex-1 flex-col text-left">
                <span className="text-foreground">{instance}</span>
                <Text variant="caption">acme · instance</Text>
              </span>
              <RiExpandUpDownLine className="text-muted-foreground" />
            </DropdownMenuTrigger>
            <DropdownMenuContent>
              <DropdownMenuGroup>
                <DropdownMenuLabel>Instances</DropdownMenuLabel>
                <DropdownMenuRadioGroup
                  value={instance}
                  onValueChange={(v) => setInstance(v as Instance)}
                >
                  {instances.map((i) => (
                    <DropdownMenuRadioItem key={i} value={i}>
                      {i}
                    </DropdownMenuRadioItem>
                  ))}
                </DropdownMenuRadioGroup>
              </DropdownMenuGroup>
            </DropdownMenuContent>
          </DropdownMenu>
        </SidebarHeader>
        <SidebarContent className="gap-3 px-2">
          <SidebarGroup className="gap-3">
            <Button
              variant="outline"
              className="w-full justify-start px-3 text-muted-foreground"
              onClick={() => setMenu(true)}
            >
              <RiSearchLine data-icon="inline-start" />
              Search
              <KbdGroup className="ml-auto">
                <Kbd>⌘</Kbd>
                <Kbd>K</Kbd>
              </KbdGroup>
            </Button>
            <SidebarMenu>
              {nav.map((n) => (
                <SidebarMenuItem key={n.key}>
                  <SidebarMenuButton isActive={view === n.key} onClick={() => go(n.key)}>
                    <n.icon />
                    <span>{n.label}</span>
                  </SidebarMenuButton>
                  {"count" in n && <SidebarMenuBadge>{n.count}</SidebarMenuBadge>}
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </SidebarGroup>
        </SidebarContent>
        <SidebarFooter className="p-4">
          <div className="flex items-center gap-3 border-t border-sidebar-border px-2 pt-4 text-xs text-muted-foreground">
            <span className="grid size-7 place-items-center border border-input text-foreground">
              P
            </span>
            you@acme.com
          </div>
        </SidebarFooter>
      </Sidebar>

      <SidebarInset>
        <div className="mx-auto flex w-full max-w-4xl flex-col gap-10 px-10 py-8">
          {view === "overview" && (
            <>
              <PageHeader>
                <Crumbs items={[{ label: instance }, { label: "Overview" }]} />
                <PageHeaderRow>
                  <div>
                    <PageHeaderTitle>Overview</PageHeaderTitle>
                    <PageHeaderDescription>
                      How instance {instance} is doing, and what still needs your attention.
                    </PageHeaderDescription>
                  </div>
                  <PageHeaderActions>
                    <SegmentedControl
                      aria-label="Time range"
                      value={range}
                      onValueChange={(v) => setRange(v as RangeKey)}
                      options={[
                        { value: "24h", label: "24h" },
                        { value: "7d", label: "7d" },
                        { value: "30d", label: "30d" },
                      ]}
                    />
                  </PageHeaderActions>
                </PageHeaderRow>
              </PageHeader>

              <Alert variant="destructive" className="py-4 pr-28!">
                <AlertTitle>example.com is missing its DMARC record</AlertTitle>
                <AlertDescription>
                  Mail from this domain may land in spam until you add it.
                </AlertDescription>
                <AlertAction className="top-1/2 right-4 -translate-y-1/2">
                  <Button
                    variant="outline"
                    size="sm"
                    onClick={() => {
                      setView("domains");
                      setDom(0);
                    }}
                  >
                    Fix it
                  </Button>
                </AlertAction>
              </Alert>

              <div className="grid grid-cols-3 gap-4" aria-busy={loading}>
                {loading ? (
                  [0, 1, 2].map((i) => (
                    <Card key={i} className="gap-3 px-5 py-5">
                      <Skeleton shape="text" lines={1} className="w-24" />
                      <Skeleton className="h-8 w-28" />
                      <Skeleton className="h-4 w-full" />
                    </Card>
                  ))
                ) : (
                  <>
                    <Card className="gap-2 px-5 py-5">
                      <Text variant="caption">{stat.title}</Text>
                      <Text variant="stat">{stat.total}</Text>
                      <Sparkline
                        key={range}
                        data={stat.data}
                        label={stat.label}
                        color="var(--foreground)"
                        height={32}
                      />
                      <Text variant="caption">{stat.delta}</Text>
                    </Card>
                    <Card className="gap-2 px-5 py-5">
                      <Text variant="caption">Mail accounts</Text>
                      <Text variant="stat">{accounts.length}</Text>
                      <Text variant="caption" tone="warning">
                        1 never signed in
                      </Text>
                    </Card>
                    <Card className="gap-2 px-5 py-5">
                      <Text variant="caption">Storage</Text>
                      <Text variant="stat">1.4 GB</Text>
                      <ProgressBar
                        label="Storage used"
                        hideLabel
                        value={1.4}
                        max={10}
                        valueText="1.4 of 10 GB"
                        color="var(--foreground)"
                      />
                      <Text variant="caption">1.4 of 10 GB</Text>
                    </Card>
                  </>
                )}
              </div>

              <div className="grid grid-cols-2 gap-8" aria-busy={loading}>
                <Section title="Setup" hint={`${done} of ${setupSteps.length} steps done`}>
                  <Card className="gap-4 px-5 py-5">
                    {loading ? (
                      <>
                        <Skeleton className="h-3 w-full" />
                        <Skeleton shape="text" lines={5} />
                      </>
                    ) : (
                      <>
                        <ProgressBar
                          label="Setup progress"
                          hideLabel
                          value={done}
                          max={setupSteps.length}
                          segments={setupSteps.length}
                          valueText={`${done} of ${setupSteps.length}`}
                          color="var(--success)"
                        />
                        <Checklist>
                          {setupSteps.map((s) => (
                            <ChecklistItem key={s.label} done={s.done}>
                              {s.label}
                              {!s.done && (
                                <span className="ml-auto text-xs text-warning">to do</span>
                              )}
                            </ChecklistItem>
                          ))}
                        </Checklist>
                      </>
                    )}
                  </Card>
                </Section>
                <Section title="Activity" hint="The last few things that happened">
                  <Card className="gap-0 py-0">
                    {loading
                      ? allActivity.slice(0, 5).map((a) => (
                          <div
                            key={a.at + a.text}
                            className="border-b border-border px-5 py-3 last:border-b-0"
                          >
                            <Skeleton shape="text" lines={1} />
                          </div>
                        ))
                      : allActivity.slice(0, 5).map((a) => (
                          <div
                            key={a.at + a.text}
                            className="grid grid-cols-[3rem_3ch_1fr] items-center gap-3 border-b border-border px-5 py-3 last:border-b-0"
                          >
                            <Text variant="caption">{a.at}</Text>
                            <StatusMark state={a.state} />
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
              <PageHeader>
                <Crumbs items={[{ label: instance }, { label: "Domains" }]} />
                <PageHeaderRow>
                  <div>
                    <PageHeaderTitle>Domains</PageHeaderTitle>
                    <PageHeaderDescription>
                      Domains this instance receives mail for. Each one needs its DNS records
                      published.
                    </PageHeaderDescription>
                  </div>
                  <PageHeaderActions>
                    <Button onClick={() => setAdding(true)}>
                      <RiAddLine data-icon="inline-start" />
                      Add domain
                    </Button>
                  </PageHeaderActions>
                </PageHeaderRow>
              </PageHeader>
              <Ledger columns="1fr 9rem 6rem 6rem 1rem">
                <LedgerHeader>
                  <span>Domain</span>
                  <span>Status</span>
                  <span>Records</span>
                  <span>Instance</span>
                  <span />
                </LedgerHeader>
                {domains.map((d, i) => (
                  <LedgerRow
                    key={d.name}
                    selected={i === sel}
                    onMouseEnter={() => setSel(i)}
                    onClick={() => setDom(i)}
                  >
                    <LedgerCell>{d.name}</LedgerCell>
                    <LedgerCell>
                      <StatusMark state={d.state}>{stateWord[d.state]}</StatusMark>
                    </LedgerCell>
                    <LedgerCell className="text-muted-foreground">
                      {d.records.filter((r) => r.state === "ok").length} of {d.records.length}
                    </LedgerCell>
                    <LedgerCell className="text-muted-foreground">{d.instance}</LedgerCell>
                    <RiArrowRightSLine className="size-4 text-muted-foreground" />
                  </LedgerRow>
                ))}
              </Ledger>
              <Hints
                keys={[
                  ["↑ ↓", "move"],
                  ["enter", "open"],
                ]}
              />
            </>
          )}

          {view === "domains" && domain && (
            <>
              <PageHeader>
                <Crumbs
                  items={[
                    { label: instance },
                    { label: "Domains", go: () => setDom(null) },
                    { label: domain.name },
                  ]}
                />
                <PageHeaderRow>
                  <div>
                    <PageHeaderTitle>{domain.name}</PageHeaderTitle>
                    <PageHeaderDescription>
                      Publish these records at your DNS provider. Haku checks them every five
                      minutes.
                    </PageHeaderDescription>
                  </div>
                  <PageHeaderActions>
                    <Button variant="outline" onClick={() => toast("Checking all records…")}>
                      <RiRefreshLine data-icon="inline-start" />
                      Check now
                    </Button>
                  </PageHeaderActions>
                </PageHeaderRow>
              </PageHeader>
              <Steps current={domainStep(domain.records)} aria-label="Domain setup">
                <Step label="Add the domain" />
                <Step label="Publish DNS records" />
                <Step label="Verify" />
                <Step label="Ready for mail" />
              </Steps>
              <div className="flex flex-col gap-4">
                {domain.records.map((r) => (
                  <Card
                    key={r.type + r.name}
                    className={`gap-0 py-0 ${r.state === "failing" ? "border-destructive/50" : ""}`}
                  >
                    <div className="flex items-center gap-4 border-b border-border px-5 py-3">
                      <span className="w-14">{r.type}</span>
                      <StatusMark state={r.state}>{stateWord[r.state]}</StatusMark>
                      <span className="ml-auto text-xs text-muted-foreground">
                        checked {r.checked}
                      </span>
                    </div>
                    <div className="grid gap-4 px-5 py-4 sm:grid-cols-[1fr_2fr]">
                      <CopyField label="Name" value={r.name} />
                      <CopyField label="Value" value={r.value} />
                    </div>
                    {r.state === "failing" && (
                      <Text
                        variant="caption"
                        tone="destructive"
                        render={<p />}
                        className="border-t border-border px-5 py-3"
                      >
                        Haku could not find this record. Without DMARC, receivers may reject or
                        spam-folder your mail.
                      </Text>
                    )}
                  </Card>
                ))}
              </div>
              <Hints keys={[["esc", "back to domains"]]} />
            </>
          )}

          {view === "accounts" && (
            <>
              <PageHeader>
                <Crumbs items={[{ label: instance }, { label: "Mail accounts" }]} />
                <PageHeaderRow>
                  <div>
                    <PageHeaderTitle>Mail accounts</PageHeaderTitle>
                    <PageHeaderDescription>
                      Mailboxes people sign in to. Each belongs to one domain.
                    </PageHeaderDescription>
                  </div>
                  <PageHeaderActions>
                    <Button onClick={() => setCreating(true)}>
                      <RiAddLine data-icon="inline-start" />
                      Create mail account
                    </Button>
                  </PageHeaderActions>
                </PageHeaderRow>
              </PageHeader>
              <Ledger columns="1fr 6rem 7rem 5rem">
                <LedgerHeader>
                  <span>Address</span>
                  <span>Size</span>
                  <span>Last sign-in</span>
                  <span />
                </LedgerHeader>
                {pageAccounts.map((a, i) => (
                  <LedgerRow key={a.address} selected={i === sel} onMouseEnter={() => setSel(i)}>
                    <LedgerCell>{a.address}</LedgerCell>
                    <LedgerCell className="text-muted-foreground">{a.size}</LedgerCell>
                    <LedgerCell
                      className={a.last === "never" ? "text-warning" : "text-muted-foreground"}
                    >
                      {a.last}
                    </LedgerCell>
                    <LedgerActions>
                      <Button
                        variant="outline"
                        size="icon-sm"
                        aria-label="Copy address"
                        onClick={() => toast.success("Copied address")}
                      >
                        <RiFileCopyLine />
                      </Button>
                      <Button
                        variant="destructive"
                        size="icon-sm"
                        aria-label={`Delete ${a.address}`}
                        onClick={() => setDeleting(a.address)}
                      >
                        <RiDeleteBinLine />
                      </Button>
                    </LedgerActions>
                  </LedgerRow>
                ))}
              </Ledger>
              <Pagination>
                <PaginationSummary
                  page={accountPage}
                  pageSize={ACCOUNT_PAGE_SIZE}
                  total={accounts.length}
                  noun="mail accounts"
                />
                <PaginationContent>
                  <PaginationItem>
                    <PaginationPrevious
                      disabled={accountPage === 1}
                      onClick={() => {
                        setAccountPage(accountPage - 1);
                        setSel(0);
                      }}
                    />
                  </PaginationItem>
                  {paginationRange(accountPage, pageCount).map((p, i) => (
                    <PaginationItem key={p === "ellipsis" ? `gap-${i}` : p}>
                      {p === "ellipsis" ? (
                        <PaginationEllipsis />
                      ) : (
                        <PaginationLink
                          isActive={p === accountPage}
                          aria-label={`Page ${p}`}
                          onClick={() => {
                            setAccountPage(p);
                            setSel(0);
                          }}
                        >
                          {p}
                        </PaginationLink>
                      )}
                    </PaginationItem>
                  ))}
                  <PaginationItem>
                    <PaginationNext
                      disabled={accountPage === pageCount}
                      onClick={() => {
                        setAccountPage(accountPage + 1);
                        setSel(0);
                      }}
                    />
                  </PaginationItem>
                </PaginationContent>
              </Pagination>
              <Section title="Instance support">
                <Empty className="flex-row gap-10 border border-dashed border-border p-8 text-left">
                  <EmptyArt>{MAILBOX}</EmptyArt>
                  <div className="flex flex-col items-start gap-3">
                    <EmptyHeader className="items-start">
                      <EmptyTitle>No mail accounts yet</EmptyTitle>
                      <EmptyDescription>
                        Create one to start receiving mail at mail.studio.
                      </EmptyDescription>
                    </EmptyHeader>
                    <EmptyContent className="items-start">
                      <Button variant="outline" onClick={() => setCreating(true)}>
                        Create mail account
                      </Button>
                    </EmptyContent>
                  </div>
                </Empty>
              </Section>
            </>
          )}

          {view === "settings" && (
            <>
              <PageHeader>
                <Crumbs items={[{ label: instance }, { label: "Settings" }]} />
                <PageHeaderRow>
                  <div>
                    <PageHeaderTitle>Settings</PageHeaderTitle>
                    <PageHeaderDescription>
                      How instance {instance} handles mail and sign-in.
                    </PageHeaderDescription>
                  </div>
                </PageHeaderRow>
              </PageHeader>
              <SettingsGroup title="Mail" hint="Delivery and reporting.">
                <Card className="gap-0 py-0">
                  {settings
                    .filter((s) => s.group === "Mail")
                    .map((s) => (
                      <SettingRow key={s.label} setting={s} />
                    ))}
                </Card>
              </SettingsGroup>
              <SettingsGroup title="Sign-in" hint="Ways people sign in to the console." divided>
                <Card className="gap-0 py-0">
                  {settings
                    .filter((s) => s.group === "Sign-in")
                    .map((s) => (
                      <SettingRow key={s.label} setting={s} />
                    ))}
                </Card>
              </SettingsGroup>
              <SettingsGroup
                title="Connection"
                hint="What mail clients and scripts use to reach this instance."
                divided
              >
                <Card className="gap-5 px-5 py-5">
                  <CopyField label="SMTP host" value={`smtp.${instance}.haku.example`} />
                  <CopyField label="API key" secret value="hk_live_4f9c2a71e8b34d05a6c1e7b9" />
                </Card>
              </SettingsGroup>
              <SettingsGroup title="Danger zone" hint="Actions that cannot be undone." divided>
                <Card className="gap-0 border-destructive/50 py-0">
                  <div className="flex items-center justify-between gap-6 px-5 py-4">
                    <div className="flex flex-col gap-1">
                      <span>Delete instance</span>
                      <span className="text-xs text-muted-foreground">
                        Removes its domains, mail accounts and all mail.
                      </span>
                    </div>
                    <Button variant="destructive" onClick={() => setDeleteInstance(true)}>
                      Delete instance
                    </Button>
                  </div>
                </Card>
              </SettingsGroup>
            </>
          )}
        </div>
      </SidebarInset>

      <CommandDialog open={menu} onOpenChange={setMenu}>
        <CommandInput placeholder="Search or run a command" />
        <CommandList>
          <CommandEmpty>Nothing matches.</CommandEmpty>
          <CommandGroup heading="Go to">
            {nav.map((n) => (
              <CommandItem
                key={n.key}
                onSelect={() => {
                  go(n.key);
                  setMenu(false);
                }}
              >
                <n.icon />
                {n.label}
              </CommandItem>
            ))}
          </CommandGroup>
          <CommandGroup heading="Actions">
            <CommandItem
              onSelect={() => {
                setMenu(false);
                setAdding(true);
              }}
            >
              <RiAddLine />
              Add domain
            </CommandItem>
            <CommandItem
              onSelect={() => {
                setMenu(false);
                toast("Checking DNS…");
              }}
            >
              <RiRefreshLine />
              Check all DNS records
            </CommandItem>
          </CommandGroup>
        </CommandList>
        <CommandFooter>
          <span>
            <Kbd>↑ ↓</Kbd> move
          </span>
          <span>
            <Kbd>enter</Kbd> run
          </span>
          <span>
            <Kbd>esc</Kbd> close
          </span>
        </CommandFooter>
      </CommandDialog>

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
            <Button variant="outline" onClick={() => setAdding(false)}>
              Cancel
            </Button>
            <Button
              onClick={() => {
                setAdding(false);
                toast.success("Domain added");
              }}
            >
              Add domain
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <Dialog open={creating} onOpenChange={setCreating}>
        <DialogContent>
          <DialogHeader>
            <DialogTitle>Create a mail account</DialogTitle>
            <DialogDescription>
              The address is the part before the @, then a domain.
            </DialogDescription>
          </DialogHeader>
          <FieldGroup>
            <Field>
              <FieldLabel htmlFor="new-local">Address</FieldLabel>
              <Input id="new-local" placeholder="hello" autoComplete="off" />
            </Field>
            <Field>
              <FieldLabel htmlFor="new-account-domain">Domain</FieldLabel>
              <Combobox
                items={domainNames}
                value={newDomain}
                onValueChange={setNewDomain}
                autoHighlight
              >
                <ComboboxInput id="new-account-domain" placeholder="Search domains" showClear />
                <ComboboxContent>
                  <ComboboxEmpty>No domain matches.</ComboboxEmpty>
                  <ComboboxList>
                    {(item: string) => (
                      <ComboboxItem key={item} value={item}>
                        {item}
                      </ComboboxItem>
                    )}
                  </ComboboxList>
                </ComboboxContent>
              </Combobox>
            </Field>
            <Field>
              <FieldLabel id="new-access-label">First sign-in</FieldLabel>
              <RadioGroup defaultValue="invite" aria-labelledby="new-access-label">
                <Field orientation="horizontal">
                  <RadioGroupItem value="invite" id="access-invite" />
                  <FieldLabel htmlFor="access-invite">Send an invite by email</FieldLabel>
                </Field>
                <Field orientation="horizontal">
                  <RadioGroupItem value="password" id="access-password" />
                  <FieldLabel htmlFor="access-password">Set a password now</FieldLabel>
                </Field>
              </RadioGroup>
            </Field>
          </FieldGroup>
          <DialogFooter>
            <Button variant="outline" onClick={() => setCreating(false)}>
              Cancel
            </Button>
            <Button
              disabled={newDomain === null}
              onClick={() => {
                setCreating(false);
                toast.success(`Mail account created on ${newDomain}`);
              }}
            >
              Create mail account
            </Button>
          </DialogFooter>
        </DialogContent>
      </Dialog>

      <AlertDialog open={deleting !== null} onOpenChange={(o) => !o && setDeleting(null)}>
        <AlertDialogContent>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete {deleting}?</AlertDialogTitle>
            <AlertDialogDescription>
              The mailbox and every message in it are removed.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => toast.success(`Deleted ${deleting}`)}>
              Delete mail account
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>

      <AlertDialog open={deleteInstance} onOpenChange={setDeleteInstance}>
        <AlertDialogContent confirmText={instance}>
          <AlertDialogHeader>
            <AlertDialogTitle>Delete the instance {instance}?</AlertDialogTitle>
            <AlertDialogDescription>
              This deletes its domains, mail accounts and all mail. It cannot be undone.
            </AlertDialogDescription>
          </AlertDialogHeader>
          <AlertDialogConfirmField />
          <AlertDialogFooter>
            <AlertDialogCancel>Cancel</AlertDialogCancel>
            <AlertDialogAction onClick={() => toast.success(`Instance ${instance} deleted`)}>
              Delete instance
            </AlertDialogAction>
          </AlertDialogFooter>
        </AlertDialogContent>
      </AlertDialog>
    </SidebarProvider>
  );
}
