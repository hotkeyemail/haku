// Stateful examples for the components page, kept apart so the gallery stays a list of sections.
import { textVariants } from "@haku/ui/components/text";
import { useState } from "react";
import { Field, FieldLabel } from "@haku/ui/components/field";
import {
  Combobox,
  ComboboxContent,
  ComboboxEmpty,
  ComboboxInput,
  ComboboxItem,
  ComboboxList,
} from "@haku/ui/components/combobox";
import { Ledger, LedgerCell, LedgerHeader, LedgerRow } from "@haku/ui/components/ledger";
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
import { Text } from "@haku/ui/components/text";
import { domainNames, messages } from "./demo-data";

/** A page of mail with page numbers under it. */
export function PagedLedgerDemo({ pageSize = 25 }: { pageSize?: number }) {
  const [page, setPage] = useState(1);
  const pageCount = Math.ceil(messages.length / pageSize);
  const rows = messages.slice((page - 1) * pageSize, page * pageSize);
  return (
    <div className="flex w-full flex-col gap-4">
      <Ledger columns="14rem 1fr 4rem" minWidth="38rem" className={textVariants({ size: "xs" })}>
        <LedgerHeader>
          <span>From</span>
          <span>Subject</span>
          <span>At</span>
        </LedgerHeader>
        {rows.slice(0, 5).map((m) => (
          <LedgerRow key={m.id}>
            <LedgerCell>{m.from}</LedgerCell>
            <LedgerCell>{m.subject}</LedgerCell>
            <LedgerCell className={textVariants({ tone: "muted" })}>{m.at}</LedgerCell>
          </LedgerRow>
        ))}
      </Ledger>
      <Text variant="caption">Showing five rows of the page, to keep the example short.</Text>
      <Pagination>
        <PaginationSummary
          page={page}
          pageSize={pageSize}
          total={messages.length}
          noun="messages"
        />
        <PaginationContent>
          <PaginationItem>
            <PaginationPrevious disabled={page === 1} onClick={() => setPage(page - 1)} />
          </PaginationItem>
          {paginationRange(page, pageCount).map((p, i) => (
            <PaginationItem key={p === "ellipsis" ? `gap-${i}` : p}>
              {p === "ellipsis" ? (
                <PaginationEllipsis />
              ) : (
                <PaginationLink
                  isActive={p === page}
                  aria-label={`Page ${p}`}
                  onClick={() => setPage(p)}
                >
                  {p}
                </PaginationLink>
              )}
            </PaginationItem>
          ))}
          <PaginationItem>
            <PaginationNext disabled={page === pageCount} onClick={() => setPage(page + 1)} />
          </PaginationItem>
        </PaginationContent>
      </Pagination>
    </div>
  );
}

/** Pick a domain by typing part of its name. */
export function ComboboxDemo() {
  const [value, setValue] = useState<string | null>("example.com");
  return (
    <Field className="w-72">
      <FieldLabel htmlFor="demo-domain">Domain</FieldLabel>
      <Combobox items={domainNames} value={value} onValueChange={setValue} autoHighlight>
        <ComboboxInput id="demo-domain" placeholder="Search domains" showClear />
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
  );
}
