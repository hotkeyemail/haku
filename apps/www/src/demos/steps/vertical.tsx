import { Step, Steps } from "@haku/ui/components/steps";

export function StepsVertical() {
  return (
    <Steps current={2} orientation="vertical" aria-label="Domain setup">
      <Step label="Add the domain" description="example.com" />
      <Step label="Publish DNS records" description="Four records at your DNS provider." />
      <Step label="Verify" description="Haku checks every five minutes." />
      <Step label="Send a test message" />
    </Steps>
  );
}
