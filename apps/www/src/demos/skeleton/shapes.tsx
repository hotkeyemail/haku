import { Skeleton } from "@haku/ui/components/skeleton";

export function SkeletonShapes() {
  return (
    <div className="flex w-full flex-col items-start gap-4">
      <Skeleton className="h-8 w-64" />
      <Skeleton shape="text" lines={3} className="w-64" />
      <Skeleton shape="circle" size={40} />
    </div>
  );
}
