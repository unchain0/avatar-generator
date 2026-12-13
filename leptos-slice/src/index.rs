//! The index page as a Leptos component: SSR document for `GET /` and the
//! same tree for hydration in the browser.

use crate::texts::Texts;
use leptos::prelude::*;
use serde::{Deserialize, Serialize};

/// One gallery card. Serialized by the generation API and by the page props,
/// so it is the single description of an avatar in the UI.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct AvatarView {
    pub id: String,
    pub seed: String,
    pub seed_short: String,
    pub set: String,
    pub background: String,
    pub size: u32,
    pub expires_at: String,
}

/// Everything the page needs. `texts` is skipped in the serialized copy the
/// client reads back: it is reconstructed from `lang`, so the copy appears
/// once in the document.
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct IndexProps {
    pub lang: String,
    #[serde(skip)]
    pub texts: Texts,
    pub default_ttl: i64,
    pub max_ttl: i64,
    pub avatars: Vec<AvatarView>,
}

/// Complete HTML document for the index page.
#[component]
pub fn IndexPage(
    lang: String,
    texts: Texts,
    default_ttl: i64,
    max_ttl: i64,
    avatars: Vec<AvatarView>,
    body_html: String,
) -> impl IntoView {
    let props = IndexProps {
        lang: lang.clone(),
        texts,
        default_ttl,
        max_ttl,
        avatars,
    };
    let props_json = serde_json::to_string(&props).expect("index props serialize");
    let IndexProps { lang, texts, .. } = props;

    view! {
        <html lang=lang.clone()>
            <head>
                <meta charset="utf-8"/>
                <meta name="viewport" content="width=device-width, initial-scale=1"/>
                <title>{texts.page_title}</title>
                <link rel="icon" href="/static/favicon.ico" sizes="32x32"/>
                <link rel="icon" href="/static/favicon.svg" type="image/svg+xml"/>
                <link rel="apple-touch-icon" href="/static/favicon-180.png"/>
                <meta name="theme-color" content="#f6f6f4"/>
                <link rel="stylesheet" href="/static/style.css"/>
                <meta name="avatar-props" content=props_json/>
                <script src="/static/app.js" defer></script>
                <script type="module" src="/static/hydrate.js"></script>
            </head>
            <body
                data-confirm-delete=texts.confirm_delete
                data-confirm-clear=texts.confirm_clear
                data-msg-generating=texts.msg_generating
                data-msg-generated=texts.msg_generated
                data-msg-deleted=texts.msg_deleted
                data-msg-cleared=texts.msg_cleared
                data-msg-error=texts.msg_error
                data-msg-invalid=texts.msg_invalid
                data-msg-ttl-invalid=texts.msg_ttl_invalid
                data-msg-archive-empty=texts.msg_archive_empty
                data-msg-rate-limited=texts.msg_rate_limited
                data-msg-archive-ready=texts.msg_archive_ready
                data-msg-archive-over-cap=texts.msg_archive_over_cap
                data-msg-preview-unavailable=texts.preview_unavailable
                inner_html=body_html
            ></body>
        </html>
    }
}

/// The check mark on a pressed tile: a second cue, so selection is never
/// colour alone. Decorative, so it stays out of the button's accessible name.
fn tick_mark() -> impl IntoView {
    view! {
        <svg
            class="tick"
            aria-hidden="true"
            width="14"
            height="14"
            viewBox="0 0 16 16"
        >
            <path
                d="M3 8.5l3.2 3.2L13 5"
                fill="none"
                stroke="currentColor"
                stroke-width="2"
                stroke-linecap="round"
                stroke-linejoin="round"
            ></path>
        </svg>
    }
}

