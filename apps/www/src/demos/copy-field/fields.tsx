import { CopyField } from "@haku/ui/components/copy-field";

export function CopyFieldFields() {
  return (
    <div className="grid w-full gap-6 sm:grid-cols-2">
      <CopyField label="SMTP host" value="smtp.haku.example" />
      <CopyField label="API key" secret value="hk_live_4f9c2a71e8b34d05a6c1" />
      <CopyField
        aria-label="SPF record"
        value="v=spf1 include:haku.example ~all"
        className="col-span-2"
      />
    </div>
  );
}
