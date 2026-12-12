#![recursion_limit = "512"]

//! Fatia 0 da migração do avatar para Leptos: página estática em SSR.

pub mod generate;
pub mod index;
pub mod texts;

pub use generate::{generate_avatar, GenerateFailure, GenerateRequest};
#[cfg(feature = "server")]
pub use generate::{serve_server_fn, AvatarGenerator, GenerateFuture, GeneratorHandle};
#[cfg(feature = "ssr")]
pub use index::index_html;
pub use index::{AvatarView, IndexBody, IndexPage, IndexProps, LangSwitch};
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
    mount_generate_island();
}

/// Mounts the submit bridge on the status region, when the page has one.
///
/// The island renders only a marker node: the region stays the plain element
/// the rest of the page writes its messages into.
#[cfg(feature = "hydrate")]
fn mount_generate_island() {
    use wasm_bindgen::JsCast;

    let Some(placeholder) = leptos::prelude::document()
        .get_element_by_id("status")
        .and_then(|element| element.dyn_into::<web_sys::HtmlElement>().ok())
    else {
        return;
    };
    let handle = leptos::mount::mount_to(placeholder, GenerateIsland);
    handle.forget();
}

/// The form's submit bridge: renders nothing and, in the browser, sends the
/// form through the server function instead of the JSON endpoint.
#[component]
pub fn GenerateIsland() -> impl IntoView {
    #[cfg(feature = "hydrate")]
    bind_generate_submit();
}

/// Reads a field of the form whether it is an `<input>` or a `<select>`.
#[cfg(feature = "hydrate")]
fn field_value(form: &web_sys::Element, name: &str) -> String {
    use wasm_bindgen::JsCast;

    let Some(field) = form
        .query_selector(&format!("[name=\"{name}\"]"))
        .ok()
        .flatten()
    else {
        return String::new();
    };
    if let Some(select) = field.clone().dyn_into::<web_sys::HtmlSelectElement>().ok() {
        return select.value();
    }
    field
        .dyn_into::<web_sys::HtmlInputElement>()
        .map(|input| input.value())
        .unwrap_or_default()
}

#[cfg(feature = "hydrate")]
fn set_status(message: &str) {
    if let Some(status) = leptos::prelude::document().get_element_by_id("status") {
        status.set_text_content(Some(message));
    }
}

#[cfg(feature = "hydrate")]
fn body_message(name: &str) -> String {
    leptos::prelude::document()
        .body()
        .and_then(|body| body.get_attribute(name))
        .unwrap_or_default()
}

/// Binds the form submit to the generated server function.
///
/// The JSON endpoint stays for the rest of the page; this path exists only
/// when the wasm bundle is loaded, and the page is reloaded afterwards so the
/// gallery keeps coming from the same server render.
#[cfg(feature = "hydrate")]
fn bind_generate_submit() {
    use wasm_bindgen::{closure::Closure, JsCast};

    let document = leptos::prelude::document();
    let Some(form) = document.get_element_by_id("generateForm") else {
        return;
    };
    let Some(form_element) = form.clone().dyn_into::<web_sys::HtmlFormElement>().ok() else {
        return;
    };
    // Marker the JSON handler reads: only the wasm bundle that actually bound
    // the server function turns it on.
    let _ = form_element.set_attribute("data-server-fn", "leptos");
    let handler =
        Closure::<dyn FnMut(web_sys::SubmitEvent)>::new(move |event: web_sys::SubmitEvent| {
            event.prevent_default();
            event.stop_immediate_propagation();
            let element: web_sys::Element = form_element.clone().into();
            let count = field_value(&element, "count").parse::<u32>().unwrap_or(0);
            let size = field_value(&element, "size").parse::<u32>().unwrap_or(0);
            let seed = field_value(&element, "seed");
            let seed = seed.trim();
            let request = GenerateRequest {
                count,
                seed: (!seed.is_empty()).then(|| seed.to_owned()),
                set: field_value(&element, "set"),
                background: field_value(&element, "background"),
                size,
                ttl_days: field_value(&element, "ttl_days").parse::<u32>().ok(),
            };
            if let Some(button) = document.get_element_by_id("generateBtn") {
                if let Some(button) = button.dyn_into::<web_sys::HtmlElement>().ok() {
                    let _ = button.set_attribute("disabled", "true");
                    let _ = button.set_attribute("aria-busy", "true");
                }
            }
            set_status(&body_message("data-msg-generating"));
            let document = document.clone();
            leptos::task::spawn_local(async move {
                match generate_avatar(request).await {
                    Ok(_) => {
                        if let Some(window) = web_sys::window() {
                            let _ = window.location().reload();
                        }
                    }
                    Err(failure) => {
                        let message = if failure.message.trim().is_empty() {
                            body_message("data-msg-error")
                        } else {
                            failure.message
                        };
                        set_status(&message);
                        if let Some(button) = document.get_element_by_id("generateBtn") {
                            if let Some(button) = button.dyn_into::<web_sys::HtmlElement>().ok() {
                                let _ = button.remove_attribute("disabled");
                                let _ = button.remove_attribute("aria-busy");
                            }
                        }
                    }
                }
            });
        });
    let _ = form.add_event_listener_with_callback("submit", handler.as_ref().unchecked_ref());
    handler.forget();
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

#[cfg(all(test, feature = "ssr"))]
mod island_tests {
    use super::*;

    #[test]
    fn the_island_renders_nothing_on_the_server() {
        use leptos::prelude::RenderHtml;

        // The island binds listeners on the client and renders no content: the
        // server sees the hydration marker of an empty view and nothing else.
        let html = view! { <GenerateIsland/> }.to_html();
        assert_eq!(html, "<!>");
    }
}
