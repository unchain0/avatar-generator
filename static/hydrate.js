// Hydration bootstrap: the document carries the page props in a meta tag and
// the cargo-leptos bundle in /pkg. When the bundle is missing the import
// fails and the server-rendered page keeps working through app.js.
import init, { hydrate } from "/pkg/avatar-leptos.js";

const props = document.querySelector('meta[name="avatar-props"]');
await init({ module_or_path: "/pkg/avatar-leptos.wasm" });
hydrate(props ? props.content : "");
