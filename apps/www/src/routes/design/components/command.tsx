import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import CommandPage from "../../../content/design/components/command.mdx";

export const Route = createFileRoute("/design/components/command")({
  component: CommandRoute,
});

function CommandRoute() {
  return <CommandPage components={mdxComponents} />;
}
