import { test, expect } from "../support/fixtures";
import type { Page } from "@playwright/test";

async function openFallback(page: Page): Promise<void> {
  await page.route(/\/static\/hydrate\.js$/, (route) =>
    route.fulfill({ status: 404, body: "" }),
  );
  await page.goto("/");
  await expect(page.locator("#generateForm")).toBeVisible();
  await expect(page.locator("#generateForm")).not.toHaveAttribute(
    "data-server-fn",
  );
  await expect(page.locator("#stageArt")).toHaveAttribute("aria-busy", "false");
}

async function openHydrated(page: Page): Promise<void> {
  await page.goto("/");
  await expect(page.locator("#generateForm")).toHaveAttribute(
    "data-server-fn",
    "leptos",
  );
}

async function generate(page: Page, count: number, seed: string): Promise<void> {
  await page.locator("#seed").fill(seed);
  await page.locator("#count").fill(String(count));
  await page.locator("#generateBtn").click();
  await expect(page.locator(".card")).toHaveCount(count, { timeout: 15_000 });
}

test.describe.configure({ mode: "serial" });

test("page loads, previews load, validity listeners and state restore work", async ({
  page,
}) => {
  await openFallback(page);
  await expect(page.locator("h1")).toHaveText("Gerador de avatares");
  await expect(page.locator("#stageArt")).toHaveClass("stage-art");
  await expect(page.locator("#currentPreview")).toBeVisible();
  await expect(page.locator(".tile img").first()).toHaveAttribute(
    "data-default-alt",
    "",
  );

  await page.locator("#count").evaluate((element) => {
    element.dispatchEvent(new Event("invalid"));
  });
  await expect
    .poll(() =>
      page.locator("#count").evaluate((element) => element.validity.customError),
    )
    .toBe(true);
  await page.locator("#count").fill("1");
  await expect
    .poll(() =>
      page.locator("#count").evaluate((element) => element.validity.customError),
    )
    .toBe(false);

  await page.evaluate(() => {
    sessionStorage.setItem(
      "avatar-form-state",
      JSON.stringify({
        set: "set2",
        background: "bg2",
        seed: "restored",
        count: "3",
        size: "200",
        ttl: "4",
      }),
    );
  });
  await page.reload();
  await expect(page.locator("#set")).toHaveValue("set2");
  await expect(page.locator("#background")).toHaveValue("bg2");
  await expect(page.locator("#seed")).toHaveValue("restored");
  await expect(page.locator("#count")).toHaveValue("3");
  await expect(page.locator("#size")).toHaveValue("200");
  await expect(page.locator("#ttl_days")).toHaveValue("4");

  await page.evaluate(() => {
    sessionStorage.setItem(
      "avatar-form-state",
      JSON.stringify({
        set: "set2",
        background: "bg2",
        seed: "unknown-size",
        count: "3",
        size: "999",
        ttl: "4",
      }),
    );
  });
  await page.reload();
  await expect(page.locator("#seed")).toHaveValue("unknown-size");
  await expect(page.locator("#size")).toHaveValue("50");
});

