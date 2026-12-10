import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import DialogPage from "../../../content/design/components/dialog.mdx";

export const Route = createFileRoute("/design/components/dialog")({
  component: DialogRoute,
});

function DialogRoute() {
  return <DialogPage components={mdxComponents} />;
}
