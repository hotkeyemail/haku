import { Button } from "@haku/ui/components/button";
import {
  Empty,
  EmptyArt,
  EmptyContent,
  EmptyDescription,
  EmptyHeader,
  EmptyTitle,
} from "@haku/ui/components/empty";

export function EmptyVariants() {
  return (
    <div className="grid w-full gap-4 sm:grid-cols-2">
      <Empty className="border border-dashed border-border">
        <EmptyArt variant="mail" />
        <EmptyHeader>
          <EmptyTitle>No mail accounts yet</EmptyTitle>
          <EmptyDescription>Create one to start receiving mail.</EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button variant="outline">Create mail account</Button>
        </EmptyContent>
      </Empty>
      <Empty className="border border-dashed border-border">
        <EmptyArt variant="search" />
        <EmptyHeader>
          <EmptyTitle>No domains match "exmple"</EmptyTitle>
          <EmptyDescription>Check the spelling or clear the search.</EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button variant="outline">Clear search</Button>
        </EmptyContent>
      </Empty>
      <Empty className="border border-dashed border-border">
        <EmptyArt variant="error" />
        <EmptyHeader>
          <EmptyTitle>Could not load the domains</EmptyTitle>
          <EmptyDescription>The server did not answer. Nothing was changed.</EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button variant="outline">Try again</Button>
        </EmptyContent>
      </Empty>
      <Empty className="border border-dashed border-border">
        <EmptyArt variant="domains" />
        <EmptyHeader>
          <EmptyTitle>Add your first domain</EmptyTitle>
          <EmptyDescription>
            Haku shows the DNS records to publish once it is added.
          </EmptyDescription>
        </EmptyHeader>
        <EmptyContent>
          <Button>Add domain</Button>
        </EmptyContent>
      </Empty>
    </div>
  );
}
