import { Field, FieldDescription, FieldLabel } from "@haku/ui/components/field";
import { Textarea } from "@haku/ui/components/textarea";

export function TextareaNote() {
  return (
    <Field className="w-full max-w-md">
      <FieldLabel htmlFor="note">Note</FieldLabel>
      <Textarea id="note" placeholder="Why this account exists" />
      <FieldDescription>Only the people in this instance can read it.</FieldDescription>
    </Field>
  );
}
