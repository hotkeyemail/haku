import { Field, FieldLabel } from "@haku/ui/components/field";
import {
  Select,
  SelectContent,
  SelectItem,
  SelectTrigger,
  SelectValue,
} from "@haku/ui/components/select";

export function SelectInstance() {
  return (
    <Field className="w-72">
      <FieldLabel htmlFor="select-instance">Instance</FieldLabel>
      <Select defaultValue="main">
        <SelectTrigger id="select-instance">
          <SelectValue />
        </SelectTrigger>
        <SelectContent>
          <SelectItem value="main">main</SelectItem>
          <SelectItem value="support">support</SelectItem>
        </SelectContent>
      </Select>
    </Field>
  );
}
