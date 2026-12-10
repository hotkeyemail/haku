import { Card } from "@haku/ui/components/card";
import {
  Table,
  TableBody,
  TableCell,
  TableHead,
  TableHeader,
  TableRow,
} from "@haku/ui/components/table";
import { Text } from "@haku/ui/components/text";

const accounts = [
  { address: "hello@example.com", size: "1.2 GB", last: "3m ago" },
  { address: "billing@example.com", size: "240 MB", last: "1d ago" },
  { address: "support@mail.studio", size: "12 MB", last: "never" },
];

export function TableAccounts() {
  return (
    <Card className="w-full gap-0 py-0">
      <Table>
        <TableHeader>
          <TableRow>
            <TableHead>Address</TableHead>
            <TableHead>Size</TableHead>
            <TableHead>Last sign-in</TableHead>
          </TableRow>
        </TableHeader>
        <TableBody>
          {accounts.map((account) => (
            <TableRow key={account.address}>
              <TableCell>{account.address}</TableCell>
              <Text render={<TableCell />} size="sm" tone="muted">
                {account.size}
              </Text>
              <Text render={<TableCell />} size="sm" tone="muted">
                {account.last}
              </Text>
            </TableRow>
          ))}
        </TableBody>
      </Table>
    </Card>
  );
}