/// The body content, reused by hydration so the client walks exactly the
/// nodes the server rendered (the trailing scripts stay outside the tree).
#[component]
pub fn IndexBody(
    lang: String,
    texts: Texts,
    default_ttl: i64,
    max_ttl: i64,
    avatars: Vec<AvatarView>,
) -> impl IntoView {
    let no_avatars = avatars.is_empty();
    // A `class` attribute of a non-inert element is serialized after the
    // other attributes. The header nav and the two hint paragraphs are pinned
    // by the integration tests to the template order, so they are nested
    // literal elements per language: Leptos serializes those source-order.
    let header = match lang.as_str() {
        "en" => view! {
            <header class="bar">
                <a class="brand" href="/">
                    <img src="/static/favicon.svg" alt="" width="28" height="28"/>
                    <span>{texts.app_title}</span>
                </a>
                <nav class="lang" aria-label="Language">
                    <span data-lang-switch="" style="display: contents">
                    <button
                        type="button"
                        data-lang="pt-br"
                        aria-label="Português (PT)"
                        aria-pressed="false"
                    >
                        "PT"
                    </button>
                    <button
                        type="button"
                        data-lang="en"
                        aria-label="English (EN)"
                        class="on"
                        aria-pressed="true"
                    >
                        "EN"
                    </button>
                    </span>
                </nav>
            </header>
        }
        .into_any(),
        _ => view! {
            <header class="bar">
                <a class="brand" href="/">
                    <img src="/static/favicon.svg" alt="" width="28" height="28"/>
                    <span>{texts.app_title}</span>
                </a>
                <nav class="lang" aria-label="Idioma">
                    <span data-lang-switch="" style="display: contents">
                    <button
                        type="button"
                        data-lang="pt-br"
                        aria-label="Português (PT)"
                        class="on"
                        aria-pressed="true"
                    >
                        "PT"
                    </button>
                    <button
                        type="button"
                        data-lang="en"
                        aria-label="English (EN)"
                        aria-pressed="false"
                    >
                        "EN"
                    </button>
                    </span>
                </nav>
            </header>
        }
        .into_any(),
    };
    let count_field = match lang.as_str() {
        "en" => view! {
            <div class="field">
                <label for="count">{texts.count_label}" (1–50)"</label>
                <p class="sr" id="count-hint">"1 to 50"</p>
                <input
                    type="number"
                    id="count"
                    name="count"
                    min="1"
                    max="50"
                    value="1"
                    required=true
                    aria-describedby="count-hint"
                />
            </div>
        }
        .into_any(),
        _ => view! {
            <div class="field">
                <label for="count">{texts.count_label}" (1–50)"</label>
                <p class="sr" id="count-hint">"1 a 50"</p>
                <input
                    type="number"
                    id="count"
                    name="count"
                    min="1"
                    max="50"
                    value="1"
                    required=true
                    aria-describedby="count-hint"
                />
            </div>
        }
        .into_any(),
    };
    let ttl_field = match lang.as_str() {
        "en" => view! {
            <div class="field">
                <label for="ttl_days">{texts.ttl_label}</label>
                <p class="sr" id="ttl-hint">"1 to 7 days"</p>
                <input
                    type="number"
                    id="ttl_days"
                    name="ttl_days"
                    min="1"
                    max=max_ttl
                    value=default_ttl
                    aria-describedby="ttl-hint"
                />
            </div>
        }
        .into_any(),
        _ => view! {
            <div class="field">
                <label for="ttl_days">{texts.ttl_label}</label>
                <p class="sr" id="ttl-hint">"1 a 7 dias"</p>
                <input
                    type="number"
                    id="ttl_days"
                    name="ttl_days"
                    min="1"
                    max=max_ttl
                    value=default_ttl
                    aria-describedby="ttl-hint"
                />
            </div>
        }
        .into_any(),
    };
    let cards = avatars.into_iter().map(|avatar| {
        let id = avatar.id;
        let seed = avatar.seed;
        let seed_short = avatar.seed_short;
        let size = avatar.size;
        let line = format!(
            "{} · {} · {} {} UTC",
            avatar.set, avatar.background, texts.expires_label, avatar.expires_at
        );
        let download_label = format!("{} avatar {}", texts.download, seed_short);
        let delete_label = format!("{} avatar {}", texts.delete, seed_short);

        view! {
            <article class="card" data-id=id.clone()>
                <img
                    src=format!("/avatar/{id}")
                    alt=""
                    loading="lazy"
                    width=size
                    height=size
                />
                <p class="line">{line}</p>
                <p class="seed" title=seed>{seed_short.clone()}</p>
                <div class="card-act">
                    <a
                        class="download"
                        href=format!("/download/{id}")
                        download=true
                        aria-label=download_label
                    >
                        {texts.download}
                    </a>
                    <button
                        type="button"
                        class="remove"
                        data-delete=id.clone()
                        data-seed=seed_short
                        aria-label=delete_label
                    >
                        {texts.delete}
                    </button>
                </div>
            </article>
        }
    });

    let gallery = if no_avatars {
        view! {
            <div class="empty">
                <h3>{texts.empty_title}</h3>
                <p>{texts.empty_hint}</p>
            </div>
        }
        .into_any()
    } else {
        cards.collect_view().into_any()
    };

    view! {
        <a class="skip" href="#main">{texts.skip_to_content}</a>

        {header}

        <main id="main" class="shell">
            <div class="head">
                <h1>{texts.title}</h1>
                <p>{texts.lede}</p>
            </div>

            <section class="workspace" aria-label=texts.preview_label>
                <form id="generateForm" class="panel">
                    <fieldset class="pick">
                        <legend>{texts.set_label}</legend>
                        <div class="tiles" id="setPreview">
                            <button
                                type="button"
                                class="tile"
                                data-set="set1"
                                aria-pressed="true"
                                aria-label="Set 1"
                            >
                                <img
                                    src="/preview?set=set1&background=bg1&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                    fetchpriority="high"
                                />
                                <span>"Set 1"</span>
                                {tick_mark()}
                            </button>
                            <button
                                type="button"
                                class="tile"
                                data-set="set2"
                                aria-pressed="false"
                                aria-label="Set 2"
                            >
                                <img
                                    src="/preview?set=set2&background=bg1&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>"Set 2"</span>
                                {tick_mark()}
                            </button>
                            <button
                                type="button"
                                class="tile"
                                data-set="set3"
                                aria-pressed="false"
                                aria-label="Set 3"
                            >
                                <img
                                    src="/preview?set=set3&background=bg1&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>"Set 3"</span>
                                {tick_mark()}
                            </button>
                            <button
                                type="button"
                                class="tile"
                                data-set="set4"
                                aria-pressed="false"
                                aria-label="Set 4"
                            >
                                <img
                                    src="/preview?set=set4&background=bg1&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>"Set 4"</span>
                                {tick_mark()}
                            </button>
                            <button
                                type="button"
                                class="tile"
                                data-set="set5"
                                aria-pressed="false"
                                aria-label="Set 5"
                            >
                                <img
                                    src="/preview?set=set5&background=bg1&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>"Set 5"</span>
                                {tick_mark()}
                            </button>
                        </div>
                    </fieldset>

                    <fieldset class="pick">
                        <legend>{texts.background_label}</legend>
                        <div class="tiles" id="bgPreview">
                            <button
                                type="button"
                                class="tile"
                                data-background="bg1"
                                aria-pressed="true"
                                aria-label="BG 1"
                            >
                                <img
                                    src="/preview?set=set1&background=bg1&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>"BG 1"</span>
                                {tick_mark()}
                            </button>
                            <button
                                type="button"
                                class="tile"
                                data-background="bg2"
                                aria-pressed="false"
                                aria-label="BG 2"
                            >
                                <img
                                    src="/preview?set=set1&background=bg2&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>"BG 2"</span>
                                {tick_mark()}
                            </button>
                            <button
                                type="button"
                                class="tile"
                                data-background="none"
                                aria-pressed="false"
                                aria-label=texts.bg_none
                            >
                                <img
                                    src="/preview?set=set1&background=none&size=168"
                                    alt=""
                                    width="56"
                                    height="56"
                                />
                                <span>{texts.bg_none}</span>
                                {tick_mark()}
                            </button>
                        </div>
                    </fieldset>

                    <div class="fields">
                        <div class="field">
                            <label for="seed">{texts.seed_label}</label>
                            <input
                                type="text"
                                id="seed"
                                name="seed"
                                maxlength="128"
                                placeholder=texts.seed_placeholder
                                autocomplete="off"
                            />
                            <p class="note">{texts.seed_note}</p>
                        </div>
                        {count_field}
                        <div class="field">
                            <label for="size">{texts.size_label}</label>
                            <select id="size" name="size">
                                <option value="50">"50 × 50"</option>
                                <option value="100">"100 × 100"</option>
                                <option value="200">"200 × 200"</option>
                                <option value="300">"300 × 300"</option>
                                <option value="400">"400 × 400"</option>
                                <option value="500">"500 × 500"</option>
                                <option value="640">"640 × 640"</option>
                                <option value="800">"800 × 800"</option>
                                <option value="1024">"1024 × 1024"</option>
                            </select>
                        </div>
                        {ttl_field}
                    </div>

                    <input type="hidden" id="set" name="set" value="set1"/>
                    <input type="hidden" id="background" name="background" value="bg1"/>

                    <div class="submit">
                        <button type="submit" id="generateBtn" class="primary">
                            {texts.generate_btn}
                        </button>
                    </div>
                </form>

                <div class="stage">
                    <div class="stage-head">
                        <span>{texts.preview_label}</span>
                        <span>
                            <span class="sr">{texts.size_label}" "</span>
                            <span id="previewSize">"50 × 50 px"</span>
                        </span>
                    </div>
                    <div class="stage-art" id="stageArt" aria-busy="true">
                        <img
                            id="currentPreview"
                            src="/preview?set=set1&background=bg1&size=848"
                            alt=texts.avatar_alt
                            width="848"
                            height="848"
                            sizes="(min-width: 861px) 424px, 100vw"
                            fetchpriority="high"
                        />
                        <div class="fallback">
                            <img src="/static/favicon.svg" alt="" width="40" height="40"/>
                            <span>{texts.preview_unavailable}</span>
                        </div>
                    </div>
                </div>
            </section>

            <p id="status" class="status" role="status" aria-live="polite"></p>

            <section class="collection" aria-labelledby="galleryTitle">
                <div class="collection-head">
                    <h2 id="galleryTitle" tabindex="-1">{texts.gallery_title}</h2>
                    <div class="act">
                        <button
                            type="button"
                            id="downloadAllBtn"
                            class="ghost"
                            disabled=no_avatars
                        >
                            {texts.download_all_btn}
                        </button>
                        <button
                            type="button"
                            id="clearAllBtn"
                            class="quiet"
                            disabled=no_avatars
                        >
                            {texts.clear_all_btn}
                        </button>
                    </div>
                </div>

                <div id="gallery" class="grid">{gallery}</div>
            </section>
        </main>

        <footer class="foot">
            <span>{texts.footer_note}</span>
            <a href="https://robohash.org/" target="_blank" rel="noreferrer">
                "robohash.org"
                <span class="sr">" "{texts.new_tab}</span>
            </a>
        </footer>
    }
}

