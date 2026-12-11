import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import LabelPage from "../../../content/design/components/label.mdx";

export const Route = createFileRoute("/design/components/label")({
  component: LabelRoute,
});

function LabelRoute() {
  return <LabelPage components={mdxComponents} />;
}
