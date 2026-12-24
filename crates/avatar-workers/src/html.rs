//! The index document, rendered with the same markup as the Leptos SSR page
//! in `crates/avatar-leptos/`. `app.js` drives the page, so every id and `data-*`
//! attribute there is part of the contract.

use crate::contract::{
    AvatarOptions, AvatarRecord, AvatarView, Background, FREE_MAX_BATCH, MAX_SESSION_AVATARS,
    MAX_TTL_DAYS, RoboSet, VALID_SIZES,
};
use crate::texts::{EN, PT_BR, Texts};
use serde::Serialize;
use std::fmt::Write as _;

#[derive(Serialize)]
struct PageProps<'a> {
    lang: &'a str,
    default_ttl: i64,
    max_ttl: i64,
    avatars: &'a [AvatarView],
}

pub struct PageModel {
    pub lang: String,
    pub texts: Texts,
    pub default_ttl: i64,
    pub max_ttl: i64,
    pub avatars: Vec<AvatarView>,
}

impl PageModel {
    pub fn for_records(lang: &str, default_ttl: i64, records: &[AvatarRecord]) -> Self {
        Self {
            lang: lang.to_string(),
            texts: if lang == "en" { EN } else { PT_BR },
            default_ttl,
            max_ttl: MAX_TTL_DAYS,
            avatars: records.iter().map(AvatarRecord::view).collect(),
        }
    }
}

#[must_use]
pub fn render_page(model: &PageModel) -> String {
    let texts = model.texts;
    let lang = model.lang.as_str();
    let props = serde_json::to_string(&PageProps {
        lang,
        default_ttl: model.default_ttl,
        max_ttl: model.max_ttl,
        avatars: &model.avatars,
    })
    .unwrap_or_else(|_| "{}".to_string());

    let mut html = String::with_capacity(24 * 1024);
    html.push_str("<!DOCTYPE html><html lang=\"");
    html.push_str(&escape_attr(lang));
    html.push_str("\"><head><meta charset=\"utf-8\"/>");
    html.push_str("<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\"/>");
    push_tag_text(&mut html, "title", texts.page_title);
    html.push_str("<link rel=\"icon\" href=\"/static/favicon.ico\" sizes=\"32x32\"/>");
    html.push_str("<link rel=\"icon\" href=\"/static/favicon.svg\" type=\"image/svg+xml\"/>");
    html.push_str("<link rel=\"apple-touch-icon\" href=\"/static/favicon-180.png\"/>");
    html.push_str("<meta name=\"theme-color\" content=\"#f6f6f4\"/>");
    html.push_str("<link rel=\"stylesheet\" href=\"/static/style.css\"/>");
    html.push_str("<meta name=\"avatar-props\" content=\"");
    html.push_str(&escape_attr(&props));
    html.push_str("\"/>");
    html.push_str("<script src=\"/static/app.js\" defer></script></head><body");

    for (name, value) in [
        ("data-confirm-delete", texts.confirm_delete),
        ("data-confirm-clear", texts.confirm_clear),
        ("data-generate-one", texts.generate_btn_one),
        ("data-generate-many", texts.generate_btn),
        ("data-generate-busy", texts.generate_btn_busy),
        ("data-msg-generating", texts.msg_generating),
        ("data-msg-generated", texts.msg_generated),
        ("data-msg-deleted", texts.msg_deleted),
        ("data-msg-cleared", texts.msg_cleared),
        ("data-msg-error", texts.msg_error),
        ("data-msg-invalid", texts.msg_invalid),
        ("data-msg-ttl-invalid", texts.msg_ttl_invalid),
        ("data-msg-archive-empty", texts.msg_archive_empty),
        ("data-msg-rate-limited", texts.msg_rate_limited),
        ("data-msg-rate-limited-retry", texts.msg_rate_limited_retry),
        ("data-msg-archive-ready", texts.msg_archive_ready),
        ("data-msg-archive-over-cap", texts.msg_archive_over_cap),
        ("data-msg-preview-unavailable", texts.preview_unavailable),
    ] {
        html.push(' ');
        html.push_str(name);
        html.push_str("=\"");
        html.push_str(&escape_attr(value));
        html.push('"');
    }
    html.push('>');

    html.push_str("<a class=\"skip\" href=\"#main\">");
    html.push_str(&escape_text(texts.skip_to_content));
    html.push_str("</a>");

    push_header(&mut html, lang, &texts);
    html.push_str("<main id=\"main\" class=\"shell\">");
    html.push_str("<div class=\"head\">");
    push_tag_text(&mut html, "h1", texts.title);
    push_tag_text(&mut html, "p", texts.lede);
    html.push_str("</div>");

    push_workspace(&mut html, &texts, model.default_ttl, model.max_ttl);
    html.push_str("<p id=\"status\" class=\"status\" role=\"status\" aria-live=\"polite\"></p>");
    push_collection(&mut html, &texts, &model.avatars, lang);
    html.push_str("</main>");

    html.push_str("<footer class=\"foot\"><span>");
    html.push_str(&escape_text(texts.footer_note));
    html.push_str("</span><a href=\"https://robohash.org/\" target=\"_blank\" rel=\"noreferrer\">robohash.org<span class=\"sr\"> ");
    html.push_str(&escape_text(texts.new_tab));
    html.push_str("</span></a></footer></body></html>");
    html
}

