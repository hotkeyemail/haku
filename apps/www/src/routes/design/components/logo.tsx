import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import LogoPage from "../../../content/design/components/logo.mdx";

export const Route = createFileRoute("/design/components/logo")({
  component: LogoRoute,
});

function LogoRoute() {
  return <LogoPage components={mdxComponents} />;
}