/// The two language buttons, hydrated in place inside the server-rendered nav.
#[component]
pub fn LangSwitch(lang: String) -> impl IntoView {
    let english = lang == "en";
    view! {
        <span data-lang-switch="" style="display: contents">
        <button
            type="button"
            data-lang="pt-br"
            aria-label="Português (PT)"
            aria-pressed=(!english).to_string()
            class=if english { "" } else { "on" }
        >
            "PT"
        </button>
        <button
            type="button"
            data-lang="en"
            aria-label="English (EN)"
            aria-pressed=english.to_string()
            class=if english { "on" } else { "" }
        >
            "EN"
        </button>
        </span>
    }
}

/// Persists the chosen language and asks the server to render the page again,
/// matching the cookie the server reads on the next request.
#[cfg(feature = "hydrate")]
pub(crate) fn switch_language(code: &str) {
    use wasm_bindgen::JsCast;

    if let Some(window) = web_sys::window() {
        if let Some(document) = window
            .document()
            .and_then(|document| document.dyn_into::<web_sys::HtmlDocument>().ok())
        {
            let _ = document.set_cookie(&format!(
                "lang={code}; Path=/; Max-Age=31536000; SameSite=Lax"
            ));
        }
        let _ = window.location().reload();
    }
}

/// Renders the complete document for `GET /`.
#[cfg(feature = "ssr")]
pub fn index_html(props: IndexProps) -> String {
    let IndexProps {
        lang,
        texts,
        default_ttl,
        max_ttl,
        avatars,
    } = props;
    let body_html = view! {
        <IndexBody
            lang=lang.clone()
            texts=texts
            default_ttl=default_ttl
            max_ttl=max_ttl
            avatars=avatars.clone()
        />
    }
    .to_html_branching();
    let page = view! {
        <IndexPage
            lang=lang
            texts=texts
            default_ttl=default_ttl
            max_ttl=max_ttl
            avatars=avatars
            body_html=body_html
        />
    };
    format!("<!DOCTYPE html>{}", page.to_html())
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::LangSwitch;

    fn rendered(lang: &str) -> String {
        use leptos::prelude::RenderHtml;
        leptos::prelude::view! { <LangSwitch lang=lang.to_string()/> }.to_html()
    }

    #[test]
    fn lang_switch_renders_pt_and_en_with_the_pressed_button() {
        let pt = rendered("pt-br");
        assert!(pt.contains("data-lang=\"pt-br\""), "{pt}");
        assert!(pt.contains("aria-label=\"Português (PT)\""), "{pt}");
        assert!(pt.contains("aria-pressed=\"true\""), "{pt}");
        assert!(pt.contains("class=\"on\""), "{pt}");
        assert!(pt.contains("data-lang=\"en\""), "{pt}");
        assert!(pt.contains("aria-label=\"English (EN)\""), "{pt}");
        assert!(pt.contains(">PT</button>"), "{pt}");

        let en = rendered("en");
        assert!(en.contains("data-lang=\"en\""), "{en}");
        assert!(
            en.contains("<button type=\"button\" data-lang=\"en\" aria-label=\"English (EN)\" aria-pressed=\"true\" class=\"on\">"),
            "{en}"
        );
        assert!(
            en.contains("<button type=\"button\" data-lang=\"pt-br\" aria-label=\"Português (PT)\" aria-pressed=\"false\" class=\"\">"),
            "{en}"
        );
    }
}
