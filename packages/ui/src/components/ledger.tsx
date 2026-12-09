import { textVariants } from "@haku/ui/components/text";
import { Children, cloneElement, isValidElement, useEffect, useRef, useState } from "react";
import { cn } from "cn";

/**
 * Text-row table. Every row is a grid with the same `columns` template; the first track is the
 * caret, shown on the selected row. Below `minWidth` the ledger scrolls sideways instead of
 * squeezing its columns.
 */
function Ledger({
  columns,
  minWidth = "32rem",
  className,
  style,
  ref,
  tabIndex,
  ...props
}: React.ComponentProps<"div"> & { columns: string; minWidth?: string }) {
  const own = useRef<HTMLDivElement | null>(null);
  const [scrolls, setScrolls] = useState(false);

  // A region that scrolls sideways must be reachable from the keyboard.
  useEffect(() => {
    const el = own.current;
    if (!el) return;
    const check = () => setScrolls(el.scrollWidth > el.clientWidth);
    check();
    const observer = new ResizeObserver(check);
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  return (
    <div
      ref={(node) => {
        own.current = node;
        if (typeof ref === "function") ref(node);
        else if (ref) ref.current = node;
      }}
      data-slot="ledger"
      role="grid"
      tabIndex={tabIndex ?? (scrolls ? 0 : undefined)}
      className={cn(
        textVariants({ size: "sm" }),
        "overflow-x-auto border border-border lit-edge focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-solid focus-visible:outline-ring",
        className,
      )}
      style={{
        ["--ledger-cols" as string]: `0.75rem ${columns}`,
        ["--ledger-min" as string]: minWidth,
        ...style,
      }}
      {...props}
    />
  );
}

const row =
  "grid min-w-(--ledger-min) grid-cols-(--ledger-cols) items-center gap-4 border-b border-border px-4 last:border-b-0";

function LedgerHeader({ className, children, ...props }: React.ComponentProps<"div">) {
  // Header cells are plain elements in the markup; give each its column-header role.
  const cells = Children.map(children, (child) =>
    isValidElement<{ role?: string; children?: React.ReactNode }>(child)
      ? child.props.children === undefined
        ? cloneElement(child, { "aria-hidden": true } as object)
        : cloneElement(child, { role: child.props.role ?? "columnheader" })
      : child,
  );
  return (
    <div
      data-slot="ledger-header"
      // oxlint-disable-next-line jsx-a11y/prefer-tag-over-role -- the ledger is a div grid on shared columns, so it declares the ARIA grid roles a table would give
      role="row"
      className={cn(row, textVariants({ size: "xs", tone: "muted" }), "py-3", className)}
      {...props}
    >
      <span aria-hidden />
      {cells}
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
      // oxlint-disable-next-line jsx-a11y/prefer-tag-over-role -- the ledger is a div grid on shared columns, so it declares the ARIA grid roles a table would give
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
      <span aria-hidden className={textVariants({ tone: "muted" })}>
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
      // oxlint-disable-next-line jsx-a11y/prefer-tag-over-role -- the ledger is a div grid on shared columns, so it declares the ARIA grid roles a table would give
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
      // oxlint-disable-next-line jsx-a11y/prefer-tag-over-role -- the ledger is a div grid on shared columns, so it declares the ARIA grid roles a table would give
      role="gridcell"
      className={cn(
        "flex justify-end gap-1.5 opacity-40 transition-opacity group-hover/ledger-row:opacity-100 group-focus-within/ledger-row:opacity-100 group-data-selected/ledger-row:opacity-100",
        className,
      )}
      {...props}
    />
  );
}

export { Ledger, LedgerHeader, LedgerRow, LedgerCell, LedgerActions };
