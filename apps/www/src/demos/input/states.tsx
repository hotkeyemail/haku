import { Input } from "@haku/ui/components/input";

export function InputStates() {
  return (
    <div className="grid w-full max-w-md gap-4">
      <Input placeholder="example.org" aria-label="Default" />
      <Input aria-invalid defaultValue="hello@" aria-label="Invalid" />
      <Input disabled defaultValue="example.org" aria-label="Disabled" />
    </div>
  );
}
