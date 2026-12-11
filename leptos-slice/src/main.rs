//! Servidor da fatia Leptos: `/healthz` e `/__leptos`.

#[cfg(feature = "server")]
#[tokio::main]
async fn main() {
    let port = std::env::var("PORT")
        .ok()
        .and_then(|value| value.parse::<u16>().ok())
        .unwrap_or(8099);
    let listener = tokio::net::TcpListener::bind(("0.0.0.0", port))
        .await
        .expect("bind the slice port");
    println!("avatar-leptos listening on http://0.0.0.0:{port}");
    axum::serve(listener, avatar_leptos::routes())
        .await
        .expect("serve the slice");
}

#[cfg(not(feature = "server"))]
fn main() {}
