import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import ProgressBarPage from "../../../content/design/components/progress-bar.mdx";

export const Route = createFileRoute("/design/components/progress-bar")({
  component: ProgressBarRoute,
});

function ProgressBarRoute() {
  return <ProgressBarPage components={mdxComponents} />;
}
