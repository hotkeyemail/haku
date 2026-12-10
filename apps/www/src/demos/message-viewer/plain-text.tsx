import { MessageViewer } from "../../examples/message-viewer";
import { mail } from "../../examples/demo-data";

export function MessageViewerPlainText() {
  return (
    <div className="w-full min-w-0">
      {mail[3] && <MessageViewer message={mail[3]} bodyHeight={160} />}
    </div>
  );
}
