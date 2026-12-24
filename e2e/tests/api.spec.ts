import { test, expect } from "@playwright/test";

test("public HTTP API, static assets and Leptos routes work end to end", async ({
  request,
}) => {
  const health = await request.get("/healthz");
  expect(health.status()).toBe(200);
  expect(await health.text()).toBe("ok");

  const index = await request.get("/api/v1");
  expect(index.ok()).toBe(true);
  const indexBody = await index.json();
  expect(indexBody.openapi).toBe("/api/v1/openapi.json");
  expect(indexBody.endpoints).toHaveLength(3);

  const openapi = await request.get("/api/v1/openapi.json");
  expect(openapi.ok()).toBe(true);
  const spec = await openapi.json();
  expect(spec.openapi).toBe("3.1.0");
  expect(spec.paths["/api/v1/avatars/{seed}"]).toBeTruthy();

  const avatar = await request.get("/api/v1/avatars/e2e-api?set=set2&bg=bg1&size=120");
  expect(avatar.status()).toBe(200);
  expect(avatar.headers()["content-type"]).toContain("image/png");
  const etag = avatar.headers()["etag"];
  expect(etag).toMatch(/^"[0-9a-f]{64}"$/);
  const body = await avatar.body();
  expect(body.length).toBeGreaterThan(0);

  const notModified = await request.get("/api/v1/avatars/e2e-api?set=set2&bg=bg1&size=120", {
    headers: { "if-none-match": etag },
  });
  expect(notModified.status()).toBe(304);

  const metadata = await request.get("/api/v1/avatars/e2e-api/metadata?size=120");
  expect(metadata.ok()).toBe(true);
  const metadataBody = await metadata.json();
  expect(metadataBody.sha256).toHaveLength(64);
  expect(metadataBody.width).toBe(120);

  const batch = await request.post("/api/v1/batches", {
    data: { seed: "e2e-batch", count: 2, set: "set3", background: "bg2", size: 120 },
  });
  expect(batch.ok()).toBe(true);
  const batchBody = await batch.json();
  expect(batchBody.count).toBe(2);
  expect(batchBody.avatars).toHaveLength(2);

  const invalid = await request.post("/api/v1/batches", {
    data: { count: 51 },
  });
  expect(invalid.status()).toBe(400);
  expect((await invalid.json()).code).toBe("invalid_count");

  const leptos = await request.get("/__leptos");
  expect(leptos.ok()).toBe(true);
  expect(await leptos.text()).toContain("Avatar generator");

  const css = await request.get("/static/style.css");
  expect(css.ok()).toBe(true);
  expect(css.headers()["content-type"]).toContain("text/css");

  const bundle = await request.get("/pkg/avatar-leptos.js");
  expect(bundle.ok()).toBe(true);
  expect(bundle.headers()["content-type"]).toContain("javascript");
});
