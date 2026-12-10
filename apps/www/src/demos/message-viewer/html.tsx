import { MessageViewer } from "../../examples/message-viewer";
import { mail } from "../../examples/demo-data";

export function MessageViewerHtml() {
  return <div className="w-full min-w-0">{mail[0] && <MessageViewer message={mail[0]} />}</div>;
}
