import { toDisplayString } from "vue";
import { locale } from "./i18n";
import activity from "./locales/activity.json";
import settings from "./locales/settings.json";
import storage from "./locales/storage.json";
import workspace from "./locales/workspace.json";
import desktop from "./locales/desktop.json";

export const language = () => locale.value;
const catalog = new Map<string, string>(
  Object.entries({ ...activity, ...settings, ...storage, ...workspace, ...desktop }),
);

// Interpolate after translation. Never look up or evaluate a user's arguments.
export function tr(source: string, ...args: unknown[]): string {
  let text = source;
  if (language() === "en-US") {
    const key = source.trim().replace(/\s+/g, " ");
    const value = catalog.get(key);
    if (value) {
      text = (source.startsWith(" ") ? " " : "") + value +
        (source.endsWith(" ") ? " " : "");
    }
  }
  return args.length ? text.replace(/\{(\d+)\}/g, (token, n) =>
    Number(n) < args.length ? toDisplayString(args[Number(n)]) : token) : text;
}

// Older commands return formatted strings, not keys. Match complete messages
// with fixed delimiters. Unknown or ambiguous data stays unchanged.
type Pattern = { parts: string[]; slots: string[]; target: string };
const patterns: Pattern[] = [];
for (const [source, target] of catalog) {
  const slots = source.match(/\{[\w:]*\}/g);
  if (!slots || slots.length > 6) continue;
  const parts = source.split(/\{[\w:]*\}/);
  const boundaries = parts.slice(1, -1);
  if (boundaries.some(s => !s.trim()) || parts.join("").trim().length < 3) continue;
  if (!parts[0] && !parts.at(-1)) continue;
  patterns.push({ parts, slots, target });
}
patterns.sort((a, b) => b.parts[0].length - a.parts[0].length);

function formatted(value: string) {
  for (const { parts, slots, target } of patterns) {
    const end = parts[parts.length - 1];
    if (!value.startsWith(parts[0]) || !value.endsWith(end)) continue;
    const args: string[] = [];
    let start = parts[0].length;
    for (let i = 1; i < parts.length; i++) {
      const delim = parts[i];
      const last = i === slots.length;
      const pos = last ? value.length - end.length : value.indexOf(delim, start);
      if (pos < start || (!last && value.indexOf(delim, pos + delim.length) >= 0)) break;
      args.push(value.slice(start, pos));
      start = pos + delim.length;
    }
    if (args.length !== slots.length) continue;
    let sequential = 0;
    return target.replace(/\{[\w:]*\}/g, token => {
      const index = token === "{}" ? sequential++ : slots.indexOf(token);
      return args[index] ?? token;
    });
  }
  return value;
}

// Only use this for application-owned status messages and labels. Free-form
// paths, names, transcripts, PR titles and tool output bypass this function.
export function displayMessage<T>(value: T): T extends string ? string : T;
export function displayMessage(value: unknown): unknown {
  if (typeof value !== "string" || language() !== "en-US" || !/[\u3400-\u9fff]/.test(value)) return value;
  const exact = catalog.get(value.trim().replace(/\s+/g, " "));
  return exact ?? formatted(value);
}
