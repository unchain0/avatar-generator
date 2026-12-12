#![recursion_limit = "512"]

//! Fatia 0 da migração do avatar para Leptos: página estática em SSR.

pub mod index;
pub mod texts;

#[cfg(feature = "ssr")]
pub use index::index_html;
#[cfg(feature = "hydrate")]
pub use index::LangSwitch;
pub use index::{AvatarView, IndexBody, IndexPage, IndexProps};
pub use texts::{Lang, Texts, EN, PT_BR};

use leptos::prelude::*;

/// Página da fatia, renderizada por `leptos::ssr` no servidor.
#[component]
pub fn SlicePage() -> impl IntoView {
    view! {
        <html lang="pt-BR">
            <head>
                <meta charset="utf-8"/>
                <title>"Avatar · Leptos"</title>
            </head>
            <body>
                <main>
                    <h1>"Avatar generator"</h1>
                    <p>"Fatia 0: página estática renderizada por Leptos SSR."</p>
                </main>
            </body>
        </html>
    }
}

/// Documento completo com a página da fatia.
#[cfg(feature = "ssr")]
pub fn page_html() -> String {
    format!("<!DOCTYPE html>{}", view! { <SlicePage/> }.to_html())
}

/// Rotas da fatia, para montar ao lado do servidor atual.
#[cfg(feature = "server")]
pub fn routes() -> axum::Router {
    axum::Router::new()
        .route("/healthz", axum::routing::get(healthz))
        .route("/__leptos", axum::routing::get(page))
}

#[cfg(feature = "server")]
async fn healthz() -> &'static str {
    "ok"
}

#[cfg(feature = "server")]
async fn page() -> axum::response::Html<String> {
    axum::response::Html(page_html())
}

/// Entry point of the cargo-leptos bundle: rebuilds the index tree from the
/// props embedded in the document and hydrates the server-rendered DOM.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate(props: String) {
    let Ok(props) = serde_json::from_str::<IndexProps>(&props) else {
        return;
    };
    let lang = props.lang;
    use wasm_bindgen::JsCast;

    let document = leptos::prelude::document();
    let nav = document
        .query_selector("nav.lang")
        .ok()
        .flatten()
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok());
    let Some(nav) = nav else {
        leptos::logging::warn!("language switch nav not found; skipping hydration");
        return;
    };
    nav.set_inner_html("");
    let handle = leptos::mount::mount_to(nav, move || view! { <LangSwitch lang=lang/> });
    handle.forget();
    bind_language_buttons();
}

#[cfg(feature = "hydrate")]
fn bind_language_buttons() {
    use crate::index::switch_language;
    use wasm_bindgen::{closure::Closure, JsCast};

    for code in ["pt-br", "en"] {
        let selector = format!("nav.lang button[data-lang=\"{code}\"]");
        let Some(button) = leptos::prelude::document()
            .query_selector(&selector)
            .ok()
            .flatten()
        else {
            continue;
        };
        let handler = Closure::<dyn FnMut()>::new(move || switch_language(code));
        let _ = button.add_event_listener_with_callback("click", handler.as_ref().unchecked_ref());
        handler.forget();
    }
}
