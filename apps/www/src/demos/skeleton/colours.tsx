import { Skeleton } from "@haku/ui/components/skeleton";

export function SkeletonColours() {
  return (
    <div className="flex w-full flex-col items-start gap-4">
      <Skeleton className="h-4 w-64" color="var(--foreground)" />
      <Skeleton className="h-4 w-64" color="var(--success)" />
      <Skeleton className="h-4 w-64" color="var(--destructive)" />
    </div>
  );
}
