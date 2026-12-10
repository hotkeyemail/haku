import { Status, StatusIndicator, StatusLabel } from "@haku/ui/components/status";

export function StatusStates() {
  return (
    <>
      {(["online", "degraded", "offline", "maintenance"] as const).map((status) => (
        <Status key={status} status={status}>
          <StatusIndicator />
          <StatusLabel />
        </Status>
      ))}
    </>
  );
}
