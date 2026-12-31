import type { DownloadJob } from "./types";

export function downloadLabel(job: DownloadJob): string {
  switch (job.state) {
    case "queued":
      return "In der Warteschlange";
    case "paused":
      return "Pausiert";
    case "failed":
      return "Fehlgeschlagen";
    case "done":
      return "Fertig";
  }
  switch (job.phase) {
    case "runtime":
      return "Lädt Godot (einmalig)";
    case "unpack":
      return "Entpackt";
    default:
      return job.isUpdate ? "Lädt Update" : "Lädt herunter";
  }
}
