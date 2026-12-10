import { createFileRoute } from "@tanstack/react-router";

import { mdxComponents } from "../../../design/mdx-components";
import MessageViewerPage from "../../../content/design/examples/message-viewer.mdx";

export const Route = createFileRoute("/design/examples/message-viewer")({
  component: MessageViewerRoute,
});

function MessageViewerRoute() {
  return <MessageViewerPage components={mdxComponents} />;
}
