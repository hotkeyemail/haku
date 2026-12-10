import { Field, FieldDescription, FieldGroup, FieldLabel } from "@haku/ui/components/field";
import { Input } from "@haku/ui/components/input";

export function FieldGroupDemo() {
  return (
    <FieldGroup className="w-full max-w-md">
      <Field orientation="horizontal">
        <FieldLabel htmlFor="group-sender">Sender name</FieldLabel>
        <Input id="group-sender" placeholder="Haku" />
      </Field>
      <Field>
        <FieldLabel htmlFor="group-reply">Reply address</FieldLabel>
        <Input id="group-reply" type="email" placeholder="support@example.org" />
        <FieldDescription>Replies go here. It is shown to recipients.</FieldDescription>
      </Field>
    </FieldGroup>
  );
}
