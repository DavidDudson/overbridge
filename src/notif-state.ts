import { mkdirSync, readFileSync, renameSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, type JsonObject, numberField, objectField, parseJson, stringField } from "./json";
import { emptyNotifState, type NotifState } from "./notif-probe";
import { metaDir } from "./paths";

/** `<meta>/notif-probe.json`: the conditional-read validators and poll times. A file that cannot be read starts over. */
export const notifStatePath = () => join(metaDir(), "notif-probe.json");

const seenOf = (o: JsonObject | undefined): Record<string, string> =>
  Object.fromEntries(Object.entries(o ?? {}).flatMap(([k, v]) => (v === String(v) ? [[k, String(v)]] : [])));

export function readNotifState(): NotifState {
  try {
    const raw = parseJson(readFileSync(notifStatePath(), "utf8"));

    if (!isJsonObject(raw)) return emptyNotifState();

    const base = emptyNotifState();

    return {
      etag: stringField(raw, "etag"),
      lastModified: stringField(raw, "lastModified"),
      nextAt: numberField(raw, "nextAt") ?? base.nextAt,
      realAt: numberField(raw, "realAt") ?? base.realAt,
      seen: seenOf(objectField(raw, "seen")),
    };
  } catch {
    return emptyNotifState();
  }
}

export function writeNotifState(state: NotifState): void {
  mkdirSync(metaDir(), { recursive: true });
  const tmp = `${notifStatePath()}.${process.pid}.tmp`;
  writeFileSync(tmp, JSON.stringify(state) + "\n");
  renameSync(tmp, notifStatePath());
}
