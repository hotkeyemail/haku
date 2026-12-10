import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import LedgerPage from "../../../content/design/components/ledger.mdx";

export const Route = createFileRoute("/design/components/ledger")({
  component: LedgerRoute,
});

function LedgerRoute() {
  return <LedgerPage components={mdxComponents} />;
}