fn push_header(html: &mut String, lang: &str, texts: &Texts) {
    html.push_str("<header class=\"bar\"><a class=\"brand\" href=\"/\">");
    html.push_str("<img src=\"/static/favicon.svg\" alt=\"\" width=\"28\" height=\"28\"/><span>");
    html.push_str(&escape_text(texts.app_title));
    html.push_str("</span></a><nav class=\"lang\" aria-label=\"");
    html.push_str(&escape_attr(texts.lang_nav_label));
    html.push_str("\"><span data-lang-switch=\"\" style=\"display: contents\">");

    let english = lang == "en";
    push_lang_button(html, "pt-br", "Português (PT)", "PT", !english);
    push_lang_button(html, "en", "English (EN)", "EN", english);

    html.push_str("</span></nav></header>");
}

fn push_lang_button(html: &mut String, code: &str, label: &str, text: &str, pressed: bool) {
    html.push_str("<button type=\"button\" data-lang=\"");
    html.push_str(code);
    html.push_str("\" aria-label=\"");
    html.push_str(label);
    html.push_str("\" aria-pressed=\"");
    html.push_str(if pressed { "true" } else { "false" });
    html.push_str("\" class=\"");
    html.push_str(if pressed { "on" } else { "" });
    html.push_str("\">");
    html.push_str(text);
    html.push_str("</button>");
}

fn push_workspace(html: &mut String, texts: &Texts, default_ttl: i64, max_ttl: i64) {
    html.push_str("<section class=\"workspace\" aria-label=\"");
    html.push_str(&escape_attr(texts.preview_label));
    html.push_str("\"><form id=\"generateForm\" class=\"panel\">");
    push_pickers(html, texts);
    push_fields(html, texts, default_ttl, max_ttl);
    html.push_str("<input type=\"hidden\" id=\"set\" name=\"set\" value=\"set1\"/>");
    html.push_str("<input type=\"hidden\" id=\"background\" name=\"background\" value=\"bg1\"/>");
    html.push_str(
        "<div class=\"submit\"><button type=\"submit\" id=\"generateBtn\" class=\"primary\">",
    );
    html.push_str(&escape_text(texts.generate_btn_one));
    html.push_str("</button></div></form>");
    push_stage(html, texts);
    html.push_str("</section>");
}

