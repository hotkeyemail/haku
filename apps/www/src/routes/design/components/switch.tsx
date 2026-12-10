import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import SwitchPage from "../../../content/design/components/switch.mdx";

export const Route = createFileRoute("/design/components/switch")({
  component: SwitchRoute,
});

function SwitchRoute() {
  return <SwitchPage components={mdxComponents} />;
}
