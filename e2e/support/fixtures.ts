import { test as base, expect } from "@playwright/test";
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const coverageDir = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../.coverage");

type CoverageFixtures = {
  collectCoverage: void;
};

export const test = base.extend<CoverageFixtures>({
  collectCoverage: [
    async ({ page }, use, testInfo) => {
      await page.coverage.startJSCoverage({ resetOnNavigation: false });
      await use();
      const entries = await page.coverage.stopJSCoverage();
      fs.mkdirSync(coverageDir, { recursive: true });
      fs.writeFileSync(
        path.join(coverageDir, `${testInfo.testId}.json`),
        JSON.stringify(entries),
      );
    },
    { auto: true },
  ],
});

export { expect };
