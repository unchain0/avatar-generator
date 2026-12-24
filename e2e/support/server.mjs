import { spawn } from "node:child_process";
import fs from "node:fs";
import http from "node:http";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(path.dirname(fileURLToPath(import.meta.url)), "../..");
const port = Number(process.env.E2E_PORT ?? "43210");
const upstreamPort = Number(process.env.E2E_UPSTREAM_PORT ?? "43211");
const appBin = process.env.E2E_APP_BIN ?? path.join(root, "target/debug/avatar-generator");
const siteRoot = process.env.E2E_LEPTOS_SITE_ROOT ?? path.join(root, "target/site");

if (!fs.existsSync(appBin)) {
  console.error(`E2E app binary not found: ${appBin}. Run cargo build -p avatar-generator.`);
  process.exit(1);
}

const png = fs.readFileSync(path.join(root, "static/favicon-32.png"));
const upstream = http.createServer((_request, response) => {
  response.writeHead(200, {
    "content-type": "image/png",
    "content-length": png.length,
  });
  response.end(png);
});

await new Promise((resolve) => upstream.listen(upstreamPort, "127.0.0.1", resolve));

const app = spawn(appBin, [], {
  env: {
    ...process.env,
    PORT: String(port),
    STATIC_DIR: path.join(root, "static"),
    LEPTOS_SITE_ROOT: siteRoot,
    ROBOHASH_BASE_URL: `http://127.0.0.1:${upstreamPort}`,
    RUST_LOG: "error",
    TRUSTED_PROXY_CIDRS: "",
  },
  stdio: ["ignore", "inherit", "inherit"],
});

let stopping = false;
function stop(code = 0) {
  if (stopping) {
    return;
  }
  stopping = true;
  app.kill("SIGTERM");
  upstream.close();
  setTimeout(() => {
    app.kill("SIGKILL");
    process.exit(code);
  }, 2000).unref();
}

process.on("SIGINT", () => stop(0));
process.on("SIGTERM", () => stop(0));
app.on("exit", (code) => {
  if (!stopping) {
    upstream.close();
    process.exit(code ?? 1);
  }
});

let ready = false;
for (let attempt = 0; attempt < 300; attempt += 1) {
  try {
    const response = await fetch(`http://127.0.0.1:${port}/healthz`);
    if (response.ok) {
      ready = true;
      console.log(`E2E server ready on http://127.0.0.1:${port}`);
      break;
    }
  } catch {
    // The app is still starting or applying migrations.
  }
  await new Promise((resolve) => setTimeout(resolve, 100));
}

if (!ready) {
  console.error("E2E server did not become ready");
  stop(1);
}
