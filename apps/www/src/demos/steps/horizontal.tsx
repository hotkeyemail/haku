import { Step, Steps } from "@haku/ui/components/steps";

export function StepsHorizontal() {
  return (
    <Steps current={1} aria-label="Domain setup">
      <Step label="Add the domain" />
      <Step label="Publish DNS records" />
      <Step label="Verify" />
      <Step label="Send a test message" />
    </Steps>
  );
}
