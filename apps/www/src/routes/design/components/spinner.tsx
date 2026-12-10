import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SpinnerPage from "../../../content/design/components/spinner.mdx";

export const Route = createFileRoute("/design/components/spinner")({
  component: SpinnerRoute,
});

function SpinnerRoute() {
  return <SpinnerPage components={mdxComponents} />;
}
