import "./preview.css";
import { StrictMode, useEffect, useState, type ReactNode } from "react";
import { createRoot } from "react-dom/client";
import {
  RiAddLine,
  RiAlertLine,
  RiDeleteBinLine,
  RiMore2Line,
  RiRefreshLine,
} from "@remixicon/react";
import { Alert, AlertDescription, AlertTitle } from "@haku/ui/components/alert";
import { Button } from "@haku/ui/components/button";
import {
  Card,
  CardAction,
  CardContent,
  CardDescription,
  CardFooter,
  CardHeader,
  CardTitle,
} from "@haku/ui/components/card";
import { Checkbox } from "@haku/ui/components/checkbox";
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
  DropdownMenuLabel,
  DropdownMenuSeparator,
  DropdownMenuTrigger,
} from "@haku/ui/components/dropdown-menu";
import {
  Field,
  FieldDescription,
  FieldError,
  FieldGroup,
  FieldLabel,
} from "@haku/ui/components/field";
import { Input } from "@haku/ui/components/input";
import { Label } from "@haku/ui/components/label";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@haku/ui/components/select";
import { Separator } from "@haku/ui/components/separator";
import { Skeleton } from "@haku/ui/components/skeleton";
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
import { Textarea } from "@haku/ui/components/textarea";
import {
  Tooltip,
  TooltipContent,
  TooltipProvider,
  TooltipTrigger,
} from "@haku/ui/components/tooltip";
import { Status, StatusIndicator, StatusLabel } from "@haku/ui/components/kibo-ui/status";
import { usePrototype } from "./prototype-variants";

const statuses = ["online", "degraded", "maintenance", "offline"] as const;

const records = [
  { type: "MX", name: "example.com", value: "mx.haku.example", status: "online" },
  { type: "TXT", name: "example.com", value: "v=spf1 include:haku.example ~all", status: "online" },
  { type: "CNAME", name: "haku._domainkey", value: "dkim.haku.example", status: "degraded" },
  { type: "TXT", name: "_dmarc", value: "v=DMARC1; p=none", status: "offline" },
] as const;

function Section({ title, children }: { title: string; children: ReactNode }) {
  return (
    <section className="flex flex-col gap-4">
      <h2 className="kicker text-muted-foreground">{title}</h2>
      {children}
    </section>
  );
}

