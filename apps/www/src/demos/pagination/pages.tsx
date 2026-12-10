import { useState } from "react";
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

const pageSize = 5;
const total = 312;
const pageCount = Math.ceil(total / pageSize);
const rows = Array.from({ length: pageSize }, (_, i) => ({
  id: i,
  from: `sender${i + 1}@example.net`,
  subject: `Message ${i + 1}`,
}));

export function PaginationPages() {
  const [page, setPage] = useState(1);
  return (
    <div className="flex w-full flex-col gap-4">
      <Ledger columns="14rem 1fr" minWidth="30rem">
        <LedgerHeader>
          <span>From</span>
          <span>Subject</span>
        </LedgerHeader>
        {rows.map((row) => (
          <LedgerRow key={row.id}>
            <LedgerCell>{row.from}</LedgerCell>
            <LedgerCell>{row.subject}</LedgerCell>
          </LedgerRow>
        ))}
      </Ledger>
      <Pagination>
        <PaginationSummary page={page} pageSize={pageSize} total={total} noun="messages" />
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
