// The @haku/ui components page: one documented section per component, and the place to prototype new ones.
import { cn } from "@haku/ui/lib/utils";
import { textVariants } from "@haku/ui/components/text";
import { useState } from "react";
import {
  RiAddLine,
  RiDeleteBinLine,
  RiFileCopyLine,
  RiGlobalLine,
  RiMailLine,
  RiMore2Line,
  RiSearchLine,
  RiRefreshLine,
  RiSettings3Line,
} from "@remixicon/react";
import { toast } from "sonner";
import { Alert, AlertAction, AlertDescription, AlertTitle } from "@haku/ui/components/alert";
import { Badge } from "@haku/ui/components/badge";
import {
  Breadcrumb,
  BreadcrumbItem,
  BreadcrumbLink,
  BreadcrumbList,
  BreadcrumbPage,
  BreadcrumbSeparator,
} from "@haku/ui/components/breadcrumb";
import { Button } from "@haku/ui/components/button";
import {
  Card,
  CardContent,
  CardDescription,
  CardHeader,
  CardTitle,
} from "@haku/ui/components/card";
import { Checkbox } from "@haku/ui/components/checkbox";
import { Checklist, ChecklistItem } from "@haku/ui/components/checklist";
import {
  Command,
  CommandFooter,
  CommandGroup,
  CommandInput,
  CommandItem,
  CommandList,
  CommandShortcut,
} from "@haku/ui/components/command";
import {
  Dialog,
  DialogClose,
  DialogContent,
  DialogDescription,
  DialogFooter,
  DialogHeader,
  DialogTitle,
  DialogTrigger,
} from "@haku/ui/components/dialog";
import {
  DropdownMenu,
  DropdownMenuContent,
  DropdownMenuItem,
  DropdownMenuSeparator,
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
import { InputGroup, InputGroupAddon, InputGroupInput } from "@haku/ui/components/input-group";
import { Textarea } from "@haku/ui/components/textarea";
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
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@haku/ui/components/select";
import { Separator } from "@haku/ui/components/separator";
import {
  Sidebar,
  SidebarContent,
  SidebarGroup,
  SidebarGroupLabel,
  SidebarMenu,
  SidebarMenuBadge,
  SidebarMenuButton,
  SidebarMenuItem,
  SidebarMenuSkeleton,
  SidebarProvider,
} from "@haku/ui/components/sidebar";
import { Skeleton } from "@haku/ui/components/skeleton";
import { Divider } from "@haku/ui/components/divider";
import { ProgressBar } from "@haku/ui/components/progress-bar";
import { Sparkline } from "@haku/ui/components/sparkline";
import { Spinner } from "@haku/ui/components/spinner";
import { StatusMark } from "@haku/ui/components/status-mark";
import { Switch } from "@haku/ui/components/switch";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@haku/ui/components/table";
import { Tabs, TabsContent, TabsList, TabsTrigger } from "@haku/ui/components/tabs";
import { Text } from "@haku/ui/components/text";
import { Tooltip, TooltipContent, TooltipTrigger } from "@haku/ui/components/tooltip";
import { CodeBlock } from "@haku/ui/components/code-block";
import { Status, StatusIndicator, StatusLabel } from "@haku/ui/components/status";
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
  AlertDialogTrigger,
} from "@haku/ui/components/alert-dialog";
import { CopyField } from "@haku/ui/components/copy-field";
import { RadioGroup, RadioGroupItem } from "@haku/ui/components/radio-group";
import { SegmentedControl } from "@haku/ui/components/segmented-control";
import { Step, Steps } from "@haku/ui/components/steps";
import { BarChart } from "@haku/ui/components/bar-chart";
import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@haku/ui/components/collapsible";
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
import { ComboboxDemo, PagedLedgerDemo } from "./gallery-demos";
import {
  accounts,
  domains,
  mail,
  messages,
  received14,
  stateWord,
  volume,
  volumeSeries,
} from "./demo-data";

import { Example, makeDoc, numberOf } from "./gallery-kit";
export { slug } from "./gallery-kit";

export const sections = [
  "Alert",
  "Alert dialog",
  "Badge",
  "Bar chart",
  "Breadcrumb",
  "Button",
  "Card",
  "Checkbox",
  "Checklist",
  "Code block",
  "Collapsible",
  "Command",
  "Copy field",
  "Dialog",
  "Divider",
  "Dropdown menu",
  "Empty",
  "Form fields",
  "Kbd",
  "Ledger",
  "Page header",
  "Pagination",
  "Popover",
  "Progress bar",
  "Radio group",
  "Scroll area",
  "Segmented control",
  "Separator",
  "Sidebar",
  "Skeleton",
  "Sparkline",
  "Spinner",
  "Status",
  "Steps",
  "Switch",
  "Table",
  "Tabs",
  "Text",
  "Toast",
  "Tooltip",
] as const;

const Doc = makeDoc(sections);

/** Zero-padded position in `sections`: 01, 02, ... */
export const num = (s: (typeof sections)[number]) => numberOf(sections, s);

const imp = (names: string, file: string) =>
  `import { ${names} } from "@haku/ui/components/${file}"`;

