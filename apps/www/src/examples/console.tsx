// The console shell built only from @haku/ui components, for checking them together in context.
import { Text } from "@haku/ui/components/text";
import { Fragment, useEffect, useState } from "react";
import {
  RiAddLine,
  RiArrowRightSLine,
  RiExpandUpDownLine,
  RiFilter3Line,
  RiInboxLine,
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
import { BarChart } from "@haku/ui/components/bar-chart";
import { Card } from "@haku/ui/components/card";
import { Checkbox } from "@haku/ui/components/checkbox";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@haku/ui/components/collapsible";
import { MessageViewer } from "./message-viewer";
import {
  Popover,
  PopoverContent,
  PopoverDescription,
  PopoverFooter,
  PopoverHeader,
  PopoverTitle,
  PopoverTrigger,
} from "@haku/ui/components/popover";
import { ScrollArea } from "@haku/ui/components/scroll-area";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@haku/ui/components/select";
import {
  Sheet,
  SheetContent,
  SheetDescription,
  SheetHeader,
  SheetTitle,
} from "@haku/ui/components/sheet";
import { StatTile } from "./stat-tile";
import { Divider } from "@haku/ui/components/divider";
import { ProgressBar } from "@haku/ui/components/progress-bar";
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
  SidebarTrigger,
  useSidebar,
} from "@haku/ui/components/sidebar";
import { Skeleton } from "@haku/ui/components/skeleton";
import { StatusMark } from "@haku/ui/components/status-mark";
import { Switch } from "@haku/ui/components/switch";
import {
  accounts,
  allActivity,
  domainNames,
  domains,
  mail,
  MAILBOX,
  ranges,
  settings,
  setupSteps,
  stateWord,
  type RangeKey,
  volume,
  volumeSeries,
} from "./demo-data";

const ACCOUNT_PAGE_SIZE = 8;

type View = "overview" | "domains" | "accounts" | "mail" | "settings";
const instances = ["main", "support"] as const;
type Instance = (typeof instances)[number];
const nav = [
  { key: "overview", label: "Overview", icon: RiDashboardLine },
  { key: "domains", label: "Domains", icon: RiGlobalLine, count: domains.length },
  { key: "accounts", label: "Mail accounts", icon: RiMailLine, count: accounts.length },
  { key: "mail", label: "Mail", icon: RiInboxLine, count: mail.length },
  { key: "settings", label: "Settings", icon: RiSettings3Line },
] as const;

/** A sidebar entry that also closes the mobile sheet once you have gone where it points. */
function NavButton({
  active,
  onSelect,
  children,
}: {
  active: boolean;
  onSelect: () => void;
  children: React.ReactNode;
}) {
  const { setOpenMobile } = useSidebar();
  return (
    <SidebarMenuButton
      isActive={active}
      onClick={() => {
        onSelect();
        setOpenMobile(false);
      }}
    >
      {children}
    </SidebarMenuButton>
  );
}

