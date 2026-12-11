import { Field, FieldLabel } from "@haku/ui/components/field";
import { RadioGroup, RadioGroupItem } from "@haku/ui/components/radio-group";

export function RadioOptions() {
  return (
    <RadioGroup defaultValue="invite" aria-label="How the account gets its password">
      <Field orientation="horizontal">
        <RadioGroupItem value="invite" id="radio-invite" />
        <FieldLabel htmlFor="radio-invite">Send an invite by email</FieldLabel>
      </Field>
      <Field orientation="horizontal">
        <RadioGroupItem value="password" id="radio-password" />
        <FieldLabel htmlFor="radio-password">Set a password now</FieldLabel>
      </Field>
      <Field orientation="horizontal" data-disabled="true">
        <RadioGroupItem value="sso" id="radio-sso" disabled />
        <FieldLabel htmlFor="radio-sso">Sign in with GitHub (not configured)</FieldLabel>
      </Field>
    </RadioGroup>
  );
}
