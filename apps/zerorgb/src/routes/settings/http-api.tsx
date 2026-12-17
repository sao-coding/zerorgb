import { createFileRoute } from "@tanstack/react-router";
import { HttpApiSection } from "@/components/settings/http-api-section";

export const Route = createFileRoute("/settings/http-api")({
  component: HttpApiSettings,
});

function HttpApiSettings() {
  return <HttpApiSection />;
}
