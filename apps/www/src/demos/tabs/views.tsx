import { Tabs, TabsContent, TabsList, TabsTrigger } from "@haku/ui/components/tabs";
import { Text } from "@haku/ui/components/text";

export function TabsViews() {
  return (
    <Tabs defaultValue="records" className="w-full">
      <TabsList>
        <TabsTrigger value="records">Records</TabsTrigger>
        <TabsTrigger value="accounts">Accounts</TabsTrigger>
        <TabsTrigger value="log">Log</TabsTrigger>
      </TabsList>
      <Text render={<TabsContent value="records" className="pt-4" />} size="sm" tone="muted">
        Four records.
      </Text>
      <Text render={<TabsContent value="accounts" className="pt-4" />} size="sm" tone="muted">
        Three accounts.
      </Text>
      <Text render={<TabsContent value="log" className="pt-4" />} size="sm" tone="muted">
        Nothing yet.
      </Text>
    </Tabs>
  );
}
