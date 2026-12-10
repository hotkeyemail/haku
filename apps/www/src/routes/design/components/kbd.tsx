import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import KbdPage from "../../../content/design/components/kbd.mdx";

export const Route = createFileRoute("/design/components/kbd")({
  component: KbdRoute,
});

function KbdRoute() {
  return <KbdPage components={mdxComponents} />;
}