fn push_pickers(html: &mut String, texts: &Texts) {
    html.push_str("<fieldset class=\"pick\"><legend id=\"setLegend\">");
    html.push_str(&escape_text(texts.set_label));
    html.push_str("</legend><div class=\"tiles\" id=\"setPreview\" role=\"radiogroup\" aria-labelledby=\"setLegend\">");
    for set in [
        (RoboSet::Set1, "Set 1"),
        (RoboSet::Set2, "Set 2"),
        (RoboSet::Set3, "Set 3"),
        (RoboSet::Set4, "Set 4"),
        (RoboSet::Set5, "Set 5"),
    ] {
        let pressed = set.0 == RoboSet::Set1;
        push_tile(
            html,
            "set",
            set.0.as_str(),
            set.1,
            &format!("/preview?set={}&background=bg1&size=168", set.0.as_str()),
            pressed,
        );
    }
    html.push_str("</div></fieldset><fieldset class=\"pick\"><legend id=\"backgroundLegend\">");
    html.push_str(&escape_text(texts.background_label));
    html.push_str("</legend><div class=\"tiles\" id=\"bgPreview\" role=\"radiogroup\" aria-labelledby=\"backgroundLegend\">");
    for (background, label) in [
        (Background::Bg1, "BG 1"),
        (Background::Bg2, "BG 2"),
        (Background::None, texts.bg_none),
    ] {
        push_tile(
            html,
            "background",
            background.as_str(),
            label,
            &format!(
                "/preview?set=set1&background={}&size=168",
                background.as_str()
            ),
            background == Background::Bg1,
        );
    }
    html.push_str("</div></fieldset>");
}

fn push_fields(html: &mut String, texts: &Texts, default_ttl: i64, max_ttl: i64) {
    html.push_str("<div class=\"fields\">");
    html.push_str("<div class=\"field\"><label for=\"seed\">");
    html.push_str(&escape_text(texts.seed_label));
    html.push_str(
        "</label><input type=\"text\" id=\"seed\" name=\"seed\" maxlength=\"128\" placeholder=\"",
    );
    html.push_str(&escape_attr(texts.seed_placeholder));
    html.push_str("\" autocomplete=\"off\"/><p class=\"hint\">");
    html.push_str(&escape_text(texts.seed_note));
    html.push_str("</p></div>");

    html.push_str("<div class=\"field\"><label for=\"count\">");
    html.push_str(&escape_text(texts.count_label));
    html.push_str("</label><p class=\"hint\" id=\"count-hint\">");
    html.push_str(&escape_text(texts.count_hint));
    html.push_str("</p><input type=\"number\" id=\"count\" name=\"count\" min=\"1\" max=\"");
    html.push_str(&FREE_MAX_BATCH.to_string());
    html.push_str("\" value=\"1\" required aria-describedby=\"count-hint\"/></div>");

    html.push_str("<div class=\"field\"><label for=\"size\">");
    html.push_str(&escape_text(texts.size_label));
    html.push_str("</label><select id=\"size\" name=\"size\">");
    for size in VALID_SIZES {
        let _ = write!(html, "<option value=\"{size}\">{size} × {size}</option>");
    }
    html.push_str("</select><p class=\"hint\" aria-hidden=\"true\"></p></div>");

    html.push_str("<div class=\"field\"><label for=\"ttl_days\">");
    html.push_str(&escape_text(texts.ttl_label));
    html.push_str("</label><p class=\"hint\" id=\"ttl-hint\">");
    html.push_str(&escape_text(texts.ttl_hint));
    html.push_str("</p><input type=\"number\" id=\"ttl_days\" name=\"ttl_days\" min=\"1\" max=\"");
    html.push_str(&max_ttl.to_string());
    html.push_str("\" value=\"");
    html.push_str(&default_ttl.to_string());
    html.push_str("\" aria-describedby=\"ttl-hint\"/></div></div>");
}

fn push_stage(html: &mut String, texts: &Texts) {
    html.push_str("<div class=\"stage\"><div class=\"stage-head\"><span>");
    html.push_str(&escape_text(texts.preview_label));
    html.push_str("</span><span class=\"output\"><span>");
    html.push_str(&escape_text(texts.output_label));
    html.push_str("</span><span id=\"previewSize\">50 × 50 px</span></span></div>");
    html.push_str("<div class=\"stage-art\" id=\"stageArt\" aria-busy=\"true\">");
    html.push_str(
        "<img id=\"currentPreview\" src=\"/preview?set=set1&background=bg1&size=848\" alt=\"",
    );
    html.push_str(&escape_attr(texts.avatar_alt));
    html.push_str(
        "\" width=\"848\" height=\"848\" sizes=\"(min-width: 861px) 424px, 100vw\" fetchpriority=\"high\"/>",
    );
    html.push_str("<div class=\"fallback\"><img src=\"/static/favicon.svg\" alt=\"\" width=\"40\" height=\"40\"/><span>");
    html.push_str(&escape_text(texts.preview_unavailable));
    html.push_str("</span></div></div></div>");
}

