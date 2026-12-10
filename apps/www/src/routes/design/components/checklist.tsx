import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ChecklistPage from "../../../content/design/components/checklist.mdx";

export const Route = createFileRoute("/design/components/checklist")({
  component: ChecklistRoute,
});

function ChecklistRoute() {
  return <ChecklistPage components={mdxComponents} />;
}
