import { CodeBlock } from "@haku/ui/components/code-block";

export function CodeBlockBare() {
  return (
    <div className="w-full">
      <CodeBlock bare language="json" code={'{ "ttl": 3600 }'} />
    </div>
  );
}
