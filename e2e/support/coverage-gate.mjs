import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import v8toIstanbul from "v8-to-istanbul";
import libCoverage from "istanbul-lib-coverage";

const e2eDir = path.dirname(fileURLToPath(import.meta.url));
const root = path.resolve(e2eDir, "../..");
const coverageDir = path.join(e2eDir, "../.coverage");
const targets = new Map([
  ["/static/app.js", path.join(root, "static/app.js")],
  ["/static/hydrate.js", path.join(root, "static/hydrate.js")],
]);

const entriesByUrl = new Map();
if (fs.existsSync(coverageDir)) {
  for (const file of fs.readdirSync(coverageDir)) {
    if (!file.endsWith(".json")) {
      continue;
    }
    const entries = JSON.parse(fs.readFileSync(path.join(coverageDir, file), "utf8"));
    for (const entry of entries) {
      const url = new URL(entry.url).pathname;
      if (!targets.has(url)) {
        continue;
      }
      if (!entriesByUrl.has(url)) {
        entriesByUrl.set(url, []);
      }
      entriesByUrl.get(url).push(entry);
    }
  }
}

const merged = libCoverage.createCoverageMap({});
for (const [url, entries] of entriesByUrl) {
  const filePath = targets.get(url);
  for (const entry of entries) {
    const converter = v8toIstanbul(filePath, 0, { source: entry.source });
    await converter.load();
    converter.applyCoverage(entry.functions);
    const converted = converter.toIstanbul();
    merged.merge(libCoverage.createFileCoverage(converted[filePath]));
  }
}

let failed = false;
for (const [url, filePath] of targets) {
  if (!entriesByUrl.has(url)) {
    console.error(`no browser coverage collected for ${url}`);
    failed = true;
    continue;
  }
  const coverage = merged.fileCoverageFor(filePath);
  const lines = coverage.getLineCoverage();
  const uncovered = Object.entries(lines)
    .filter(([, count]) => count === 0)
    .map(([line]) => Number(line))
    .sort((a, b) => a - b);
  const total = Object.keys(lines).length;
  const covered = total - uncovered.length;
  if (uncovered.length > 0) {
    failed = true;
    console.error(`${url}: ${covered}/${total} lines covered; missing ${uncovered.join(", ")}`);
  } else {
    console.log(`${url}: ${covered}/${total} lines covered (100%)`);
  }
}

if (failed) {
  process.exit(1);
}
