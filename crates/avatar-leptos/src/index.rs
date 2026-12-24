//! The index page as a Leptos component: SSR document for `GET /` and the
//! same tree for hydration in the browser.

use crate::texts::{Lang, Texts};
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
    pub max_session_avatars: usize,
    pub avatars: Vec<AvatarView>,
}

/// Complete HTML document for the index page.
#[component]
#[allow(clippy::must_use_candidate)]
pub fn IndexPage(
    lang: String,
    texts: Texts,
    default_ttl: i64,
    max_ttl: i64,
    max_session_avatars: usize,
    avatars: Vec<AvatarView>,
    body_html: String,
) -> impl IntoView {
    let props = IndexProps {
        lang,
        texts,
        default_ttl,
        max_ttl,
        max_session_avatars,
        avatars,
    };
    let props_json = serde_json::to_string(&props).expect("index props serialize");
    let IndexProps { lang, texts, .. } = props;

    view! {
        <html lang=lang>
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
                data-generate-one=texts.generate_btn_one
                data-generate-many=texts.generate_btn
                data-generate-busy=texts.generate_btn_busy
                data-msg-generating=texts.msg_generating
                data-msg-generated=texts.msg_generated
                data-msg-deleted=texts.msg_deleted
                data-msg-cleared=texts.msg_cleared
                data-msg-error=texts.msg_error
                data-msg-invalid=texts.msg_invalid
                data-msg-ttl-invalid=texts.msg_ttl_invalid
                data-msg-archive-empty=texts.msg_archive_empty
                data-msg-rate-limited=texts.msg_rate_limited
                data-msg-rate-limited-retry=texts.msg_rate_limited_retry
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
#[cfg(feature = "ssr")]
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

/// Header with the brand link and the language switch for the page language.
#[cfg(feature = "ssr")]
fn language_header(lang: &str, texts: &Texts) -> AnyView {
    // A `class` attribute of a non-inert element is serialized after the
    // other attributes. The header nav and the two hint paragraphs are pinned
    // by the integration tests to the template order, so they are nested
    // literal elements per language: Leptos serializes those source-order.
    match lang {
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
    }
}

/// Count field with a translated range hint.
#[cfg(feature = "ssr")]
fn count_field(lang: &str, texts: &Texts) -> AnyView {
    match lang {
        "en" => view! {
            <div class="field">
                <label for="count">{texts.count_label}</label>
                <p class="hint" id="count-hint">"1 to 50"</p>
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
                <label for="count">{texts.count_label}</label>
                <p class="hint" id="count-hint">"1 a 50"</p>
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
    }
}

/// TTL field with a translated range hint.
#[cfg(feature = "ssr")]
fn ttl_field(lang: &str, texts: &Texts, default_ttl: i64, max_ttl: i64) -> AnyView {
    match lang {
        "en" => view! {
            <div class="field">
                <label for="ttl_days">{texts.ttl_label}</label>
                <p class="hint" id="ttl-hint">"1 to 7 days"</p>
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
                <p class="hint" id="ttl-hint">"1 a 7 dias"</p>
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
    }
}

/// The five `RoboHash` set tiles.
#[cfg(feature = "ssr")]
fn set_picker(texts: &Texts) -> impl IntoView {
    view! {
        <fieldset class="pick">
            <legend id="setLegend">{texts.set_label}</legend>
            <div class="tiles" id="setPreview" role="radiogroup" aria-labelledby="setLegend">
                <button
                    type="button"
                    class="tile"
                    data-set="set1"
                    role="radio"
                    aria-checked="true"
                    tabindex="0"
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
                    role="radio"
                    aria-checked="false"
                    tabindex="-1"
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
                    role="radio"
                    aria-checked="false"
                    tabindex="-1"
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
                    role="radio"
                    aria-checked="false"
                    tabindex="-1"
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
                    role="radio"
                    aria-checked="false"
                    tabindex="-1"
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
    }
}

/// The background tiles, with the legend from the page copy.
#[cfg(feature = "ssr")]
fn background_picker(texts: &Texts) -> impl IntoView {
    view! {
        <fieldset class="pick">
            <legend id="backgroundLegend">{texts.background_label}</legend>
            <div class="tiles" id="bgPreview" role="radiogroup" aria-labelledby="backgroundLegend">
                <button
                    type="button"
                    class="tile"
                    data-background="bg1"
                    role="radio"
                    aria-checked="true"
                    tabindex="0"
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
                    role="radio"
                    aria-checked="false"
                    tabindex="-1"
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
                    role="radio"
                    aria-checked="false"
                    tabindex="-1"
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
    }
}

/// Seed, count, size and TTL inputs.
#[cfg(feature = "ssr")]
fn form_fields(texts: &Texts, count_field: AnyView, ttl_field: AnyView) -> impl IntoView {
    view! {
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
                <p class="hint">{texts.seed_note}</p>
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
                <p class="hint" aria-hidden="true"></p>
            </div>
            {ttl_field}
        </div>
    }
}

/// One gallery card.
#[cfg(feature = "ssr")]
fn avatar_card(avatar: AvatarView, texts: &Texts, lang: &str) -> impl IntoView {
    let AvatarView {
        id,
        seed,
        seed_short,
        size,
        set,
        background,
        expires_at,
    } = avatar;
    let line = format!(
        "{set} · {background} · {} {}",
        texts.expires_label,
        format_expiry(&expires_at, lang)
    );
    let download_label = format!("{} avatar {seed_short}", texts.download);
    let delete_label = format!("{} avatar {seed_short}", texts.delete);

    view! {
        <article class="card" data-id=id>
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
}

/// The live preview stage beside the form.
#[cfg(feature = "ssr")]
fn preview_stage(texts: &Texts) -> impl IntoView {
    view! {
        <div class="stage">
            <div class="stage-head">
                <span>{texts.preview_label}</span>
                <span class="output">
                    <span>{texts.output_label}</span>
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
    }
}

/// The saved-avatars section, with the empty state or the cards.
#[cfg(feature = "ssr")]
fn collection_section(
    texts: &Texts,
    no_avatars: bool,
    shown: usize,
    max_session_avatars: usize,
    gallery: AnyView,
) -> impl IntoView {
    let title = format!(
        "{} {} {} {}",
        texts.gallery_title, shown, texts.gallery_of, max_session_avatars
    );
    view! {
        <section class="collection" aria-labelledby="galleryTitle">
            <div class="collection-head">
                <h2 id="galleryTitle" tabindex="-1">{title}</h2>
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
    }
}

/// Page footer with the `RoboHash` attribution.
#[cfg(feature = "ssr")]
fn index_footer(texts: &Texts) -> impl IntoView {
    view! {
        <footer class="foot">
            <span>{texts.footer_note}</span>
            <a href="https://robohash.org/" target="_blank" rel="noreferrer">
                "robohash.org"
                <span class="sr">" "{texts.new_tab}</span>
            </a>
        </footer>
    }
}

/// The body content of the SSR document for `GET /`.
#[cfg(feature = "ssr")]
fn index_body(
    lang: &str,
    texts: &Texts,
    default_ttl: i64,
    max_ttl: i64,
    max_session_avatars: usize,
    avatars: &[AvatarView],
) -> impl IntoView {
    let no_avatars = avatars.is_empty();
    let header = language_header(lang, texts);
    let count_field = count_field(lang, texts);
    let ttl_field = ttl_field(lang, texts, default_ttl, max_ttl);
    let fields = form_fields(texts, count_field, ttl_field);
    let stage = preview_stage(texts);
    let footer = index_footer(texts);
    let cards = avatars
        .iter()
        .cloned()
        .map(|avatar| avatar_card(avatar, texts, lang));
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
    let collection = collection_section(
        texts,
        no_avatars,
        avatars.len(),
        max_session_avatars,
        gallery,
    );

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
                    {set_picker(texts)}
                    {background_picker(texts)}
                    {fields}
                    <input type="hidden" id="set" name="set" value="set1"/>
                    <input type="hidden" id="background" name="background" value="bg1"/>
                    <div class="submit">
                        <button type="submit" id="generateBtn" class="primary">
                            {texts.generate_btn_one}
                        </button>
                    </div>
                </form>
                {stage}
            </section>
            <p id="status" class="status" role="status" aria-live="polite"></p>
            {collection}
        </main>
        {footer}
    }
}

/// The two language buttons, hydrated in place inside the server-rendered nav.
#[component]
#[allow(clippy::must_use_candidate)]
pub fn LangSwitch(lang: Lang) -> impl IntoView {
    let english = lang == Lang::En;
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

/// Formats one RFC3339 expiry as a short date and time in the page language.
#[cfg(feature = "ssr")]
fn format_expiry(value: &str, lang: &str) -> String {
    let Some((date, time)) = value.split_once('T') else {
        return value.to_string();
    };
    let date_parts: Vec<&str> = date.split('-').collect();
    let time_parts: Vec<&str> = time.trim_end_matches('Z').split(':').collect();
    if date_parts.len() != 3
        || date_parts.iter().any(|part| part.is_empty())
        || time_parts.len() < 2
    {
        return value.to_string();
    }
    let (year, month, day) = (date_parts[0], date_parts[1], date_parts[2]);
    let (hour, minute) = (time_parts[0], time_parts[1]);
    let date = if lang == "en" {
        format!("{month}/{day}/{year}")
    } else {
        format!("{day}/{month}/{year}")
    };
    format!("{date} {hour}:{minute}")
}

/// Renders the complete document for `GET /`.
#[cfg(feature = "ssr")]
#[must_use]
pub fn index_html(props: IndexProps) -> String {
    let IndexProps {
        lang,
        texts,
        default_ttl,
        max_ttl,
        max_session_avatars,
        avatars,
    } = props;
    let body = index_body(
        &lang,
        &texts,
        default_ttl,
        max_ttl,
        max_session_avatars,
        &avatars,
    );
    let body_html = view! { {body} }.to_html_branching();
    let page = view! {
        <IndexPage
            lang=lang
            texts=texts
            default_ttl=default_ttl
            max_ttl=max_ttl
            max_session_avatars=max_session_avatars
            avatars=avatars
            body_html=body_html
        />
    };
    format!("<!DOCTYPE html>{}", page.to_html())
}

#[cfg(all(test, feature = "ssr"))]
mod tests {
    use super::{Lang, LangSwitch};

    fn rendered(lang: &str) -> String {
        use leptos::prelude::RenderHtml;
        let lang = Lang::parse(lang);
        leptos::prelude::view! { <LangSwitch lang/> }.to_html()
    }

    #[test]
    fn expiry_formatting_is_short_and_localised() {
        assert_eq!(
            super::format_expiry("2026-12-17T15:09:00Z", "pt-br"),
            "17/12/2026 15:09"
        );
        assert_eq!(
            super::format_expiry("2026-12-17T15:09:00Z", "en"),
            "12/17/2026 15:09"
        );
        assert_eq!(super::format_expiry("not-a-date", "pt-br"), "not-a-date");
        assert_eq!(super::format_expiry("2026-12-17", "pt-br"), "2026-12-17");
        assert_eq!(
            super::format_expiry("2026-12-17T15", "pt-br"),
            "2026-12-17T15"
        );
    }

    #[test]
    fn lang_switch_renders_pt_with_the_pressed_button() {
        let pt = rendered("pt-br");
        assert!(pt.contains("data-lang=\"pt-br\""), "{pt}");
        assert!(pt.contains("aria-label=\"Português (PT)\""), "{pt}");
        assert!(pt.contains("aria-pressed=\"true\""), "{pt}");
        assert!(pt.contains("class=\"on\""), "{pt}");
        assert!(pt.contains("data-lang=\"en\""), "{pt}");
        assert!(pt.contains("aria-label=\"English (EN)\""), "{pt}");
        assert!(pt.contains(">PT</button>"), "{pt}");
    }

    #[test]
    fn lang_switch_renders_en_with_the_pressed_button() {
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