function Crumbs({ items }: { items: { label: string; go?: () => void }[] }) {
  return (
    <Breadcrumb>
      <BreadcrumbList>
        {items.map((c, i) => (
          <Fragment key={c.label}>
            {i > 0 && <BreadcrumbSeparator />}
            <BreadcrumbItem>
              {c.go ? (
                <BreadcrumbLink
                  render={
                    <button type="button" onClick={c.go}>
                      <Text render={<span />}>{c.label}</Text>
                    </button>
                  }
                />
              ) : i === items.length - 1 ? (
                <BreadcrumbPage>{c.label}</BreadcrumbPage>
              ) : (
                <Text render={<span />}>{c.label}</Text>
              )}
            </BreadcrumbItem>
          </Fragment>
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
        <Text variant="kicker" level={2} tone="muted">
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
  const [loadedKey, setLoadedKey] = useState<string | null>(null);
  useEffect(() => {
    const t = setTimeout(() => setLoadedKey(key), 1100);
    return () => clearTimeout(t);
  }, [key]);
  return loadedKey !== key;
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
      <div className="grid gap-8 md:grid-cols-rail">
        <div className="flex flex-col gap-1">
          <Text variant="kicker" level={2}>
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
    <div className="flex items-center justify-between gap-6 border-b border-border px-4 py-4 last:border-b-0">
      <div className="flex flex-col gap-1">
        <Text render={<span />} size="sm" tone={s.disabled ? "muted" : "foreground"}>
          {s.label}
        </Text>
        <Text render={<span />} size="xs" tone={s.disabled ? "warning" : "muted"}>
          {s.hint}
        </Text>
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
    <Text render={<div className="flex gap-4" />} size="xs" tone="muted">
      {keys.map(([k, label]) => (
        <span key={k} className="flex items-center gap-2">
          <Kbd>{k}</Kbd>{" "}
          <Text render={<span />} size="xs" tone="muted">
            {label}
          </Text>
        </span>
      ))}
    </Text>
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
  const [filterDomain, setFilterDomain] = useState<string>("all");
  const [neverOnly, setNeverOnly] = useState(false);
  const [openMail, setOpenMail] = useState<string | null>(null);
  const loading = useLoading(instance);

  const go = (v: View) => {
    setView(v);
    setDom(null);
    setSel(0);
    setAccountPage(1);
  };
  const domain = dom === null ? null : domains[dom];
  const filtered = accounts.filter(
    (a) =>
      (filterDomain === "all" || a.address.endsWith(`@${filterDomain}`)) &&
      (!neverOnly || a.last === "never"),
  );
  const filterCount = (filterDomain === "all" ? 0 : 1) + (neverOnly ? 1 : 0);
  const pageCount = Math.max(1, Math.ceil(filtered.length / ACCOUNT_PAGE_SIZE));
  const pageAccounts = filtered.slice(
    (accountPage - 1) * ACCOUNT_PAGE_SIZE,
    accountPage * ACCOUNT_PAGE_SIZE,
  );
  const stat = ranges[range];
  const message = mail.find((m) => m.id === openMail) ?? null;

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
    <Text render={<SidebarProvider className="min-h-stage" />} size="sm">
      <Sidebar className="top-10! h-stage!">
        <SidebarHeader className="gap-4 p-4">
          <Text render={<span className="px-2 pt-1 font-bold" />}>haku.</Text>
          <DropdownMenu>
            <DropdownMenuTrigger
              render={<SidebarMenuButton size="lg" variant="outline" className="pl-3" />}
            >
              <Text
                render={
                  <span className="grid size-8 shrink-0 place-items-center border border-input" />
                }
                size="xs"
                tone="foreground"
              >
                {instance.charAt(0).toUpperCase()}
              </Text>
              <span className="flex flex-1 flex-col text-left">
                <Text render={<span />} size="sm" tone="foreground">
                  {instance}
                </Text>
                <Text variant="caption">acme · instance</Text>
              </span>
              <Text render={<span className="inline-flex" />} size="sm" tone="muted">
                <RiExpandUpDownLine />
              </Text>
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
            <Text
              render={
                <Button
                  variant="outline"
                  onClick={() => setMenu(true)}
                  className="w-full justify-start px-3"
                />
              }
              size="sm"
              tone="muted"
            >
              <RiSearchLine data-icon="inline-start" />
              Search
              <KbdGroup className="ml-auto">
                <Kbd>⌘</Kbd>
                <Kbd>K</Kbd>
              </KbdGroup>
            </Text>
            <SidebarMenu>
              {nav.map((n) => (
                <SidebarMenuItem key={n.key}>
                  <NavButton active={view === n.key} onSelect={() => go(n.key)}>
                    <n.icon />
                    <Text render={<span />}>{n.label}</Text>
                  </NavButton>
                  {"count" in n && <SidebarMenuBadge>{n.count}</SidebarMenuBadge>}
                </SidebarMenuItem>
              ))}
            </SidebarMenu>
          </SidebarGroup>
        </SidebarContent>
        <SidebarFooter className="p-4">
          <Text
            render={
              <div className="flex items-center gap-3 border-t border-sidebar-border px-2 pt-4" />
            }
            size="xs"
            tone="muted"
          >
            <Text
              render={<span className="grid size-7 place-items-center border border-input" />}
              size="xs"
              tone="foreground"
            >
              P
            </Text>
            you@acme.com
          </Text>
        </SidebarFooter>
      </Sidebar>

      <SidebarInset className="min-w-0">
        <div className="flex h-12 items-center border-b border-border px-4 md:hidden">
          <SidebarTrigger />
        </div>
        <div className="mx-auto flex w-full max-w-4xl flex-col gap-10 px-4 py-6 md:px-10 md:py-8">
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

              <Alert variant="destructive" className="py-4 pb-16 sm:pr-16! sm:pb-4">
                <AlertTitle>example.com is missing its DMARC record</AlertTitle>
                <AlertDescription>
                  Mail from this domain may land in spam until you add it.
                </AlertDescription>
                <AlertAction className="top-auto right-4 bottom-4 sm:top-1/2 sm:bottom-auto sm:-translate-y-1/2">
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

              <div className="grid gap-4 sm:grid-cols-3" aria-busy={loading}>
                <StatTile
                  key={range}
                  loading={loading}
                  label={stat.title}
                  value={stat.total}
                  trend={stat.data}
                  trendLabel={stat.label}
                  delta={stat.delta}
                  deltaLabel={stat.deltaLabel}
                />
                <StatTile
                  loading={loading}
                  label="Mail accounts"
                  value={accounts.length}
                  description="1 never signed in"
                  descriptionTone="warning"
                />
                <StatTile
                  loading={loading}
                  label="Storage"
                  value="1.4 GB"
                  description="1.4 of 10 GB"
                >
                  <ProgressBar
                    label="Storage used"
                    hideLabel
                    value={1.4}
                    max={10}
                    valueText="1.4 of 10 GB"
                    color="var(--foreground)"
                  />
                </StatTile>
              </div>

              <Section title="Mail volume" hint="Delivered, deferred and bounced">
                <Card className="gap-3 px-4 py-4" aria-busy={loading}>
                  {loading ? (
                    <Skeleton className="h-48 w-full" />
                  ) : (
                    <BarChart
                      key={range}
                      label={`Mail volume, ${stat.label.split(", ").at(-1) ?? range}`}
                      series={volumeSeries}
                      data={volume[range]}
                    />
                  )}
                </Card>
              </Section>

              <div className="grid gap-8 lg:grid-cols-2" aria-busy={loading}>
                <Section title="Setup" hint={`${done} of ${setupSteps.length} steps done`}>
                  <Card className="gap-4 px-4 py-4">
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
                                <Text
                                  render={<span className="ml-auto" />}
                                  size="xs"
                                  tone="warning"
                                >
                                  to do
                                </Text>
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
                            className="border-b border-border px-4 py-3 last:border-b-0"
                          >
                            <Skeleton shape="text" lines={1} />
                          </div>
                        ))
                      : allActivity.slice(0, 5).map((a) => (
                          <div
                            key={a.at + a.text}
                            className="grid grid-cols-step items-center gap-3 border-b border-border px-4 py-3 last:border-b-0"
                          >
                            <Text variant="caption">{a.at}</Text>
                            <StatusMark state={a.state} />
                            <Text
                              render={<span className="truncate" />}
                              size="sm"
                              tone={a.state === "failing" ? "destructive" : "foreground"}
                            >
                              {a.text}
                            </Text>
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
              <Ledger columns="1fr 9rem 6rem 6rem 1rem" minWidth="42rem">
                <LedgerHeader>
                  <Text render={<span />} size="xs" tone="muted">
                    Domain
                  </Text>
                  <Text render={<span />} size="xs" tone="muted">
                    Status
                  </Text>
                  <Text render={<span />} size="xs" tone="muted">
                    Records
                  </Text>
                  <Text render={<span />} size="xs" tone="muted">
                    Instance
                  </Text>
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
                    <Text render={<LedgerCell />} size="sm" tone="muted">
                      {d.records.filter((r) => r.state === "ok").length} of {d.records.length}
                    </Text>
                    <Text render={<LedgerCell />} size="sm" tone="muted">
                      {d.instance}
                    </Text>
                    <Text render={<span className="inline-flex" />} size="sm" tone="muted">
                      <RiArrowRightSLine className="size-4" />
                    </Text>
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
                    <div className="flex items-center gap-4 border-b border-border px-4 py-3">
                      <Text render={<span className="w-14" />}>{r.type}</Text>
                      <StatusMark state={r.state}>{stateWord[r.state]}</StatusMark>
                      <Text render={<span className="ml-auto" />} size="xs" tone="muted">
                        checked {r.checked}
                      </Text>
                    </div>
                    <div className="grid gap-4 px-4 py-4 sm:grid-cols-split">
                      <CopyField label="Name" value={r.name} />
                      <CopyField label="Value" value={r.value} />
                    </div>
                    {r.state === "failing" && (
                      <Text
                        variant="caption"
                        tone="destructive"
                        render={<p />}
                        className="border-t border-border px-4 py-3"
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
                    <Popover>
                      <PopoverTrigger render={<Button variant="outline" />}>
                        <RiFilter3Line data-icon="inline-start" />
                        Filter{filterCount > 0 ? ` (${filterCount})` : ""}
                      </PopoverTrigger>
                      <PopoverContent align="end">
                        <PopoverHeader>
                          <PopoverTitle>Filter mail accounts</PopoverTitle>
                          <PopoverDescription>
                            {filtered.length} of {accounts.length} shown.
                          </PopoverDescription>
                        </PopoverHeader>
                        <Field>
                          <FieldLabel id="filter-domain-label">Domain</FieldLabel>
                          <Select
                            items={[
                              { value: "all", label: "All domains" },
                              ...domains.map((d) => ({ value: d.name, label: d.name })),
                            ]}
                            value={filterDomain}
                            onValueChange={(v) => {
                              setFilterDomain(v ?? "all");
                              setAccountPage(1);
                              setSel(0);
                            }}
                          >
                            <SelectTrigger aria-labelledby="filter-domain-label" className="w-full">
                              <SelectValue />
                            </SelectTrigger>
                            <SelectContent alignItemWithTrigger={false}>
                              <SelectItem value="all">All domains</SelectItem>
                              {domains.map((d) => (
                                <SelectItem key={d.name} value={d.name}>
                                  {d.name}
                                </SelectItem>
                              ))}
                            </SelectContent>
                          </Select>
                        </Field>
                        <Field orientation="horizontal">
                          <Checkbox
                            id="filter-never"
                            checked={neverOnly}
                            onCheckedChange={(c) => {
                              setNeverOnly(c === true);
                              setAccountPage(1);
                              setSel(0);
                            }}
                          />
                          <FieldLabel htmlFor="filter-never">Never signed in</FieldLabel>
                        </Field>
                        <PopoverFooter>
                          <Button
                            variant="outline"
                            size="sm"
                            disabled={filterCount === 0}
                            onClick={() => {
                              setFilterDomain("all");
                              setNeverOnly(false);
                              setAccountPage(1);
                            }}
                          >
                            Clear
                          </Button>
                        </PopoverFooter>
                      </PopoverContent>
                    </Popover>
                    <Button onClick={() => setCreating(true)}>
                      <RiAddLine data-icon="inline-start" />
                      Create mail account
                    </Button>
                  </PageHeaderActions>
                </PageHeaderRow>
              </PageHeader>
              {filtered.length === 0 ? (
                <Empty className="border border-dashed border-border p-8">
                  <EmptyArt variant="search" />
                  <EmptyHeader>
                    <EmptyTitle>No mail accounts match</EmptyTitle>
                    <EmptyDescription>
                      Nothing fits the current filter. Clear it to see all {accounts.length} mail
                      accounts.
                    </EmptyDescription>
                  </EmptyHeader>
                  <EmptyContent>
                    <Button
                      variant="outline"
                      onClick={() => {
                        setFilterDomain("all");
                        setNeverOnly(false);
                        setAccountPage(1);
                        setSel(0);
                      }}
                    >
                      Clear filter
                    </Button>
                  </EmptyContent>
                </Empty>
              ) : (
                <>
                  <Ledger columns="1fr 6rem 7rem 5rem" minWidth="38rem">
                    <LedgerHeader>
                      <Text render={<span />} size="xs" tone="muted">
                        Address
                      </Text>
                      <Text render={<span />} size="xs" tone="muted">
                        Size
                      </Text>
                      <Text render={<span />} size="xs" tone="muted">
                        Last sign-in
                      </Text>
                      <span />
                    </LedgerHeader>
                    {pageAccounts.map((a, i) => (
                      <LedgerRow
                        key={a.address}
                        selected={i === sel}
                        onMouseEnter={() => setSel(i)}
                      >
                        <LedgerCell>{a.address}</LedgerCell>
                        <Text render={<LedgerCell />} size="sm" tone="muted">
                          {a.size}
                        </Text>
                        <Text
                          render={<LedgerCell />}
                          size="sm"
                          tone={a.last === "never" ? "warning" : "muted"}
                        >
                          {a.last}
                        </Text>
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
                      total={filtered.length}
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
                </>
              )}
              <Section title="Instance support">
                <Empty className="flex-col gap-6 border border-dashed border-border p-6 text-left sm:flex-row sm:gap-10 sm:p-8">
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

          {view === "mail" && (
            <>
              <PageHeader>
                <Crumbs items={[{ label: instance }, { label: "Mail" }]} />
                <PageHeaderRow>
                  <div>
                    <PageHeaderTitle>Mail</PageHeaderTitle>
                    <PageHeaderDescription>
                      What this instance received lately. Open a message to read it and see who
                      authenticated it.
                    </PageHeaderDescription>
                  </div>
                </PageHeaderRow>
              </PageHeader>
              <ScrollArea aria-label="Mail" className="max-h-80 border border-border">
                <Ledger columns="14rem 1fr 4rem" minWidth="38rem" className="border-0">
                  <LedgerHeader>
                    <Text render={<span />} size="xs" tone="muted">
                      From
                    </Text>
                    <Text render={<span />} size="xs" tone="muted">
                      Subject
                    </Text>
                    <Text render={<span />} size="xs" tone="muted">
                      At
                    </Text>
                  </LedgerHeader>
                  {mail.map((m, i) => (
                    <LedgerRow
                      key={m.id}
                      selected={i === sel}
                      onMouseEnter={() => setSel(i)}
                      onClick={() => setOpenMail(m.id)}
                    >
                      <Text
                        render={<LedgerCell />}
                        size="sm"
                        tone={m.unread ? "foreground" : "muted"}
                      >
                        {m.from.replace(/ <.*>/, "")}
                      </Text>
                      <Text
                        render={<LedgerCell />}
                        size="sm"
                        tone={m.unread ? "foreground" : "muted"}
                      >
                        {m.subject}
                      </Text>
                      <Text render={<LedgerCell />} size="sm" tone="muted">
                        {m.at}
                      </Text>
                    </LedgerRow>
                  ))}
                </Ledger>
              </ScrollArea>
              <Hints keys={[["click", "read"]]} />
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
                <Card className="gap-4 px-4 py-4">
                  <CopyField label="SMTP host" value={`smtp.${instance}.haku.example`} />
                  <CopyField label="API key" secret value="hk_live_4f9c2a71e8b34d05a6c1e7b9" />
                </Card>
              </SettingsGroup>
              <SettingsGroup
                title="Advanced"
                hint="Rarely needed. The defaults suit most instances."
                divided
              >
                <Collapsible>
                  <CollapsibleTrigger>Advanced settings</CollapsibleTrigger>
                  <CollapsibleContent>
                    <Card className="mt-3 gap-4 px-4 py-4">
                      <Field>
                        <FieldLabel htmlFor="adv-retention">
                          Keep deleted mail for (days)
                        </FieldLabel>
                        <Input id="adv-retention" inputMode="numeric" defaultValue="30" />
                        <FieldDescription>After this it is removed for good.</FieldDescription>
                      </Field>
                      <Field>
                        <FieldLabel htmlFor="adv-size">Largest message (MB)</FieldLabel>
                        <Input id="adv-size" inputMode="numeric" defaultValue="25" />
                      </Field>
                      <Field orientation="horizontal">
                        <Switch aria-label="Require TLS for incoming mail" defaultChecked />
                        <FieldLabel>Require TLS for incoming mail</FieldLabel>
                      </Field>
                    </Card>
                  </CollapsibleContent>
                </Collapsible>
              </SettingsGroup>
              <SettingsGroup title="Danger zone" hint="Actions that cannot be undone." divided>
                <Card className="gap-0 border-destructive/50 py-0">
                  <div className="flex items-center justify-between gap-6 px-4 py-4">
                    <div className="flex flex-col gap-1">
                      <Text render={<span />}>Delete instance</Text>
                      <Text render={<span />} size="xs" tone="muted">
                        Removes its domains, mail accounts and all mail.
                      </Text>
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

      <Sheet open={message !== null} onOpenChange={(o) => !o && setOpenMail(null)}>
        <SheetContent className="data-[side=right]:sm:max-w-2xl">
          <SheetHeader>
            <SheetTitle>Message</SheetTitle>
            <SheetDescription>Received by {instance}.</SheetDescription>
          </SheetHeader>
          <ScrollArea aria-label="Message" className="flex-1">
            <div className="px-6 pb-6">{message && <MessageViewer message={message} />}</div>
          </ScrollArea>
        </SheetContent>
      </Sheet>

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
            <Kbd>↑ ↓</Kbd>{" "}
            <Text render={<span />} size="xs" tone="muted">
              move
            </Text>
          </span>
          <span>
            <Kbd>enter</Kbd>{" "}
            <Text render={<span />} size="xs" tone="muted">
              run
            </Text>
          </span>
          <span>
            <Kbd>esc</Kbd>{" "}
            <Text render={<span />} size="xs" tone="muted">
              close
            </Text>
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
    </Text>
  );
}
