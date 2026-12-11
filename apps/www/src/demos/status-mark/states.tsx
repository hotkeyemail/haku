import { StatusMark } from "@haku/ui/components/status-mark";

const words = {
  ok: "Verified",
  pending: "Checking",
  failing: "Missing",
  info: "Info",
} as const;

export function StatusMarkStates() {
  return (
    <>
      {(["ok", "pending", "failing", "info"] as const).map((state) => (
        <StatusMark key={state} state={state}>
          {words[state]}
        </StatusMark>
      ))}
    </>
  );
}
