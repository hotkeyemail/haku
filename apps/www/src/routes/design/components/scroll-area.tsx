import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ScrollAreaPage from "../../../content/design/components/scroll-area.mdx";

export const Route = createFileRoute("/design/components/scroll-area")({
  component: ScrollAreaRoute,
});

function ScrollAreaRoute() {
  return <ScrollAreaPage components={mdxComponents} />;
}
