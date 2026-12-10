import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import AlertDialogPage from "../../../content/design/components/alert-dialog.mdx";

export const Route = createFileRoute("/design/components/alert-dialog")({
  component: AlertDialogRoute,
});

function AlertDialogRoute() {
  return <AlertDialogPage components={mdxComponents} />;
}
