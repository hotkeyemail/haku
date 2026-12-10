import { Button } from "@haku/ui/components/button";
import { Toaster } from "@haku/ui/components/sonner";
import { toast } from "sonner";

export function ToastVariants() {
  return (
    <>
      <Toaster />
      <Button variant="outline" onClick={() => toast.success("Copied MX value")}>
        Success
      </Button>
      <Button variant="outline" onClick={() => toast("Checking all records…")}>
        Message
      </Button>
      <Button variant="outline" onClick={() => toast.error("Could not reach the DNS resolver")}>
        Error
      </Button>
      <Button
        variant="outline"
        onClick={() => {
          const id = toast.loading("Checking DKIM…");
          setTimeout(() => toast.success("DKIM verified", { id }), 2500);
        }}
      >
        Loading
      </Button>
      <Button
        variant="outline"
        onClick={() =>
          toast.promise(new Promise((resolve) => setTimeout(resolve, 2500)), {
            loading: "Publishing records…",
            success: "Records published",
            error: "Could not publish records",
          })
        }
      >
        Promise
      </Button>
    </>
  );
}
