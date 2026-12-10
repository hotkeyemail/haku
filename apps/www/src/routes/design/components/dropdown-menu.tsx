import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import DropdownMenuPage from "../../../content/design/components/dropdown-menu.mdx";

export const Route = createFileRoute("/design/components/dropdown-menu")({
  component: DropdownMenuRoute,
});

function DropdownMenuRoute() {
  return <DropdownMenuPage components={mdxComponents} />;
}
