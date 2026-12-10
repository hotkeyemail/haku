import {
  Collapsible,
  CollapsibleContent,
  CollapsibleTrigger,
} from "@haku/ui/components/collapsible";
import { Text } from "@haku/ui/components/text";

export function CollapsibleClosed() {
  return (
    <div className="w-full">
      <Collapsible>
        <CollapsibleTrigger>Advanced settings</CollapsibleTrigger>
        <CollapsibleContent>
          <Text
            render={<div className="mt-3 flex flex-col gap-1 border border-border px-4 py-3" />}
            size="xs"
          >
            <span>Retention: 365 days</span>
            <span>Maximum message size: 25 MB</span>
          </Text>
        </CollapsibleContent>
      </Collapsible>
    </div>
  );
}
