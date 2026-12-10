import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SheetPage from "../../../content/design/components/sheet.mdx";

export const Route = createFileRoute("/design/components/sheet")({
  component: SheetRoute,
});

function SheetRoute() {
  return <SheetPage components={mdxComponents} />;
}
