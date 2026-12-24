import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const coverage = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../.coverage");
fs.rmSync(coverage, { recursive: true, force: true });
