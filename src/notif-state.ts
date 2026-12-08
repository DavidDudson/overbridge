import { readFileSync } from "node:fs";
import { join } from "node:path";
import { isJsonObject, isJsonString, type JsonObject, numberField, objectField, parseJson, stringField } from "./json";
import { emptyNotifState, type NotifState } from "./notif-probe";
import { metaDir } from "./paths";
import { writeJsonAtomic } from "./progress-facts";

/** `<meta>/notif-probe.json`: the conditional-read validators and poll times. A file that cannot be read starts over. */
export const notifStatePath = () => join(metaDir(), "notif-probe.json");

const seenOf = (o: JsonObject | undefined): Record<string, string> =>
  Object.fromEntries(Object.entries(o ?? {}).flatMap(([k, v]) => (isJsonString(v) ? [[k, v]] : [])));

export function readNotifState(): NotifState {
  try {
    const raw = parseJson(readFileSync(notifStatePath(), "utf8"));

    if (!isJsonObject(raw)) return emptyNotifState();

    const base = emptyNotifState();

    return {
      etag: stringField(raw, "etag"),
      lastModified: stringField(raw, "lastModified"),
      nextAt: numberField(raw, "nextAt") ?? base.nextAt,
      retryAt: numberField(raw, "retryAt") ?? base.retryAt,
      realAt: numberField(raw, "realAt") ?? base.realAt,
      seen: seenOf(objectField(raw, "seen")),
    };
  } catch {
    return emptyNotifState();
  }
}

export function writeNotifState(state: NotifState): void {
  writeJsonAtomic(notifStatePath(), state);
}
