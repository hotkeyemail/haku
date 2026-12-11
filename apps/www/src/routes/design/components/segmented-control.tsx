import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SegmentedControlPage from "../../../content/design/components/segmented-control.mdx";

export const Route = createFileRoute("/design/components/segmented-control")({
  component: SegmentedControlRoute,
});

function SegmentedControlRoute() {
  return <SegmentedControlPage components={mdxComponents} />;
}
