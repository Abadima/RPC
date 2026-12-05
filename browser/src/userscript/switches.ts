/**
 * Which Activities the userscript's owner has turned off, kept by the
 * manager under one key. Everything stored is read as untrusted data: bounded,
 * and anything else is ignored.
 */
export const DISABLED_KEY = "disabled";
const MAX_DISABLED = 2000;
const MAX_ID = 100;

export function parseDisabled(stored: unknown): Set<string> {
  const ids = new Set<string>();
  if (!Array.isArray(stored)) return ids;
  for (const id of stored.slice(0, MAX_DISABLED)) {
    if (typeof id === "string" && id.length > 0 && id.length <= MAX_ID) ids.add(id);
  }
  return ids;
}

/** `ids` with `id` turned off, or back on when it was off. */
export function toggled(ids: ReadonlySet<string>, id: string): Set<string> {
  const next = new Set(ids);
  if (!next.delete(id)) next.add(id);
  return next;
}

/** What the menu entry says: what clicking it will do. */
export function switchCaption(name: string, off: boolean): string {
  return `Parousia: turn ${off ? "on" : "off"} ${name.slice(0, 60)}`;
}
