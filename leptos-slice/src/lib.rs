//! Fatia 0 da migração: uma página estática renderizada por `leptos::ssr`.
//!
//! O app Axum continua dono das rotas; esta crate só prova que SSR e wasm
//! compilam no mesmo repositório, sem tocar em nenhuma rota existente.

use leptos::prelude::*;

/// A página servida em `/__leptos`. O status vem de `/healthz` para provar
/// que o HTML do Leptos enxerga o estado do servidor atual.
#[component]
pub fn SlicePage(status: String) -> impl IntoView {
    view! {
        <main class="slice">
            <h1>"Leptos slice"</h1>
            <p id="slice-status">{status}</p>
        </main>
    }
}

/// HTML completo da página, para o servidor montar em uma rota.
pub fn render(status: &str) -> String {
    view! { <SlicePage status=status.to_string()/> }.to_html()
}

#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    console_error_panic_hook::set_once();
    leptos::mount::hydrate_body(|| view! { <SlicePage status="ok".to_string()/> });
}
