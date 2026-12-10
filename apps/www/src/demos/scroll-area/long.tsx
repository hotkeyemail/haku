import { Ledger, LedgerCell, LedgerHeader, LedgerRow } from "@haku/ui/components/ledger";
import { ScrollArea } from "@haku/ui/components/scroll-area";
import { Text } from "@haku/ui/components/text";

const messages = Array.from({ length: 30 }, (_, i) => ({
  id: i,
  from: `sender${i + 1}@example.net`,
  subject: `Message ${i + 1} about the account`,
  at: `${String(9 + (i % 12)).padStart(2, "0")}:${String((i * 7) % 60).padStart(2, "0")}`,
}));

export function ScrollLong() {
  return (
    <ScrollArea aria-label="Mail" className="h-56 w-full border border-border">
      <Text
        render={<Ledger columns="14rem 1fr 4rem" minWidth="38rem" className="border-0" />}
        size="xs"
      >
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
        {messages.map((message) => (
          <LedgerRow key={message.id}>
            <LedgerCell>{message.from}</LedgerCell>
            <LedgerCell>{message.subject}</LedgerCell>
            <Text render={<LedgerCell />} size="xs" tone="muted">
              {message.at}
            </Text>
          </LedgerRow>
        ))}
      </Text>
    </ScrollArea>
  );
}