fn push_tile(
    html: &mut String,
    kind: &str,
    value: &str,
    label: &str,
    preview: &str,
    checked: bool,
) {
    html.push_str("<button type=\"button\" class=\"tile\" role=\"radio\" aria-checked=\"");
    html.push_str(if checked { "true" } else { "false" });
    html.push_str("\" tabindex=\"");
    html.push_str(if checked { "0" } else { "-1" });
    html.push_str("\" data-");
    html.push_str(kind);
    html.push_str("=\"");
    html.push_str(value);
    html.push_str("\" aria-label=\"");
    html.push_str(label);
    html.push_str("\"><img src=\"");
    html.push_str(preview);
    html.push_str("\" alt=\"\" width=\"56\" height=\"56\"");
    if checked && kind == "set" {
        html.push_str(" fetchpriority=\"high\"");
    }
    html.push_str("/><span>");
    html.push_str(&escape_text(label));
    html.push_str("</span><svg class=\"tick\" aria-hidden=\"true\" width=\"14\" height=\"14\" viewBox=\"0 0 16 16\"><path d=\"M3 8.5l3.2 3.2L13 5\" fill=\"none\" stroke=\"currentColor\" stroke-width=\"2\" stroke-linecap=\"round\" stroke-linejoin=\"round\"/></svg></button>");
}

fn push_collection(html: &mut String, texts: &Texts, avatars: &[AvatarView], lang: &str) {
    let empty = avatars.is_empty();
    let title = format!(
        "{} {} {} {}",
        texts.gallery_title,
        avatars.len(),
        texts.gallery_of,
        MAX_SESSION_AVATARS
    );
    html.push_str("<section class=\"collection\" aria-labelledby=\"galleryTitle\"><div class=\"collection-head\"><h2 id=\"galleryTitle\" tabindex=\"-1\">");
    html.push_str(&escape_text(&title));
    html.push_str(
        "</h2><div class=\"act\"><button type=\"button\" id=\"downloadAllBtn\" class=\"ghost\"",
    );
    if empty {
        html.push_str(" disabled");
    }
    html.push('>');
    html.push_str(&escape_text(texts.download_all_btn));
    html.push_str("</button><button type=\"button\" id=\"clearAllBtn\" class=\"quiet\"");
    if empty {
        html.push_str(" disabled");
    }
    html.push('>');
    html.push_str(&escape_text(texts.clear_all_btn));
    html.push_str("</button></div></div><div id=\"gallery\" class=\"grid\">");

    if empty {
        html.push_str("<div class=\"empty\">");
        push_tag_text(html, "h3", texts.empty_title);
        push_tag_text(html, "p", texts.empty_hint);
        html.push_str("</div>");
    } else {
        for avatar in avatars {
            push_card(html, texts, avatar, lang);
        }
    }
    html.push_str("</div></section>");
}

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

