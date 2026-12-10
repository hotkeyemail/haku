import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@haku/ui/components/collapsible";
import { CodeBlock } from "@haku/ui/components/code-block";

const headers = `Received: from mx.haku.example (mx.haku.example [203.0.113.7])
From: Ada <ada@example.com>
Subject: Invoice 2041
Message-ID: <2041@example.com>`;

export function CollapsibleOpen() {
  return (
    <div className="w-full">
      <Collapsible defaultOpen>
        <CollapsibleTrigger>Raw headers</CollapsibleTrigger>
        <CollapsibleContent>
          <CodeBlock className="mt-3" language="text" filename="Headers" code={headers} />
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}