function Preview() {
  const [dark, setDark] = useState(true);
  const { Variant, bar } = usePrototype();
  useEffect(() => {
    document.documentElement.classList.toggle("dark", dark);
  }, [dark]);

  return (
    <TooltipProvider>
      <main className="mx-auto flex min-h-dvh max-w-5xl flex-col gap-12 bg-background p-8 text-foreground">
        <header className="flex items-center justify-between">
          <h1 className="text-sm">@haku/ui</h1>
          <Button variant="bracket" onClick={() => setDark(!dark)}>
            {dark ? "Light mode" : "Dark mode"}
          </Button>
        </header>

        <section className="flex flex-col gap-4 border border-dashed border-border p-6">
          <h2 className="kicker text-muted-foreground">Prototype variant · use ← → and ↑ ↓</h2>
          <Variant />
        </section>

        <Section title="Buttons">
          <div className="flex flex-wrap items-center gap-3">
            <Button>
              <RiAddLine data-icon="inline-start" />
              Add domain
            </Button>
            <Button variant="bracket">
              <RiRefreshLine data-icon="inline-start" />
              Check DNS
            </Button>
            <Button variant="outline">Export</Button>
            <Button variant="destructive">
              <RiDeleteBinLine data-icon="inline-start" />
              Delete domain
            </Button>
            <Button variant="link">View docs</Button>
            <Button disabled>Saving</Button>
            <Button variant="bracket" disabled>
              Unavailable
            </Button>
            <Tooltip>
              <TooltipTrigger
                render={<Button variant="bracket" size="icon" aria-label="Refresh" />}
              >
                <RiRefreshLine />
              </TooltipTrigger>
              <TooltipContent>Check DNS again</TooltipContent>
            </Tooltip>
          </div>
        </Section>

        <Section title="Status">
          <div className="flex flex-wrap gap-3">
            {statuses.map((status) => (
              <Status key={status} status={status}>
                <StatusIndicator />
                <StatusLabel />
              </Status>
            ))}
          </div>
        </Section>

        <Section title="Card">
          <Card className="max-w-md">
            <CardHeader>
              <CardTitle>example.com</CardTitle>
              <CardDescription>Records published, waiting for DNS to propagate.</CardDescription>
              <CardAction>
                <Status status="degraded">
                  <StatusIndicator />
                  <StatusLabel>Checking DNS</StatusLabel>
                </Status>
              </CardAction>
            </CardHeader>
            <CardContent>3 of 4 records verified.</CardContent>
            <CardFooter className="justify-end gap-2">
              <Button variant="bracket">View records</Button>
              <Button>Verify</Button>
            </CardFooter>
          </Card>
        </Section>

        <Section title="Form">
          <Card className="max-w-md">
            <CardHeader>
              <CardTitle>Add domain</CardTitle>
              <CardDescription>
                Haku publishes the records you need to add at your DNS provider.
              </CardDescription>
            </CardHeader>
            <CardContent>
              <FieldGroup>
                <Field>
                  <FieldLabel htmlFor="domain">Domain</FieldLabel>
                  <Input id="domain" placeholder="example.com" />
                  <FieldDescription>Use a domain you can edit DNS records for.</FieldDescription>
                </Field>
                <Field data-invalid>
                  <FieldLabel htmlFor="instance">Instance</FieldLabel>
                  <Input id="instance" aria-invalid defaultValue="Main inbox!" />
                  <FieldError>Use letters, numbers and hyphens. Try main-inbox.</FieldError>
                </Field>
                <Field>
                  <FieldLabel>Region</FieldLabel>
                  <Select defaultValue="eu">
                    <SelectTrigger className="w-full">
                      <SelectValue />
                    </SelectTrigger>
                    <SelectContent>
                      <SelectItem value="eu">Europe</SelectItem>
                      <SelectItem value="us">United States</SelectItem>
                    </SelectContent>
                  </Select>
                </Field>
                <Field>
                  <FieldLabel htmlFor="note">Note</FieldLabel>
                  <Textarea id="note" placeholder="Optional" />
                </Field>
                <Field orientation="horizontal">
                  <Checkbox id="catch-all" />
                  <Label htmlFor="catch-all">Accept mail for unknown addresses</Label>
                </Field>
                <Field orientation="horizontal">
                  <Switch id="dmarc" defaultChecked />
                  <Label htmlFor="dmarc">Send DMARC reports</Label>
                </Field>
              </FieldGroup>
            </CardContent>
            <CardFooter className="justify-end gap-2">
              <Button variant="bracket">Cancel</Button>
              <Button>Add domain</Button>
            </CardFooter>
          </Card>
        </Section>

        <Section title="Table, tabs and menu">
          <Tabs defaultValue="records">
            <TabsList>
              <TabsTrigger value="records">DNS records</TabsTrigger>
              <TabsTrigger value="accounts">Mail accounts</TabsTrigger>
            </TabsList>
            <TabsContent value="records">
              <Card>
                <Table>
                  <TableHeader>
                    <TableRow>
                      <TableHead>Type</TableHead>
                      <TableHead>Name</TableHead>
                      <TableHead>Value</TableHead>
                      <TableHead>Status</TableHead>
                      <TableHead />
                    </TableRow>
                  </TableHeader>
                  <TableBody>
                    {records.map((record) => (
                      <TableRow key={record.name + record.type}>
                        <TableCell>{record.type}</TableCell>
                        <TableCell>{record.name}</TableCell>
                        <TableCell className="text-muted-foreground">{record.value}</TableCell>
                        <TableCell>
                          <Status status={record.status}>
                            <StatusIndicator />
                            <StatusLabel />
                          </Status>
                        </TableCell>
                        <TableCell className="text-right">
                          <DropdownMenu>
                            <DropdownMenuTrigger
                              render={
                                <Button variant="outline" size="icon-sm" aria-label="Actions" />
                              }
                            >
                              <RiMore2Line />
                            </DropdownMenuTrigger>
                            <DropdownMenuContent align="end">
                              <DropdownMenuLabel>{record.type} record</DropdownMenuLabel>
                              <DropdownMenuItem>Copy value</DropdownMenuItem>
                              <DropdownMenuItem>Check again</DropdownMenuItem>
                              <DropdownMenuSeparator />
                              <DropdownMenuItem variant="destructive">Remove</DropdownMenuItem>
                            </DropdownMenuContent>
                          </DropdownMenu>
                        </TableCell>
                      </TableRow>
                    ))}
                  </TableBody>
                </Table>
              </Card>
            </TabsContent>
            <TabsContent value="accounts">
              <Card>
                <CardContent className="flex flex-col gap-3">
                  <Skeleton className="h-4 w-2/3" />
                  <Skeleton className="h-4 w-1/2" />
                  <Skeleton className="h-4 w-3/4" />
                </CardContent>
              </Card>
            </TabsContent>
          </Tabs>
        </Section>

        <Section title="Alerts">
          <div className="grid max-w-xl gap-3">
            <Alert>
              <RiAlertLine />
              <AlertTitle>DNS not verified yet</AlertTitle>
              <AlertDescription>
                Changes can take up to an hour to propagate. Haku checks again every five minutes.
              </AlertDescription>
            </Alert>
            <Alert variant="destructive">
              <RiAlertLine />
              <AlertTitle>Sign-in provider disabled</AlertTitle>
              <AlertDescription>
                Set the provider's secret in the environment, then restart the console.
              </AlertDescription>
            </Alert>
          </div>
        </Section>

        <Section title="Dialog and separator">
          <div className="flex items-center gap-4">
            <Dialog>
              <DialogTrigger render={<Button variant="destructive" />}>Delete domain</DialogTrigger>
              <DialogContent>
                <DialogHeader>
                  <DialogTitle>Delete example.com</DialogTitle>
                  <DialogDescription>
                    Mail sent to this domain will bounce. Mail accounts and stored mail stay in the
                    instance.
                  </DialogDescription>
                </DialogHeader>
                <DialogFooter>
                  <DialogClose render={<Button variant="bracket" />}>Cancel</DialogClose>
                  <Button variant="destructive">Delete domain</Button>
                </DialogFooter>
              </DialogContent>
            </Dialog>
            <Separator orientation="vertical" className="h-6" />
            <span className="text-xs text-muted-foreground">
              Separators divide toolbars and lists.
            </span>
          </div>
        </Section>
      </main>
      {bar}
    </TooltipProvider>
  );
}

const root = document.getElementById("root");
if (!root) throw new Error("Missing #root element");

createRoot(root).render(
  <StrictMode>
    <Preview />
  </StrictMode>,
);
