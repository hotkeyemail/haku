import { Text } from "@haku/ui/components/text";
import {
  Ledger,
  LedgerActions,
  LedgerCell,
  LedgerHeader,
  LedgerRow,
} from "@haku/ui/components/ledger";
import { RiMore2Line } from "@remixicon/react";

const domains = [
  { name: "example.com", state: "Verified", records: 4 },
  { name: "mail.example.org", state: "Pending", records: 2 },
  { name: "haku.example", state: "Missing", records: 6 },
];

export function LedgerRows() {
  return (
    <Ledger columns="1fr 9rem 6rem 1rem" minWidth="38rem" className="w-full">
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
        <span />
      </LedgerHeader>
      {domains.map((domain, index) => (
        <LedgerRow key={domain.name} selected={index === 0}>
          <LedgerCell>{domain.name}</LedgerCell>
          <LedgerCell>{domain.state}</LedgerCell>
          <Text render={<LedgerCell />} size="sm" tone="muted">
            {domain.records}
          </Text>
          <LedgerActions>
            <Text render={<span className="inline-flex" />} size="sm" tone="muted">
              <RiMore2Line className="size-4" />
            </Text>
          </LedgerActions>
        </LedgerRow>
      ))}
    </Ledger>
  );
}
