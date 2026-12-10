import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import StepsPage from "../../../content/design/components/steps.mdx";

export const Route = createFileRoute("/design/components/steps")({
  component: StepsRoute,
});

function StepsRoute() {
  return <StepsPage components={mdxComponents} />;
}
