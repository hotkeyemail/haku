import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SelectPage from "../../../content/design/components/select.mdx";

export const Route = createFileRoute("/design/components/select")({
  component: SelectRoute,
});

function SelectRoute() {
  return <SelectPage components={mdxComponents} />;
}