export function ComponentsGallery() {
  const [sel, setSel] = useState(0);

  return (
    <div
      className={cn(
        textVariants({ size: "sm" }),
        "mx-auto flex w-full min-w-0 max-w-4xl flex-col gap-16 px-4 py-6 sm:px-10 sm:py-10",
      )}
    >
      <Doc
        name="Alert"
        use="Tell the user about a problem or a fact that affects what they are doing, with an action when there is one."
        imports={[imp("Alert, AlertTitle, AlertDescription, AlertAction", "alert")]}
      >
        <Example label="Variants" className="flex flex-col gap-3">
          <Alert variant="info">
            <AlertTitle>Haku checks DNS every five minutes</AlertTitle>
            <AlertDescription>
              You can also check a record now from its domain page.
            </AlertDescription>
          </Alert>
          <Alert variant="success">
            <AlertTitle>example.com is verified</AlertTitle>
            <AlertDescription>MX, SPF, DKIM and DMARC all match.</AlertDescription>
          </Alert>
          <Alert variant="warning">
            <AlertTitle>DKIM key is 90 days old</AlertTitle>
            <AlertDescription>Rotate it soon to keep signing mail safely.</AlertDescription>
          </Alert>
          <Alert variant="destructive">
            <AlertTitle>example.com is missing its DMARC record</AlertTitle>
            <AlertDescription>
              Mail from this domain may land in spam until you add it.
            </AlertDescription>
          </Alert>
          <Alert>
            <AlertTitle>Neutral</AlertTitle>
            <AlertDescription>
              The default alert carries the neutral mark, for a note that is neither good nor bad.
            </AlertDescription>
          </Alert>
        </Example>
        <Example label="With an action" className="flex flex-col gap-3">
          <Alert variant="destructive" className="py-4 pr-16!">
            <AlertTitle>example.com is missing its DMARC record</AlertTitle>
            <AlertDescription>
              Mail from this domain may land in spam until you add it.
            </AlertDescription>
            <AlertAction className="top-1/2 right-4 -translate-y-1/2">
              <Button variant="outline" size="sm">
                Fix it
              </Button>
            </AlertAction>
          </Alert>
          <Alert variant="warning" className="py-4 pr-16!">
            <AlertTitle>Your plan is nearly full</AlertTitle>
            <AlertAction className="top-1/2 right-4 -translate-y-1/2">
              <Button variant="outline" size="sm">
                Upgrade
              </Button>
            </AlertAction>
          </Alert>
        </Example>
        <Example label="Title only, and with a list" className="flex flex-col gap-3">
          <Alert variant="success">
            <AlertTitle>Changes saved</AlertTitle>
          </Alert>
          <Alert variant="info">
            <AlertTitle>The DNS check found 2 problems</AlertTitle>
            <AlertDescription>
              <ul className="list-inside list-disc">
                <li>SPF record is missing</li>
                <li>DKIM selector haku1 does not resolve</li>
              </ul>
            </AlertDescription>
          </Alert>
        </Example>
      </Doc>

      <Doc
        name="Alert dialog"
        use="Ask before something destructive or irreversible. It interrupts the user and cannot be dismissed by clicking outside; use Dialog for forms and anything else. For the worst cases, make the user type the name of the resource."
        imports={[
          imp(
            "AlertDialog, AlertDialogTrigger, AlertDialogContent, AlertDialogHeader, AlertDialogTitle, AlertDialogDescription, AlertDialogFooter, AlertDialogCancel, AlertDialogAction",
            "alert-dialog",
          ),
          imp("AlertDialogConfirmField", "alert-dialog"),
        ]}
      >
        <Example label="Confirm">
          <AlertDialog>
            <AlertDialogTrigger render={<Button variant="destructive" />}>
              <RiDeleteBinLine data-icon="inline-start" />
              Revoke key
            </AlertDialogTrigger>
            <AlertDialogContent>
              <AlertDialogHeader>
                <AlertDialogTitle>Revoke this API key?</AlertDialogTitle>
                <AlertDialogDescription>
                  Anything using the key stops working at once. You can create a new key later.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction onClick={() => toast.success("Key revoked")}>
                  Revoke key
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        </Example>
        <Example label="Type to confirm: the action stays disabled until the name matches">
          <AlertDialog>
            <AlertDialogTrigger render={<Button variant="destructive" />}>
              Delete instance
            </AlertDialogTrigger>
            <AlertDialogContent confirmText="acme-main">
              <AlertDialogHeader>
                <AlertDialogTitle>Delete the instance acme-main?</AlertDialogTitle>
                <AlertDialogDescription>
                  This deletes its domains, mail accounts and all mail. It cannot be undone.
                </AlertDialogDescription>
              </AlertDialogHeader>
              <AlertDialogConfirmField />
              <AlertDialogFooter>
                <AlertDialogCancel>Cancel</AlertDialogCancel>
                <AlertDialogAction onClick={() => toast.success("Instance deleted")}>
                  Delete instance
                </AlertDialogAction>
              </AlertDialogFooter>
            </AlertDialogContent>
          </AlertDialog>
        </Example>
      </Doc>

      <Doc
        name="Badge"
        use="A short label next to a name or a value."
        imports={[imp("Badge", "badge")]}
      >
        <Example label="Variants">
          <Badge>Default</Badge>
          <Badge variant="outline">Outline</Badge>
          <Badge variant="destructive">Destructive</Badge>
        </Example>
      </Doc>

      <Doc
        name="Bar chart"
        use="Show how a count, such as mail, moves over time. Built on the shadcn chart (Recharts); bars are dither cells. Give several series to stack them, coloured with theme tokens. Hover a bar for its values; focus the chart and use the arrow keys."
        imports={[
          imp("BarChart", "bar-chart"),
          imp(
            "ChartContainer, ChartTooltip, ChartTooltipContent, ChartLegend, ChartLegendContent",
            "chart",
          ),
        ]}
      >
        <Example label="Mail received per day, one series" className="block">
          <BarChart
            label="Mail received per day, last 7 days"
            series={[{ key: "received", label: "Received", color: "var(--foreground)" }]}
            data={volume["7d"].map((d) => ({
              label: d.label,
              values: { received: Object.values(d.values).reduce((a, b) => a + b, 0) },
            }))}
          />
        </Example>
        <Example label="Stacked by outcome, last 24 hours" className="block">
          <BarChart
            label="Mail volume per hour, last 24 hours"
            series={volumeSeries}
            data={volume["24h"]}
          />
        </Example>
        <Example label="Textures: dotted and solid" className="grid gap-6 sm:grid-cols-2">
          <BarChart
            label="Mail volume, last 7 days (dotted)"
            series={volumeSeries}
            data={volume["7d"]}
            fill="dotted"
            height={120}
          />
          <BarChart
            label="Mail volume, last 7 days (solid)"
            series={volumeSeries}
            data={volume["7d"]}
            fill="solid"
            height={120}
          />
        </Example>
      </Doc>

      <Doc
        name="Breadcrumb"
        use="Show where the current page sits, and let the user go back up."
        imports={[
          imp(
            "Breadcrumb, BreadcrumbList, BreadcrumbItem, BreadcrumbLink, BreadcrumbPage, BreadcrumbSeparator",
            "breadcrumb",
          ),
        ]}
      >
        <Example label="Three levels">
          <Breadcrumb>
            <BreadcrumbList>
              <BreadcrumbItem>
                <BreadcrumbLink href="#breadcrumb">main</BreadcrumbLink>
              </BreadcrumbItem>
              <BreadcrumbSeparator />
              <BreadcrumbItem>
                <BreadcrumbLink href="#breadcrumb">Domains</BreadcrumbLink>
              </BreadcrumbItem>
              <BreadcrumbSeparator />
              <BreadcrumbItem>
                <BreadcrumbPage>example.com</BreadcrumbPage>
              </BreadcrumbItem>
            </BreadcrumbList>
          </Breadcrumb>
        </Example>
      </Doc>

      <Doc
        name="Button"
        use="Start an action. Use the default variant for the one main action in a view and outline for the rest."
        imports={[imp("Button", "button")]}
      >
        <Example label="Variants">
          <Button>
            <RiAddLine data-icon="inline-start" />
            Add domain
          </Button>
          <Button variant="outline">Check now</Button>
          <Button variant="destructive">
            <RiDeleteBinLine data-icon="inline-start" />
            Remove
          </Button>
          <Button variant="link">Link</Button>
        </Example>
        <Example label="Sizes">
          <Button size="sm">Small</Button>
          <Button>Default</Button>
          <Button size="lg">Large</Button>
          <Button variant="outline" size="icon-sm" aria-label="Refresh">
            <RiRefreshLine />
          </Button>
          <Button variant="outline" size="icon" aria-label="Copy">
            <RiFileCopyLine />
          </Button>
        </Example>
        <Example label="Disabled">
          <Button disabled>Default</Button>
          <Button variant="outline" disabled>
            Outline
          </Button>
          <Button variant="destructive" disabled>
            Destructive
          </Button>
        </Example>
      </Doc>

      <Doc
        name="Card"
        use="Group one resource or task, or show one figure."
        imports={[imp("Card, CardHeader, CardTitle, CardDescription, CardContent", "card")]}
      >
        <Example label="With a header, and as a stat" className="grid gap-4 sm:grid-cols-2">
          <Card>
            <CardHeader>
              <CardTitle>Received today</CardTitle>
              <CardDescription>+12% on yesterday</CardDescription>
            </CardHeader>
            <CardContent>
              <Text variant="stat">1,284</Text>
            </CardContent>
          </Card>
          <Card className="gap-2 px-4 py-4">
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
          </Card>
        </Example>
      </Doc>

      <Doc
        name="Checkbox"
        use="Let the user turn one option on or off in a form. Drawn as [ ] and [x]."
        imports={[imp("Checkbox", "checkbox")]}
      >
        <Example
          label="Checked, unchecked and disabled"
          className="flex flex-wrap items-center gap-8"
        >
          <label htmlFor="cb-dmarc" className="flex items-center gap-3">
            <Checkbox id="cb-dmarc" defaultChecked /> Send DMARC reports
          </label>
          <label htmlFor="cb-catch" className="flex items-center gap-3">
            <Checkbox id="cb-catch" /> Catch-all
          </label>
          <label
            htmlFor="cb-off"
            className={cn(textVariants({ tone: "muted" }), "flex items-center gap-3")}
          >
            <Checkbox id="cb-off" disabled /> Disabled
          </label>
        </Example>
      </Doc>

      <Doc
        name="Checklist"
        use="Show setup steps as a read-only list: + for done, - for to do. It is not an input; use Checkbox to let the user toggle something."
        imports={[imp("Checklist, ChecklistItem", "checklist"), imp("ProgressBar", "progress-bar")]}
      >
        <Example label="Steps and progress" className="grid gap-8 sm:grid-cols-2">
          <Checklist>
            <ChecklistItem done>Create an instance</ChecklistItem>
            <ChecklistItem done>Add a domain</ChecklistItem>
            <ChecklistItem>Publish the DNS records</ChecklistItem>
          </Checklist>
          <div className="flex flex-col justify-center gap-4">
            <ProgressBar
              label="Setup"
              value={3}
              max={5}
              segments={5}
              valueText="3 of 5"
              color="var(--success)"
            />
          </div>
        </Example>
      </Doc>

      <Doc
        name="Code block"
        use="Show source, a command or a config file the reader will copy. Colours follow the theme."
        imports={['import { CodeBlock } from "@haku/ui/components/code-block"']}
      >
        <Example label="With a filename and line numbers" className="flex flex-col gap-4">
          <CodeBlock
            filename="Add a domain"
            language="typescript"
            lineNumbers
            code={`const domain = await haku.domains.create({
  name: "example.com",
  verify: true,
});`}
          />
        </Example>
        <Example label="Shell command" className="flex flex-col gap-4">
          <CodeBlock language="bash" code="bun run --filter @haku/ui dev" />
        </Example>
        <Example label="Bare, for a one-line snippet" className="flex flex-col gap-4">
          <CodeBlock bare language="json" code={'{ "ttl": 3600 }'} />
        </Example>
      </Doc>

      <Doc
        name="Collapsible"
        use="Hide detail most people do not need, such as advanced settings or raw headers. The trigger keeps its place; the panel opens under it."
        imports={[imp("Collapsible, CollapsibleTrigger, CollapsibleContent", "collapsible")]}
      >
        <Example label="Closed by default" className="block">
          <Collapsible>
            <CollapsibleTrigger>Advanced settings</CollapsibleTrigger>
            <CollapsibleContent>
              <div
                className={cn(
                  textVariants({ size: "xs" }),
                  "mt-3 flex flex-col gap-1 border border-border px-4 py-3",
                )}
              >
                <span>Retention: 365 days</span>
                <span>Maximum message size: 25 MB</span>
              </div>
            </CollapsibleContent>
          </Collapsible>
        </Example>
        <Example label="Open by default" className="block">
          <Collapsible defaultOpen>
            <CollapsibleTrigger>Raw headers</CollapsibleTrigger>
            <CollapsibleContent>
              <CodeBlock
                className="mt-3"
                language="text"
                filename="Headers"
                code={mail[0]?.raw.split("\n\n")[0] ?? ""}
              />
            </CollapsibleContent>
          </Collapsible>
        </Example>
      </Doc>

      <Doc
        name="Command"
        use="The ⌘K menu: go to a page or run an action by typing. Inline here; CommandDialog opens it over the page."
        imports={[
          imp(
            "Command, CommandInput, CommandList, CommandGroup, CommandItem, CommandShortcut, CommandFooter, CommandDialog",
            "command",
          ),
        ]}
      >
        <Example label="Inline" className="flex">
          <Command className="max-w-lg border border-input">
            <CommandInput placeholder="Search or run a command" />
            <CommandList>
              <CommandGroup heading="Go to">
                <CommandItem>
                  <RiGlobalLine />
                  Domains
                  <CommandShortcut>⌘1</CommandShortcut>
                </CommandItem>
                <CommandItem>
                  <RiMailLine />
                  Mail accounts
                </CommandItem>
              </CommandGroup>
              <CommandGroup heading="Actions">
                <CommandItem>
                  <RiAddLine />
                  Add domain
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
            </CommandFooter>
          </Command>
        </Example>
      </Doc>

      <Doc
        name="Copy field"
        use="Show a value the user will paste somewhere else: a DNS record value, an SMTP host, an API key. Mark a key as secret to hide it until revealed; copying works either way."
        imports={[imp("CopyField", "copy-field")]}
      >
        <Example label="With a label, and secret" className="grid gap-6 sm:grid-cols-2">
          <CopyField label="SMTP host" value="smtp.haku.example" />
          <CopyField label="API key" secret value="hk_live_4f9c2a71e8b34d05a6c1" />
          <CopyField
            aria-label="SPF record"
            value="v=spf1 include:haku.example ~all"
            className="col-span-2"
          />
        </Example>
      </Doc>

      <Doc
        name="Dialog"
        use="Ask for a decision or a short form without leaving the page."
        imports={[
          imp(
            "Dialog, DialogTrigger, DialogContent, DialogHeader, DialogTitle, DialogDescription, DialogFooter, DialogClose",
            "dialog",
          ),
        ]}
      >
        <Example label="Confirmation">
          <Dialog>
            <DialogTrigger render={<Button variant="outline" />}>Open dialog</DialogTrigger>
            <DialogContent>
              <DialogHeader>
                <DialogTitle>Remove example.com?</DialogTitle>
                <DialogDescription>
                  Mail accounts on this domain stop receiving mail.
                </DialogDescription>
              </DialogHeader>
              <DialogFooter>
                <DialogClose render={<Button variant="outline" />}>Cancel</DialogClose>
                <Button variant="destructive">Remove domain</Button>
              </DialogFooter>
            </DialogContent>
          </Dialog>
        </Example>
      </Doc>

      <Doc
        name="Divider"
        use="Separate two groups of content with a rule whose ends fade out in dither. Use it sparingly; a Separator is enough most of the time."
        imports={[imp("Divider", "divider")]}
      >
        <Example label="Horizontal" className="flex flex-col gap-6">
          <Divider color="var(--foreground)" strength={0.4} />
          <Divider color="var(--success)" strength={0.5} />
        </Example>
        <Example label="With a label" className="flex flex-col gap-6">
          <Divider label="or" color="var(--foreground)" strength={0.4} />
        </Example>
        <Example label="Vertical" className="flex h-20 items-stretch gap-6">
          <span className="self-center">Domains</span>
          <Divider orientation="vertical" color="var(--foreground)" strength={0.4} />
          <span className="self-center">Mail accounts</span>
        </Example>
      </Doc>

      <Doc
        name="Dropdown menu"
        use="Offer a short list of actions or choices from a button."
        imports={[
          imp(
            "DropdownMenu, DropdownMenuTrigger, DropdownMenuContent, DropdownMenuItem, DropdownMenuSeparator",
            "dropdown-menu",
          ),
        ]}
      >
        <Example label="Actions, with a destructive item">
          <DropdownMenu>
            <DropdownMenuTrigger
              render={<Button variant="outline" size="icon" aria-label="More" />}
            >
              <RiMore2Line />
            </DropdownMenuTrigger>
            <DropdownMenuContent>
              <DropdownMenuItem>
                <RiFileCopyLine /> Copy value
              </DropdownMenuItem>
              <DropdownMenuItem>
                <RiRefreshLine /> Check again
              </DropdownMenuItem>
              <DropdownMenuSeparator />
              <DropdownMenuItem variant="destructive">
                <RiDeleteBinLine /> Remove
              </DropdownMenuItem>
            </DropdownMenuContent>
          </DropdownMenu>
        </Example>
      </Doc>

      <Doc
        name="Empty"
        use="Fill a list or page that has nothing in it yet, and say what to do next. EmptyArt has ASCII art for mail, search, error and domains."
        imports={[
          imp("Empty, EmptyArt, EmptyHeader, EmptyTitle, EmptyDescription, EmptyContent", "empty"),
        ]}
      >
        <Example label="Mail: no accounts yet" className="flex flex-col">
          <Empty className="border border-dashed border-border">
            <EmptyArt variant="mail" />
            <EmptyHeader>
              <EmptyTitle>No mail accounts yet</EmptyTitle>
              <EmptyDescription>
                Create one to start receiving mail at mail.studio.
              </EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button variant="outline">Create mail account</Button>
            </EmptyContent>
          </Empty>
        </Example>
        <Example label="Search: no results" className="flex flex-col">
          <Empty className="border border-dashed border-border">
            <EmptyArt variant="search" />
            <EmptyHeader>
              <EmptyTitle>No domains match "exmple"</EmptyTitle>
              <EmptyDescription>Check the spelling or clear the search.</EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button variant="outline">Clear search</Button>
            </EmptyContent>
          </Empty>
        </Example>
        <Example label="Error: could not load" className="flex flex-col">
          <Empty className="border border-dashed border-border">
            <EmptyArt variant="error" />
            <EmptyHeader>
              <EmptyTitle>Could not load the domains</EmptyTitle>
              <EmptyDescription>The server did not answer. Nothing was changed.</EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button variant="outline">Try again</Button>
            </EmptyContent>
          </Empty>
        </Example>
        <Example label="Setup: no domains" className="flex flex-col">
          <Empty className="border border-dashed border-border">
            <EmptyArt variant="domains" />
            <EmptyHeader>
              <EmptyTitle>Add your first domain</EmptyTitle>
              <EmptyDescription>
                Haku shows the DNS records to publish once a domain is added.
              </EmptyDescription>
            </EmptyHeader>
            <EmptyContent>
              <Button>Add domain</Button>
            </EmptyContent>
          </Empty>
        </Example>
      </Doc>

      <Doc
        name="Form fields"
        use="Collect text or a choice, with a label and a hint. A red border and a hint show what is wrong."
        imports={[
          imp("Field, FieldGroup, FieldLabel, FieldDescription", "field"),
          imp("Input", "input"),
          imp("Textarea", "textarea"),
          imp("Select, SelectTrigger, SelectValue, SelectContent, SelectItem", "select"),
          imp("InputGroup, InputGroupAddon, InputGroupInput", "input-group"),
          imp(
            "Combobox, ComboboxInput, ComboboxContent, ComboboxList, ComboboxItem, ComboboxEmpty",
            "combobox",
          ),
        ]}
      >
        <Example label="Default, invalid, select and textarea" className="block">
          <FieldGroup className="max-w-md">
            <Field>
              <FieldLabel htmlFor="g-domain">Domain</FieldLabel>
              <Input id="g-domain" placeholder="example.org" />
              <FieldDescription>Without www or a path.</FieldDescription>
            </Field>
            <Field>
              <FieldLabel htmlFor="g-bad">Address</FieldLabel>
              <Input id="g-bad" aria-invalid defaultValue="hello@" />
              <FieldDescription className={textVariants({ tone: "destructive" })}>
                Add the domain after @.
              </FieldDescription>
            </Field>
            <Field>
              <FieldLabel htmlFor="g-instance">Instance</FieldLabel>
              <Select defaultValue="main">
                <SelectTrigger id="g-instance">
                  <SelectValue />
                </SelectTrigger>
                <SelectContent>
                  <SelectItem value="main">main</SelectItem>
                  <SelectItem value="support">support</SelectItem>
                </SelectContent>
              </Select>
            </Field>
            <Field>
              <FieldLabel htmlFor="g-note">Note</FieldLabel>
              <Textarea id="g-note" placeholder="Why this account exists" />
            </Field>
          </FieldGroup>
        </Example>
        <Example label="Combobox: pick from a long list by typing (for a short list use Select)">
          <ComboboxDemo />
        </Example>
        <Example label="Input group" className="block">
          <InputGroup className="max-w-md">
            <InputGroupAddon>
              <RiSearchLine />
            </InputGroupAddon>
            <InputGroupInput placeholder="Search domains" />
            <InputGroupAddon align="inline-end">3 domains</InputGroupAddon>
          </InputGroup>
        </Example>
      </Doc>

      <Doc
        name="Kbd"
        use="Show a key a person can press, next to the thing it does."
        imports={[imp("Kbd, KbdGroup", "kbd")]}
      >
        <Example label="Single keys and a chord">
          <KbdGroup>
            <Kbd>⌘</Kbd>
            <Kbd>K</Kbd>
          </KbdGroup>
          <Kbd>↑ ↓</Kbd>
          <Kbd>enter</Kbd>
          <Kbd>esc</Kbd>
        </Example>
      </Doc>

      <Doc
        name="Ledger"
        use="The default list for resources: text rows on a shared grid. Use Table only for dense data."
        imports={[imp("Ledger, LedgerHeader, LedgerRow, LedgerCell, LedgerActions", "ledger")]}
      >
        <Example label="Hover moves the › caret" className="block p-4">
          <Ledger columns="1fr 9rem 6rem 1rem" minWidth="38rem">
            <LedgerHeader>
              <span>Domain</span>
              <span>Status</span>
              <span>Records</span>
              <span />
            </LedgerHeader>
            {domains.map((d, i) => (
              <LedgerRow key={d.name} selected={i === sel} onMouseEnter={() => setSel(i)}>
                <LedgerCell>{d.name}</LedgerCell>
                <LedgerCell>
                  <StatusMark state={d.state}>{stateWord[d.state]}</StatusMark>
                </LedgerCell>
                <LedgerCell className={textVariants({ tone: "muted" })}>
                  {d.records.length}
                </LedgerCell>
                <LedgerActions>
                  <RiMore2Line className={cn(textVariants({ tone: "muted" }), "size-4")} />
                </LedgerActions>
              </LedgerRow>
            ))}
          </Ledger>
        </Example>
      </Doc>

      <Doc
        name="Page header"
        use="Open every console page: breadcrumb, title, one-line description and the page's actions."
        imports={[
          imp(
            "PageHeader, PageHeaderRow, PageHeaderTitle, PageHeaderDescription, PageHeaderActions",
            "page-header",
          ),
        ]}
      >
        <Example label="With a status and an action" className="block">
          <PageHeader>
            <Breadcrumb>
              <BreadcrumbList>
                <BreadcrumbItem>
                  <BreadcrumbLink href="#page-header">main</BreadcrumbLink>
                </BreadcrumbItem>
                <BreadcrumbSeparator />
                <BreadcrumbItem>
                  <BreadcrumbPage>Domains</BreadcrumbPage>
                </BreadcrumbItem>
              </BreadcrumbList>
            </Breadcrumb>
            <PageHeaderRow>
              <div>
                <PageHeaderTitle>
                  example.com <StatusMark state="failing">Missing</StatusMark>
                </PageHeaderTitle>
                <PageHeaderDescription>
                  Publish these records at your DNS provider. Haku checks them every five minutes.
                </PageHeaderDescription>
              </div>
              <PageHeaderActions>
                <Button variant="outline">Check now</Button>
              </PageHeaderActions>
            </PageHeaderRow>
          </PageHeader>
        </Example>
      </Doc>

      <Doc
        name="Pagination"
        use="Move through a Ledger that has more rows than fit: page numbers when people jump around. Always show how many rows there are."
        imports={[
          imp(
            "Pagination, PaginationContent, PaginationItem, PaginationLink, PaginationPrevious, PaginationNext, PaginationEllipsis",
            "pagination",
          ),
          imp("PaginationSummary, paginationRange", "pagination"),
        ]}
      >
        <Example label="Pages: 312 messages, 25 a page" className="flex">
          <PagedLedgerDemo />
        </Example>
      </Doc>

      <Doc
        name="Popover"
        use="Hold a small form or a few controls next to the thing they change, such as the filter of a list. For a list of actions use Dropdown menu; for a question that blocks use Dialog."
        imports={[
          imp(
            "Popover, PopoverTrigger, PopoverContent, PopoverHeader, PopoverTitle, PopoverDescription, PopoverFooter",
            "popover",
          ),
        ]}
      >
        <Example label="A filter">
          <Popover>
            <PopoverTrigger render={<Button variant="outline" />}>Filter</PopoverTrigger>
            <PopoverContent align="start">
              <PopoverHeader>
                <PopoverTitle>Filter mail accounts</PopoverTitle>
                <PopoverDescription>Show only the accounts that match.</PopoverDescription>
              </PopoverHeader>
              <Field orientation="horizontal">
                <Checkbox id="popover-never" />
                <FieldLabel htmlFor="popover-never">Never signed in</FieldLabel>
              </Field>
              <PopoverFooter>
                <Button variant="outline" size="sm">
                  Clear
                </Button>
              </PopoverFooter>
            </PopoverContent>
          </Popover>
        </Example>
      </Doc>

      <Doc
        name="Progress bar"
        use="Show how far a task has got, or how full something is, as a bar of dither cells. Use it for storage and setup; without a value a dithered band sweeps across the track, like Skeleton."
        imports={[imp("ProgressBar", "progress-bar")]}
      >
        <Example label="Value, in semantic colours" className="flex flex-col gap-6">
          <ProgressBar
            label="Storage"
            value={14}
            color="var(--foreground)"
            valueText="1.4 of 10 GB"
          />
          <ProgressBar label="Setup" value={60} color="var(--success)" />
          <ProgressBar label="Bounce rate" value={82} color="var(--destructive)" />
        </Example>
        <Example label="Segmented" className="flex flex-col gap-6">
          <ProgressBar
            label="Setup steps"
            value={3}
            max={5}
            segments={5}
            color="var(--success)"
            valueText="3 of 5"
          />
        </Example>
        <Example label="Stacked parts" className="flex flex-col gap-6">
          <ProgressBar
            label="Storage by kind"
            max={10}
            unit=" GB"
            parts={[
              { label: "Mail", value: 3, color: "var(--foreground)" },
              { label: "Attachments", value: 2, color: "var(--info)" },
              { label: "Trash", value: 1, color: "var(--warning)" },
            ]}
          />
        </Example>
        <Example label="Indeterminate" className="flex flex-col gap-6">
          <ProgressBar label="Checking DNS" color="var(--foreground)" />
        </Example>
      </Doc>

      <Doc
        name="Radio group"
        use="Choose exactly one of a few options that all deserve to be visible. For two options that are on or off, use Switch; for a longer list, Select."
        imports={[imp("RadioGroup, RadioGroupItem", "radio-group")]}
      >
        <Example label="With labels, and a disabled option" className="flex flex-col gap-6">
          <RadioGroup defaultValue="invite" aria-label="How the account gets its password">
            <Field orientation="horizontal">
              <RadioGroupItem value="invite" id="radio-invite" />
              <FieldLabel htmlFor="radio-invite">Send an invite by email</FieldLabel>
            </Field>
            <Field orientation="horizontal">
              <RadioGroupItem value="password" id="radio-password" />
              <FieldLabel htmlFor="radio-password">Set a password now</FieldLabel>
            </Field>
            <Field orientation="horizontal" data-disabled="true">
              <RadioGroupItem value="sso" id="radio-sso" disabled />
              <FieldLabel htmlFor="radio-sso">Sign in with GitHub (not configured)</FieldLabel>
            </Field>
          </RadioGroup>
        </Example>
      </Doc>

      <Doc
        name="Scroll area"
        use="Keep long content, such as a ledger or source, in a box of fixed height with a thin scrollbar in the theme's colours. Give it a height and an aria-label."
        imports={[imp("ScrollArea", "scroll-area")]}
      >
        <Example label="A long ledger" className="block">
          <ScrollArea aria-label="Mail" className="h-56 border border-border">
            <Ledger
              columns="14rem 1fr 4rem"
              minWidth="38rem"
              className={cn(textVariants({ size: "xs" }), "border-0")}
            >
              <LedgerHeader>
                <span>From</span>
                <span>Subject</span>
                <span>At</span>
              </LedgerHeader>
              {messages.slice(0, 30).map((m) => (
                <LedgerRow key={m.id}>
                  <LedgerCell>{m.from}</LedgerCell>
                  <LedgerCell>{m.subject}</LedgerCell>
                  <LedgerCell className={textVariants({ tone: "muted" })}>{m.at}</LedgerCell>
                </LedgerRow>
              ))}
            </Ledger>
          </ScrollArea>
        </Example>
        <Example label="Both directions" className="block">
          <ScrollArea
            aria-label="Wide content"
            orientation="both"
            className="h-32 border border-border"
          >
            <pre className={cn(textVariants({ size: "xs" }), "w-code px-4 py-3")}>
              {Array.from(
                { length: 20 },
                (_, i) => `${String(i + 1).padStart(2, "0")}  ${"mail ".repeat(24)}`,
              ).join("\n")}
            </pre>
          </ScrollArea>
        </Example>
      </Doc>

      <Doc
        name="Segmented control"
        use="Pick one value from two to five short choices that change what is shown, such as a time range. It applies at once."
        imports={[imp("SegmentedControl", "segmented-control")]}
      >
        <Example
          label="Time range, and a disabled option"
          className="flex flex-wrap items-center gap-8"
        >
          <SegmentedControl
            aria-label="Time range"
            defaultValue="7d"
            options={[
              { value: "24h", label: "24h" },
              { value: "7d", label: "7d" },
              { value: "30d", label: "30d" },
            ]}
          />
          <SegmentedControl
            aria-label="Sort by"
            defaultValue="new"
            options={[
              { value: "new", label: "Newest" },
              { value: "old", label: "Oldest" },
              { value: "big", label: "Largest", disabled: true },
            ]}
          />
        </Example>
      </Doc>

      <Doc
        name="Separator"
        use="Draw a thin rule between two groups of content."
        imports={[imp("Separator", "separator")]}
      >
        <Example label="Horizontal" className="block">
          <Separator />
        </Example>
      </Doc>

      <Doc
        name="Sidebar"
        use="The console's navigation: instance picker, search and page links, with the signed-in user at the foot."
        imports={[
          imp(
            "SidebarProvider, Sidebar, SidebarHeader, SidebarContent, SidebarGroup, SidebarMenu, SidebarMenuItem, SidebarMenuButton, SidebarMenuBadge, SidebarFooter, SidebarInset",
            "sidebar",
          ),
        ]}
      >
        <Example label="Active item with a › caret, and counts" className="block p-0">
          <SidebarProvider className="h-72 min-h-0">
            <Sidebar collapsible="none" className="border-r border-sidebar-border">
              <SidebarContent className="px-2 pt-2">
                <SidebarGroup>
                  <SidebarGroupLabel>Instance main</SidebarGroupLabel>
                  <SidebarMenu>
                    {(
                      [
                        ["Overview", RiGlobalLine, undefined, true],
                        ["Domains", RiGlobalLine, 3, false],
                        ["Mail accounts", RiMailLine, 3, false],
                        ["Settings", RiSettings3Line, undefined, false],
                      ] as const
                    ).map(([label, Icon, count, active]) => (
                      <SidebarMenuItem key={label}>
                        <SidebarMenuButton isActive={active}>
                          <Icon />
                          <span>{label}</span>
                        </SidebarMenuButton>
                        {count !== undefined && <SidebarMenuBadge>{count}</SidebarMenuBadge>}
                      </SidebarMenuItem>
                    ))}
                  </SidebarMenu>
                </SidebarGroup>
              </SidebarContent>
            </Sidebar>
          </SidebarProvider>
        </Example>
        <Example label="Loading" className="block p-0">
          <SidebarProvider className="h-40 min-h-0">
            <Sidebar collapsible="none" className="border-r border-sidebar-border">
              <SidebarContent className="px-2 pt-2">
                <SidebarGroup>
                  <SidebarMenu>
                    {[0, 1, 2].map((i) => (
                      <SidebarMenuItem key={i}>
                        <SidebarMenuSkeleton showIcon />
                      </SidebarMenuItem>
                    ))}
                  </SidebarMenu>
                </SidebarGroup>
              </SidebarContent>
            </Sidebar>
          </SidebarProvider>
        </Example>
      </Doc>

      <Doc
        name="Skeleton"
        use="Hold the place of content that is still loading. Drawn in dither; sweeps a band across, and holds still under reduced motion."
        imports={[imp("Skeleton", "skeleton")]}
      >
        <Example label="Block, text lines and circle" className="flex flex-col items-start gap-4">
          <Skeleton className="h-8 w-64" />
          <Skeleton shape="text" lines={3} className="w-64" />
          <Skeleton shape="circle" size={40} />
        </Example>
        <Example label="Colours" className="flex flex-col items-start gap-4">
          <Skeleton className="h-4 w-64" color="var(--foreground)" />
          <Skeleton className="h-4 w-64" color="var(--success)" />
          <Skeleton className="h-4 w-64" color="var(--destructive)" />
        </Example>
        <Example label="Still" className="flex flex-col items-start gap-4">
          <Skeleton className="h-4 w-64" animation="none" />
        </Example>
      </Doc>

      <Doc
        name="Sparkline"
        use="Show a trend in a stat card or table row, without axes: a solid line over a dithered fill, built on the chart primitive. Set interactive to read a value on hover or with the arrow keys."
        imports={[imp("Sparkline", "sparkline")]}
      >
        <Example label="Mail received over 14 days" className="block max-w-sm">
          <Sparkline
            data={received14}
            label="Mail received per day, last 14 days"
            color="var(--foreground)"
            height={40}
            interactive
            labels={received14.map((_, index) => `Day ${index + 1}`)}
          />
        </Example>
        <Example label="Colours" className="grid gap-6 sm:grid-cols-3">
          <Sparkline data={received14} label="Delivered" color="var(--success)" height={32} />
          <Sparkline
            data={[...received14].reverse()}
            label="Bounced"
            color="var(--destructive)"
            height={32}
          />
          <Sparkline
            data={received14}
            label="Line only"
            color="var(--foreground)"
            height={32}
            area={false}
          />
        </Example>
      </Doc>

      <Doc
        name="Spinner"
        use="Show that something is in progress. A braille spinner; it holds still under reduced motion."
        imports={[imp("Spinner", "spinner")]}
      >
        <Example label="Alone and with text">
          <Spinner />
          <span className={cn(textVariants({ tone: "warning" }), "flex items-center gap-2")}>
            <Spinner /> Checking DKIM…
          </span>
        </Example>
      </Doc>

      <Doc
        name="Status"
        use="Show a resource's state. Status is a glowing dot with a label; StatusMark sits inline in a row and turns into a Spinner while pending."
        imports={[
          imp("Status, StatusIndicator, StatusLabel", "status"),
          imp("StatusMark", "status-mark"),
        ]}
      >
        <Example label="Status">
          {(["online", "degraded", "offline", "maintenance"] as const).map((s) => (
            <Status key={s} status={s}>
              <StatusIndicator />
              <StatusLabel />
            </Status>
          ))}
        </Example>
        <Example label="StatusMark">
          {(["ok", "pending", "failing", "info"] as const).map((s) => (
            <StatusMark key={s} state={s}>
              {stateWord[s]}
            </StatusMark>
          ))}
        </Example>
      </Doc>

      <Doc
        name="Steps"
        use="Show where the user is in a flow with a fixed order, such as setting up a domain. It shows progress and does not navigate; the page owns what happens on each step."
        imports={[imp("Steps, Step", "steps")]}
      >
        <Example label="Horizontal" className="flex flex-col gap-6">
          <Steps current={1} aria-label="Domain setup">
            <Step label="Add the domain" />
            <Step label="Publish DNS records" />
            <Step label="Verify" />
            <Step label="Send a test message" />
          </Steps>
        </Example>
        <Example label="Vertical, with descriptions">
          <Steps current={2} orientation="vertical" aria-label="Domain setup">
            <Step label="Add the domain" description="example.com" />
            <Step label="Publish DNS records" description="Four records at your DNS provider." />
            <Step label="Verify" description="Haku checks every five minutes." />
            <Step label="Send a test message" />
          </Steps>
        </Example>
      </Doc>

      <Doc
        name="Switch"
        use="Turn a setting on or off straight away. The state is written out as [OFF] or [ON], and the on state is filled."
        imports={[imp("Switch", "switch")]}
      >
        <Example label="On, off and disabled">
          <Switch defaultChecked aria-label="On" />
          <Switch aria-label="Off" />
          <Switch disabled aria-label="Disabled" />
        </Example>
      </Doc>

      <Doc
        name="Table"
        use="Show dense, comparable data in columns. For ordinary lists of resources, use Ledger."
        imports={[imp("Table, TableHeader, TableBody, TableRow, TableHead, TableCell", "table")]}
      >
        <Example label="Inside a card" className="block p-4">
          <Card className="gap-0 py-0">
            <Table>
              <TableHeader>
                <TableRow>
                  <TableHead>Address</TableHead>
                  <TableHead>Size</TableHead>
                  <TableHead>Last sign-in</TableHead>
                </TableRow>
              </TableHeader>
              <TableBody>
                {accounts.map((a) => (
                  <TableRow key={a.address}>
                    <TableCell>{a.address}</TableCell>
                    <TableCell className={textVariants({ tone: "muted" })}>{a.size}</TableCell>
                    <TableCell className={textVariants({ tone: "muted" })}>{a.last}</TableCell>
                  </TableRow>
                ))}
              </TableBody>
            </Table>
          </Card>
        </Example>
      </Doc>

      <Doc
        name="Tabs"
        use="Switch between views of the same resource without leaving the page."
        imports={[imp("Tabs, TabsList, TabsTrigger, TabsContent", "tabs")]}
      >
        <Example label="Three tabs" className="block">
          <Tabs defaultValue="records">
            <TabsList>
              <TabsTrigger value="records">Records</TabsTrigger>
              <TabsTrigger value="accounts">Accounts</TabsTrigger>
              <TabsTrigger value="log">Log</TabsTrigger>
            </TabsList>
            <TabsContent value="records" className={cn(textVariants({ tone: "muted" }), "pt-4")}>
              Four records.
            </TabsContent>
            <TabsContent value="accounts" className={cn(textVariants({ tone: "muted" }), "pt-4")}>
              Three accounts.
            </TabsContent>
            <TabsContent value="log" className={cn(textVariants({ tone: "muted" }), "pt-4")}>
              Nothing yet.
            </TabsContent>
          </Tabs>
        </Example>
      </Doc>

      <Doc
        name="Text"
        use="Set every piece of text through one scale: a variant for its role, a fixed size and a tone. Reach for it before writing text classes by hand."
        imports={[imp("Text", "text")]}
      >
        <Example label="Variants" className="flex flex-col items-start gap-3">
          <Text variant="heading" level={3}>
            Heading: a title in sentence case
          </Text>
          <Text variant="kicker" level={3}>
            Kicker: a section heading
          </Text>
          <Text variant="body">Body: running text in the default colour.</Text>
          <Text variant="muted">Muted: secondary running text.</Text>
          <Text variant="label">Label: the name of a field or a value</Text>
          <Text variant="caption">Caption: small print next to something else</Text>
          <Text variant="code">bun run dev</Text>
          <Text variant="stat">1,284</Text>
        </Example>
        <Example label="Sizes" className="flex flex-col items-start gap-3">
          {(["xs", "sm", "md", "lg", "xl"] as const).map((size) => (
            <Text key={size} size={size}>
              {size}: Haku checks DNS every five minutes
            </Text>
          ))}
        </Example>
        <Example label="Tones">
          {(["foreground", "muted", "success", "warning", "destructive", "info"] as const).map(
            (tone) => (
              <Text key={tone} tone={tone}>
                {tone}
              </Text>
            ),
          )}
        </Example>
      </Doc>

      <Doc
        name="Toast"
        use="Confirm a quick action, or report a failure that needs no decision."
        imports={[imp("Toaster", "sonner"), `import { toast } from "sonner"`]}
      >
        <Example label="Success, message, error and loading">
          <Button variant="outline" onClick={() => toast.success("Copied MX value")}>
            Success
          </Button>
          <Button variant="outline" onClick={() => toast("Checking all records…")}>
            Message
          </Button>
          <Button variant="outline" onClick={() => toast.error("Could not reach the DNS resolver")}>
            Error
          </Button>
          <Button
            variant="outline"
            onClick={() => {
              const id = toast.loading("Checking DKIM…");
              setTimeout(() => toast.success("DKIM verified", { id }), 2500);
            }}
          >
            Loading
          </Button>
          <Button
            variant="outline"
            onClick={() =>
              toast.promise(new Promise((resolve) => setTimeout(resolve, 2500)), {
                loading: "Publishing records…",
                success: "Records published",
                error: "Could not publish records",
              })
            }
          >
            Promise
          </Button>
        </Example>
      </Doc>

      <Doc
        name="Tooltip"
        use="Name an icon-only control, or add a short hint on hover or focus."
        imports={[imp("Tooltip, TooltipTrigger, TooltipContent", "tooltip")]}
      >
        <Example label="On an icon button">
          <Tooltip>
            <TooltipTrigger render={<Button variant="outline" size="icon" aria-label="Copy" />}>
              <RiFileCopyLine />
            </TooltipTrigger>
            <TooltipContent>Copy value</TooltipContent>
          </Tooltip>
        </Example>
      </Doc>
    </div>
  );
}