test("preview selection, form state and a real generation flow", async ({ page }) => {
  await openFallback(page);
  await page.locator('[data-set="set3"]').click();
  await expect(page.locator("#set")).toHaveValue("set3");
  await page.locator('[data-background="bg2"]').click();
  await expect(page.locator("#background")).toHaveValue("bg2");
  await page.locator("#size").selectOption("200");
  await expect(page.locator("#previewSize")).toHaveText("200 × 200 px");
  await page.locator("#seed").fill("e2e-success");
  await page.locator("#count").fill("1");
  await page.locator("#ttl_days").fill("2");
  await page.locator("#generateBtn").click();
  await expect(page.locator(".card")).toHaveCount(1, { timeout: 15_000 });
  await expect(page.locator("#status")).toHaveText("Avatares gerados.");
  await expect(page.locator("#seed")).toHaveValue("e2e-success");
  await expect(page.locator("#set")).toHaveValue("set3");
  await expect(page.locator("#background")).toHaveValue("bg2");
  await expect(page.locator(".card .download")).toHaveAttribute("download", "");
  const image = page.locator(".card img");
  await expect(image).toHaveAttribute("src", /\/avatar\//);
});

test("invalid count and client-side generate errors keep the form usable", async ({
  page,
}) => {
  await openFallback(page);
  await page.locator("#generateForm").evaluate((form) => {
    form.noValidate = true;
  });
  await page.locator("#count").fill("0");
  await page.locator("#generateBtn").click();
  await expect(page.locator("#status")).toHaveText(
    "Informe uma quantidade entre 1 e 50.",
  );
  await expect(page.locator("#count")).toHaveAttribute("aria-invalid", "true");
  await expect(page.locator("#count")).toHaveAttribute(
    "aria-describedby",
    "count-hint status",
  );
  await expect(page.locator("#count")).toBeFocused();

  await page.locator("#count").fill("1");
  let mode = "429";
  await page.route("**/generate", async (route) => {
    if (mode === "429") {
      await route.fulfill({ status: 429, body: "rate limited" });
    } else {
      await route.fulfill({ status: 500, body: "failed" });
    }
  });
  await page.locator("#generateBtn").click();
  await expect(page.locator("#status")).toHaveText(
    "Muitos pedidos. Tente de novo em um minuto.",
  );
  await expect(page.locator("#generateBtn")).toBeEnabled();
  mode = "500";
  await page.locator("#generateBtn").click();
  await expect(page.locator("#status")).toHaveText(
    "Algo deu errado. Tente novamente.",
  );
  await expect(page.locator("#generateBtn")).toBeEnabled();
});

test("delete cancel, partial delete, last delete and delete failure", async ({
  page,
}) => {
  await openFallback(page);
  await generate(page, 2, "e2e-delete");

  page.once("dialog", (dialog) => dialog.dismiss());
  await page.locator(".card .remove").first().click();
  await expect(page.locator(".card")).toHaveCount(2);

  page.once("dialog", (dialog) => dialog.accept());
  await page.locator(".card .remove").first().click();
  await expect(page.locator(".card")).toHaveCount(1);
  await expect(page.locator("#status")).toHaveText("Avatar excluído.");
  await expect(page.locator(".card .remove")).toBeFocused();

  let mode = "fail";
  await page.route("**/avatar/*", async (route) => {
    if (mode === "fail") {
      await route.fulfill({ status: 500, body: "failed" });
    } else {
      await route.continue();
    }
  });
  page.once("dialog", (dialog) => dialog.accept());
  await page.locator(".card .remove").first().click();
  await expect(page.locator("#status")).toHaveText(
    "Algo deu errado. Tente novamente.",
  );
  await expect(page.locator(".card")).toHaveCount(1);
  mode = "pass";
  page.once("dialog", (dialog) => dialog.accept());
  await page.locator(".card .remove").first().click();
  await expect(page.locator(".card")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.locator("#status")).toHaveText("Avatar excluído.");
});

test("clear-all cancel, confirm and failure", async ({ page }) => {
  await openFallback(page);
  await generate(page, 1, "e2e-clear");

  page.once("dialog", (dialog) => dialog.dismiss());
  await page.locator("#clearAllBtn").click();
  await expect(page.locator(".card")).toHaveCount(1);

  let mode = "fail";
  await page.route("**/clear-all", async (route) => {
    if (mode === "fail") {
      await route.fulfill({ status: 500, body: "failed" });
    } else {
      await route.continue();
    }
  });
  page.once("dialog", (dialog) => dialog.accept());
  await page.locator("#clearAllBtn").click();
  await expect(page.locator("#status")).toHaveText(
    "Algo deu errado. Tente novamente.",
  );
  await expect(page.locator(".card")).toHaveCount(1);
  mode = "pass";
  page.once("dialog", (dialog) => dialog.accept());
  await page.locator("#clearAllBtn").click();
  await expect(page.locator(".card")).toHaveCount(0, { timeout: 15_000 });
  await expect(page.locator("#status")).toHaveText("Sessão limpa.");
});

test("archive download succeeds and handles all error mappings", async ({
  page,
}) => {
  await openFallback(page);
  await generate(page, 1, "e2e-download");
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    page.locator("#downloadAllBtn").click(),
  ]);
  expect(download.suggestedFilename()).toBe("avatars.zip");
  await expect(page.locator("#status")).toHaveText("ZIP baixado.");
  await expect(page.locator("#downloadAllBtn")).toBeEnabled();

  let mode = "404";
  await page.route("**/download-all", async (route) => {
    if (mode === "404") {
      await route.fulfill({ status: 404, body: "none" });
    } else if (mode === "429") {
      await route.fulfill({ status: 429, body: "slow down" });
    } else if (mode === "503-json") {
      await route.fulfill({
        status: 503,
        contentType: "application/json",
        body: JSON.stringify({ code: "archive_over_cap", cap: 25 }),
      });
    } else if (mode === "503-bad-json") {
      await route.fulfill({ status: 503, body: "not json" });
    } else {
      await route.fulfill({ status: 500, body: "failed" });
    }
  });
  for (const [nextMode, expected] of [
    ["404", "Não há avatares para baixar."],
    ["429", "Muitos pedidos. Tente de novo em um minuto."],
    ["503-json", "25"],
    ["503-bad-json", "Algo deu errado. Tente novamente."],
    ["500", "Algo deu errado. Tente novamente."],
  ] as const) {
    mode = nextMode;
    await page.locator("#downloadAllBtn").click();
    await expect(page.locator("#status")).toContainText(expected);
    await expect(page.locator("#downloadAllBtn")).toBeEnabled();
  }
});

