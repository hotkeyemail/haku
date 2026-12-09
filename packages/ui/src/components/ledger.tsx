import { cn } from "cn";

/**
 * Text-row table. Every row is a grid with the same `columns` template; the first track is the
 * caret, shown on the selected row.
 */
function Ledger({
  columns,
  className,
  style,
  ...props
}: React.ComponentProps<"div"> & { columns: string }) {
  return (
    <div
      data-slot="ledger"
      role="grid"
      className={cn("border border-border text-sm lit-edge", className)}
      style={{ ["--ledger-cols" as string]: `0.75rem ${columns}`, ...style }}
      {...props}
    />
  );
}

const row =
  "grid grid-cols-(--ledger-cols) items-center gap-4 border-b border-border px-5 last:border-b-0";

function LedgerHeader({ className, children, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="ledger-header"
      role="row"
      className={cn(row, "py-2.5 text-xs text-muted-foreground", className)}
      {...props}
    >
      <span />
      {children}
    </div>
  );
}

function LedgerRow({
  className,
  children,
  selected = false,
  ...props
}: React.ComponentProps<"div"> & {
  selected?: boolean;
}) {
  return (
    <div
      data-slot="ledger-row"
      role="row"
      aria-selected={selected}
      data-selected={selected || undefined}
      className={cn(
        row,
        "group/ledger-row py-3 transition-colors hover:bg-muted/60 data-selected:bg-muted dark:hover:bg-muted/30 dark:data-selected:bg-muted/60",
        props.onClick && "cursor-pointer",
        className,
      )}
      {...props}
    >
      <span aria-hidden className="text-muted-foreground">
        {selected ? "›" : ""}
      </span>
      {children}
    </div>
  );
}

function LedgerCell({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="ledger-cell"
      role="gridcell"
      className={cn("min-w-0 truncate has-data-[slot=status-mark]:overflow-visible", className)}
      {...props}
    />
  );
}

/** Actions revealed on row hover or focus. */
function LedgerActions({ className, ...props }: React.ComponentProps<"div">) {
  return (
    <div
      data-slot="ledger-actions"
      className={cn(
        "flex justify-end gap-1.5 opacity-40 transition-opacity group-hover/ledger-row:opacity-100 group-focus-within/ledger-row:opacity-100 group-data-selected/ledger-row:opacity-100",
        className,
      )}
      {...props}
    />
  );
}

export { Ledger, LedgerHeader, LedgerRow, LedgerCell, LedgerActions };
