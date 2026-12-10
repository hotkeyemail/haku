import { Input } from "@haku/ui/components/input";
import { Label } from "@haku/ui/components/label";

export function LabelWithInput() {
  return (
    <div className="flex w-full max-w-md flex-col gap-2">
      <Label htmlFor="label-instance">Instance</Label>
      <Input id="label-instance" defaultValue="main" />
    </div>
  );
}