fn push_card(html: &mut String, texts: &Texts, avatar: &AvatarView, lang: &str) {
    let line = format!(
        "{} · {} · {} {}",
        avatar.set,
        avatar.background,
        texts.expires_label,
        format_expiry(&avatar.expires_at, lang)
    );
    let download_label = format!("{} avatar {}", texts.download, avatar.seed_short);
    let delete_label = format!("{} avatar {}", texts.delete, avatar.seed_short);

    html.push_str("<article class=\"card\" data-id=\"");
    html.push_str(&escape_attr(&avatar.id));
    html.push_str("\"><img src=\"/avatar/");
    html.push_str(&escape_attr(&avatar.id));
    html.push_str("\" alt=\"\" loading=\"lazy\" width=\"");
    html.push_str(&avatar.size.to_string());
    html.push_str("\" height=\"");
    html.push_str(&avatar.size.to_string());
    html.push_str("\"/><p class=\"line\">");
    html.push_str(&escape_text(&line));
    html.push_str("</p><p class=\"seed\" title=\"");
    html.push_str(&escape_attr(&avatar.seed));
    html.push_str("\">");
    html.push_str(&escape_text(&avatar.seed_short));
    html.push_str("</p><div class=\"card-act\"><a class=\"download\" href=\"/download/");
    html.push_str(&escape_attr(&avatar.id));
    html.push_str("\" download aria-label=\"");
    html.push_str(&escape_attr(&download_label));
    html.push_str("\">");
    html.push_str(&escape_text(texts.download));
    html.push_str("</a><button type=\"button\" class=\"remove\" data-delete=\"");
    html.push_str(&escape_attr(&avatar.id));
    html.push_str("\" data-seed=\"");
    html.push_str(&escape_attr(&avatar.seed_short));
    html.push_str("\" aria-label=\"");
    html.push_str(&escape_attr(&delete_label));
    html.push_str("\">");
    html.push_str(&escape_text(texts.delete));
    html.push_str("</button></div></article>");
}

fn push_tag_text(html: &mut String, tag: &str, text: &str) {
    html.push('<');
    html.push_str(tag);
    html.push('>');
    html.push_str(&escape_text(text));
    html.push_str("</");
    html.push_str(tag);
    html.push('>');
}

