import * as React from "react";
import { Button as ButtonPrimitive } from "@base-ui/react/button";
import { RiArrowLeftSLine, RiArrowRightSLine } from "@remixicon/react";
import { cn } from "cn";

import { Button } from "@haku/ui/components/button";
import { Text, textVariants } from "@haku/ui/components/text";

/**
 * The page numbers to show, in a fixed number of slots so the list never grows or shrinks while
 * you move through it: up to seven, always including the first and last page, with `"ellipsis"`
 * where pages are skipped. Pages are 1-based.
 */
function paginationRange(page: number, pageCount: number): (number | "ellipsis")[] {
  if (pageCount <= 7) return Array.from({ length: pageCount }, (_, i) => i + 1);
  if (page <= 4) return [1, 2, 3, 4, 5, "ellipsis", pageCount];
  if (page >= pageCount - 3) {
    return [1, "ellipsis", pageCount - 4, pageCount - 3, pageCount - 2, pageCount - 1, pageCount];
  }
  return [1, "ellipsis", page - 1, page, page + 1, "ellipsis", pageCount];
}

/** The row under a Ledger: the range summary on the left, the page controls on the right. */
function Pagination({ className, ...props }: React.ComponentProps<"nav">) {
  return (
    <nav
      aria-label="Pagination"
      data-slot="pagination"
      className={cn(
        "flex w-full flex-wrap items-center justify-between gap-x-6 gap-y-3",
        className,
      )}
      {...props}
    />
  );
}

function PaginationContent({ className, ...props }: React.ComponentProps<"ul">) {
  return (
    <ul
      data-slot="pagination-content"
      className={cn("flex flex-wrap items-center gap-0.5 sm:gap-1", className)}
      {...props}
    />
  );
}

function PaginationItem({ ...props }: React.ComponentProps<"li">) {
  return <li data-slot="pagination-item" {...props} />;
}

/**
 * A page number in a fixed-width cell. The current page is written in brackets, [3], and carries `aria-current="page"`;
 * the others are plain numbers. Renders a button; pass `render` to make it a link.
 */
function PaginationLink({
  className,
  isActive = false,
  children,
  ...props
}: ButtonPrimitive.Props & { isActive?: boolean }) {
  return (
    <ButtonPrimitive
      data-slot="pagination-link"
      data-active={isActive || undefined}
      aria-current={isActive ? "page" : undefined}
      className={cn(
        textVariants({ size: "xs", tone: "muted" }),
        "inline-flex h-7 w-8 sm:w-11 cursor-pointer items-center justify-center tabular-nums transition-colors outline-none select-none hover:fg-foreground focus-visible:outline-2 focus-visible:outline-solid focus-visible:outline-offset-2 focus-visible:outline-ring disabled:pointer-events-none disabled:opacity-50 data-active:cursor-default data-active:fg-foreground motion-reduce:transition-none",
        className,
      )}
      {...props}
    >
      {isActive ? (
        <>
          <span aria-hidden className={textVariants({ tone: "muted" })}>
            [
          </span>
          {children}
          <span aria-hidden className={textVariants({ tone: "muted" })}>
            ]
          </span>
        </>
      ) : (
        children
      )}
    </ButtonPrimitive>
  );
}

function PaginationPrevious({
  className,
  children = "Previous",
  ...props
}: React.ComponentProps<typeof Button>) {
  return (
    <Button
      variant="outline"
      size="sm"
      aria-label="Go to previous page"
      data-slot="pagination-previous"
      className={className}
      {...props}
    >
      <RiArrowLeftSLine data-icon="inline-start" />
      <span className="hidden sm:inline">{children}</span>
    </Button>
  );
}

function PaginationNext({
  className,
  children = "Next",
  ...props
}: React.ComponentProps<typeof Button>) {
  return (
    <Button
      variant="outline"
      size="sm"
      aria-label="Go to next page"
      data-slot="pagination-next"
      className={className}
      {...props}
    >
      <span className="hidden sm:inline">{children}</span>
      <RiArrowRightSLine data-icon="inline-end" />
    </Button>
  );
}

function PaginationEllipsis({ className, ...props }: React.ComponentProps<"span">) {
  return (
    <span
      data-slot="pagination-ellipsis"
      className={cn(
        textVariants({ size: "xs", tone: "muted" }),
        "inline-flex h-7 w-8 sm:w-11 items-center justify-center",
        className,
      )}
      {...props}
    >
      <span aria-hidden>…</span>
      <span className="sr-only">More pages</span>
    </span>
  );
}

/** "1–25 of 312": the rows on screen out of all of them. Pages and rows are 1-based. */
function PaginationSummary({
  page,
  pageSize,
  total,
  noun = "results",
  className,
  ...props
}: React.ComponentProps<"p"> & {
  page: number;
  pageSize: number;
  total: number;
  /** Shown to screen readers after the numbers, such as "messages". */
  noun?: string;
}) {
  const from = total === 0 ? 0 : (page - 1) * pageSize + 1;
  const to = Math.min(page * pageSize, total);
  return (
    <Text
      variant="caption"
      render={<p aria-live="polite" />}
      data-slot="pagination-summary"
      className={cn("tabular-nums", className)}
      {...props}
    >
      {from}–{to} of {total}
      <span className="sr-only"> {noun}</span>
    </Text>
  );
}

export {
  Pagination,
  PaginationContent,
  PaginationEllipsis,
  PaginationItem,
  PaginationLink,
  PaginationNext,
  PaginationPrevious,
  PaginationSummary,
  paginationRange,
};
