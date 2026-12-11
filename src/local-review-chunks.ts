import { type FileDiff, parseDiff } from "./focused-diff";
import { flatLine } from "./term";
import type { RiskMark } from "./state";

export const ChunkKind = { Hunk: "hunk", File: "file", Error: "error" } as const;

export type ChunkKind = (typeof ChunkKind)[keyof typeof ChunkKind];

export interface Chunk {
  repo: string;
  file: string;
  kind: ChunkKind;
  header: string;
  lines: string[];
  newStart: number;
  newEnd: number;
}

export const SHIP_PROMPT = "/ship-pr";

const NEW_RANGE = /^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@/;

const STATUS_TEXT: Record<FileDiff["status"], string> = { modified: "modified", added: "new file", deleted: "deleted", renamed: "renamed" };

function fileHeader(f: FileDiff): string {
  const parts = [f.status === "renamed" ? `renamed from ${f.oldPath}` : STATUS_TEXT[f.status], f.binary ? "binary" : "", f.modeChange ? "mode changed" : ""];

  return parts.filter(Boolean).join(", ");
}

function hunkChunk(repo: string, f: FileDiff, h: FileDiff["hunks"][number]): Chunk {
  const m = NEW_RANGE.exec(h.header);
  const start = Math.max(1, Number(m?.[1] ?? 1));
  const count = m?.[2] === undefined ? 1 : Number(m[2]);

  return { repo, file: f.path, kind: ChunkKind.Hunk, header: h.header, lines: h.lines.map((l) => `${l.kind}${l.text}`), newStart: start, newEnd: start + Math.max(count, 1) - 1 };
}

export function chunksOf(repo: string, diffText: string): Chunk[] {
  return parseDiff(diffText).flatMap((f): Chunk[] => (f.hunks.length ? f.hunks.map((h) => hunkChunk(repo, f, h)) : [{ repo, file: f.path, kind: ChunkKind.File, header: fileHeader(f), lines: [], newStart: 0, newEnd: 0 }]));
}

export const chunkKey = (chunk: Chunk): string => [chunk.repo, chunk.file, chunk.kind, chunk.header].join("\0");

export const errorChunk = (repo: string, error: string): Chunk => ({ repo, file: "", kind: ChunkKind.Error, header: error, lines: [], newStart: 0, newEnd: 0 });

export function riskOf(chunk: Chunk, marks: readonly RiskMark[]): RiskMark | undefined {
  return marks.find((m) => m.repo === chunk.repo && m.file === chunk.file && (m.lines === undefined || (m.lines[0] <= chunk.newEnd && m.lines[1] >= chunk.newStart)));
}

export interface ChunkNote {
  chunk: Chunk;
  note: string;
}

const QUOTED_LINES = 3;
const QUOTED_CHARS = 80;

function quoted(chunk: Chunk): string {
  const changed = chunk.lines.filter((l) => l.startsWith("+") || l.startsWith("-")).slice(0, QUOTED_LINES);

  return changed.map((l) => l.slice(0, QUOTED_CHARS)).join(" | ");
}

function place(chunk: Chunk): string {
  const where = chunk.kind === ChunkKind.Hunk ? ` ${chunk.header}` : "";

  return `${chunk.repo}/${chunk.file}${where}`;
}

export function changeRequest(notes: readonly ChunkNote[]): string {
  const asks = notes.map((n, i) => {
    const lines = quoted(n.chunk);

    return `(${i + 1}) ${place(n.chunk)}${lines ? ` [${lines}]` : ""}: ${n.note}`;
  });

  return flatLine(`The user's local review asks for changes. ${asks.join(" ")} Make them, commit, then mark the work with local_review_ready again.`);
}