#[must_use]
pub fn escape_text(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

#[must_use]
pub fn escape_attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

#[must_use]
pub const fn sample_options() -> AvatarOptions {
    AvatarOptions {
        set: RoboSet::Set1,
        background: Background::Bg1,
        size: 200,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::contract::{AvatarRecord, FREE_MAX_BATCH, FREE_MAX_SUBREQUESTS};

    fn records() -> Vec<AvatarRecord> {
        (0..3)
            .map(|index| {
                let mut record = AvatarRecord::new(
                    format!("0123456789abcdef-{index}"),
                    sample_options(),
                    "session".into(),
                    1,
                    100,
                );
                record.created_at =
                    chrono::Utc::now() - chrono::Duration::seconds(i64::from(index));
                record
            })
            .collect()
    }

    fn page(lang: &str, records: &[AvatarRecord]) -> String {
        render_page(&PageModel::for_records(lang, 1, records))
    }

    #[test]
    fn page_carries_every_hook_app_js_needs() {
        let html = page("pt-br", &records());
        for id in [
            "generateForm",
            "generateBtn",
            "downloadAllBtn",
            "clearAllBtn",
            "gallery",
            "status",
            "currentPreview",
            "stageArt",
            "previewSize",
            "setPreview",
            "bgPreview",
            "seed",
            "count",
            "size",
            "ttl_days",
            "set",
            "background",
        ] {
            assert!(html.contains(&format!("id=\"{id}\"")), "missing #{id}");
        }
        for attr in [
            "data-confirm-delete",
            "data-confirm-clear",
            "data-msg-generating",
            "data-msg-generated",
            "data-msg-deleted",
            "data-msg-cleared",
            "data-msg-error",
            "data-msg-invalid",
            "data-msg-ttl-invalid",
            "data-msg-archive-empty",
            "data-generate-one",
            "data-generate-many",
            "data-generate-busy",
            "data-msg-rate-limited",
            "data-msg-rate-limited-retry",
            "data-msg-archive-ready",
            "data-msg-archive-over-cap",
            "data-msg-preview-unavailable",
        ] {
            assert!(html.contains(attr), "missing {attr}");
        }
        assert!(html.contains("<script src=\"/static/app.js\" defer></script>"));
    }

    #[test]
    fn gallery_holds_the_cards_in_order_and_escapes_values() {
        let mut records = records();
        records[0].seed = "<script>alert(1)</script>".into();
        let html = page("pt-br", &records);
        assert_eq!(html.matches("class=\"card\"").count(), 3);
        let first = html.find("data-id=\"").unwrap();
        let second = html[first + 1..].find("data-id=\"").unwrap() + first + 1;
        assert!(first < second);
        assert!(html.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
        assert!(!html.contains("<script>alert(1)</script>"));
        assert_eq!(html.matches("<article class=\"card\"").count(), 3);
    }

    #[test]
    fn empty_gallery_renders_the_empty_state_and_disables_actions() {
        let html = page("pt-br", &[]);
        assert!(html.contains("class=\"empty\""));
        assert!(html.contains("id=\"downloadAllBtn\" class=\"ghost\" disabled"));
        assert!(html.contains("id=\"clearAllBtn\" class=\"quiet\" disabled"));
        assert!(!html.contains("<article class=\"card\""));
    }

    #[test]
    fn language_switch_and_copy_follow_the_cookie() {
        let pt = page("pt-br", &[]);
        let en = page("en", &[]);
        assert!(pt.contains("<html lang=\"pt-br\">"));
        assert!(en.contains("<html lang=\"en\">"));
        assert!(pt.contains(">Gerar</button>"));
        assert!(en.contains(">Generate</button>"));
        assert!(pt.contains("Avatares salvos 0 de 100"));
        assert!(en.contains("Saved avatars 0 of 100"));
        assert!(pt.contains("role=\"radiogroup\""));
        assert!(pt.contains("role=\"radio\""));
        assert!(pt.contains("aria-checked=\"true\" tabindex=\"0\""));
        assert!(pt.contains(
            "data-lang=\"pt-br\" aria-label=\"Português (PT)\" aria-pressed=\"true\" class=\"on\""
        ));
        assert!(en.contains(
            "data-lang=\"pt-br\" aria-label=\"Português (PT)\" aria-pressed=\"false\" class=\"\""
        ));
    }

    #[test]
    fn the_count_copy_matches_the_free_batch_cap() {
        assert_eq!(FREE_MAX_BATCH, FREE_MAX_SUBREQUESTS / 2);
        assert_eq!(EN.count_hint, format!("1 to {FREE_MAX_BATCH}"));
        assert_eq!(PT_BR.count_hint, format!("1 a {FREE_MAX_BATCH}"));
        assert!(EN.msg_invalid.contains(&FREE_MAX_BATCH.to_string()));
        assert!(PT_BR.msg_invalid.contains(&FREE_MAX_BATCH.to_string()));

        for (lang, hint, invalid) in [
            ("pt-br", format!("1 a {FREE_MAX_BATCH}"), PT_BR.msg_invalid),
            ("en", format!("1 to {FREE_MAX_BATCH}"), EN.msg_invalid),
        ] {
            let html = page(lang, &[]);
            assert!(
                html.contains(&format!("class=\"hint\" id=\"count-hint\">{hint}<")),
                "count hint must promise {hint} ({lang})"
            );
            assert!(
                html.contains(&format!("max=\"{FREE_MAX_BATCH}\"")),
                "count field must cap at {FREE_MAX_BATCH} ({lang})"
            );
            assert!(
                html.contains(invalid),
                "the invalid-count message must state the cap ({lang})"
            );
            assert!(!html.contains("1 a 50") && !html.contains("1 to 50"));
        }
    }

    #[test]
    fn expiry_formatting_is_short_and_localised() {
        assert_eq!(
            format_expiry("2026-12-17T15:09:00Z", "pt-br"),
            "17/12/2026 15:09"
        );
        assert_eq!(
            format_expiry("2026-12-17T15:09:00Z", "en"),
            "12/17/2026 15:09"
        );
        assert_eq!(format_expiry("not-a-date", "pt-br"), "not-a-date");
        assert_eq!(format_expiry("2026-12-17", "pt-br"), "2026-12-17");
        assert_eq!(format_expiry("2026-12-17T15", "pt-br"), "2026-12-17T15");
        let html = page("pt-br", &records());
        assert!(html.contains("expira em "));
        assert!(!html.contains(" UTC"));
    }

    #[test]
    fn props_are_embedded_without_the_copy() {
        let html = page("pt-br", &records());
        assert!(html.contains("<meta name=\"avatar-props\" content=\""));
        assert!(html.contains("&quot;default_ttl&quot;:1"));
        assert!(html.contains("&quot;avatars&quot;"));
    }
}
