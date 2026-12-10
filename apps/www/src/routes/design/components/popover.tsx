import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import PopoverPage from "../../../content/design/components/popover.mdx";

export const Route = createFileRoute("/design/components/popover")({
  component: PopoverRoute,
});

function PopoverRoute() {
  return <PopoverPage components={mdxComponents} />;
}
