// Compare the in-memory Vite output with the desktop assets already built.
// Run from the repository root. Emit package roots only, never absolute paths.
import { build } from "../desktop/ui/node_modules/vite/dist/node/index.js";
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { createHash } from "node:crypto";

const root = resolve("desktop/ui");
const prefix = root.replaceAll("\\", "/").toLowerCase() + "/";
const packages = new Set();
const assets = {};
const result = await build({ root, logLevel: "silent", build: { write: false } });
for (const part of [result].flat()) {
  for (const item of part.output) {
    const bytes = Buffer.from(item.type === "chunk" ? item.code : item.source);
    const file = await readFile(resolve(root, "dist", item.fileName));
    if (!file.equals(bytes)) throw Error("Rebuild desktop UI before auditing");
    assets[item.fileName] = createHash("sha256").update(bytes).digest("hex");
    if (item.type !== "chunk") continue;
    for (const [module, info] of Object.entries(item.modules)) {
      if (!info.renderedLength) continue;
      const path = module.replaceAll("\\", "/").replace(/^\0/, "");
      if (!path.includes("/node_modules/")) continue;
      if (!path.toLowerCase().startsWith(prefix)) throw Error("Unexpected dependency root");
      const relative = path.slice(prefix.length);
      const at = relative.lastIndexOf("node_modules/") + "node_modules/".length;
      const name = relative.slice(at).split("/").slice(0, relative[at] === "@" ? 2 : 1);
      packages.add(relative.slice(0, at) + name.join("/"));
    }
  }
}
if (!packages.size || !assets["index.html"]) throw Error("No desktop bundle");
process.stdout.write(JSON.stringify({ packages: [...packages].sort(), assets }));
