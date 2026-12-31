const decimal = new Intl.NumberFormat("de-DE", { maximumFractionDigits: 1 });
const relative = new Intl.RelativeTimeFormat("de-DE", { numeric: "auto" });
const longDate = new Intl.DateTimeFormat("de-DE", { day: "numeric", month: "long", year: "numeric" });
const monthYear = new Intl.DateTimeFormat("de-DE", { month: "long", year: "numeric" });

export function formatPlaytime(minutes: number): string {
  if (minutes < 1) return "0 Min.";
  if (minutes < 60) return `${Math.round(minutes)} Min.`;
  return `${decimal.format(minutes / 60)} Std.`;
}

export function formatLastPlayed(iso: string | null): string {
  if (!iso) return "Noch nie";
  const diffMs = Date.now() - new Date(iso).getTime();
  const minutes = Math.round(diffMs / 60_000);
  if (minutes < 2) return "Gerade eben";
  if (minutes < 60) return relative.format(-minutes, "minute");
  const hours = Math.round(minutes / 60);
  if (hours < 24) return relative.format(-hours, "hour");
  const days = Math.round(hours / 24);
  if (days < 7) return capitalize(relative.format(-days, "day"));
  return longDate.format(new Date(iso));
}

export function formatDate(iso: string): string {
  return longDate.format(new Date(iso));
}

export function formatMonthYear(iso: string): string {
  return monthYear.format(new Date(iso));
}

export function formatBytes(bytes: number): string {
  if (bytes >= 1e9) return `${decimal.format(bytes / 1e9)} GB`;
  if (bytes >= 1e6) return `${decimal.format(bytes / 1e6)} MB`;
  return `${decimal.format(bytes / 1e3)} KB`;
}

export function formatSpeed(bytesPerSecond: number): string {
  return `${formatBytes(bytesPerSecond)}/s`;
}

export function formatDuration(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const rest = s % 60;
  const mm = String(m).padStart(h > 0 ? 2 : 1, "0");
  const ss = String(rest).padStart(2, "0");
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export function percent(part: number, whole: number): number {
  if (whole <= 0) return 0;
  return Math.round((part / whole) * 100);
}

function capitalize(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}
