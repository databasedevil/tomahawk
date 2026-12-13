export function bytes(n) {
  if (n == null) return "…";
  const u = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  while (n >= 1024 && i < u.length - 1) { n /= 1024; i++; }
  return `${n >= 100 || i === 0 ? Math.round(n) : n.toFixed(1)} ${u[i]}`;
}
export const pct = (n) => `${(n ?? 0) < 10 ? (n ?? 0).toFixed(1) : Math.round(n)}%`;
export const minor = (v) => (v || "").split(".").slice(0, 2).join(".");