test("preview failures mark tiles and stage unavailable", async ({ page }) => {
  await page.route("**/preview**", async (route) => {
    await new Promise((resolve) => setTimeout(resolve, 150));
    await route.fulfill({ status: 404, body: "" });
  });
  await page.goto("/");
  await expect(page.locator("#generateForm")).toBeVisible();
  await expect(page.locator(".tile.unavailable").first()).toBeVisible();
  await expect(page.locator(".tile").first()).toHaveAttribute(
    "data-preview-error",
    "Prévia indisponível",
  );
  await expect(page.locator("#stageArt")).toHaveClass(/unavailable/);
  await expect(page.locator("#stageArt")).toHaveAttribute("aria-busy", "false");

  await page.unroute("**/preview**");
  await page.locator(".tile img").first().evaluate((image) => {
    image.src = "/static/favicon.svg";
  });
  await expect(page.locator(".tile").first()).not.toHaveClass(/unavailable/);
});

test("language switch and hydrated guards work in fallback mode", async ({
  page,
}) => {
  await openFallback(page);
  await Promise.all([
    page.waitForLoadState("load"),
    page.locator('nav.lang button[data-lang="en"]').click(),
  ]);
  await expect(page.locator("h1")).toHaveText("Avatar generator");
  await expect(page.locator("#count")).toHaveAttribute("aria-describedby", "count-hint");
  await Promise.all([
    page.waitForLoadState("load"),
    page.locator('nav.lang button[data-lang="pt-br"]').click(),
  ]);
  await expect(page.locator("h1")).toHaveText("Gerador de avatares");

  await page.locator("#generateForm").evaluate((form) => {
    form.dataset.serverFn = "leptos";
  });
  await page.locator("#generateForm").evaluate((form) => {
    form.dispatchEvent(new SubmitEvent("submit", { bubbles: true, cancelable: true }));
  });
  await expect(page.locator("#status")).toHaveText("");
  await page.locator('nav.lang button[data-lang="en"]').click();
  await expect(page.locator("h1")).toHaveText("Gerador de avatares");
});

test("storage failures and corrupt form state are non-fatal", async ({ page }) => {
  await page.addInitScript(() => {
    Storage.prototype.setItem = function () {
      throw new Error("storage disabled");
    };
    Storage.prototype.getItem = function () {
      throw new Error("storage disabled");
    };
    Storage.prototype.removeItem = function () {
      throw new Error("storage disabled");
    };
  });
  await openFallback(page);
  await generate(page, 1, "e2e-storage");
  await expect(page.locator(".card")).toHaveCount(1);
  await expect(page.locator("#status")).toHaveText("");
});

test("corrupt saved form state falls back to defaults", async ({ page }) => {
  await page.addInitScript(() => {
    sessionStorage.setItem("avatar-form-state", "{not-json");
  });
  await openFallback(page);
  await expect(page.locator("#seed")).toHaveValue("");
  await expect(page.locator("#set")).toHaveValue("set1");
});

test("hydrated Leptos form submits through the server function and switches language", async ({
  page,
}) => {
  await openHydrated(page);
  await page.locator("#seed").fill("e2e-hydrated");
  await page.locator("#count").fill("1");
  await page.locator("#generateBtn").click();
  await expect(page.locator(".card")).toHaveCount(1, { timeout: 20_000 });
  await expect(page.locator("#generateForm")).toHaveAttribute(
    "data-server-fn",
    "leptos",
  );
  await Promise.all([
    page.waitForLoadState("load"),
    page.locator('nav.lang button[data-lang="en"]').click(),
  ]);
  await expect(page.locator("h1")).toHaveText("Avatar generator");
});
