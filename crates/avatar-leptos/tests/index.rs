//! The index component is the SSR contract for `GET /`: the document is
//! complete and the gallery covers both the card and the empty state.

use avatar_leptos::{AvatarView, IndexProps, Lang, index_html};

fn avatar() -> AvatarView {
    AvatarView {
        id: "0190f6f4-0000-7000-8000-000000000001".to_string(),
        seed: "seed-that-is-longer-than-sixteen".to_string(),
        seed_short: "seed-that-is-lon".to_string(),
        set: "set2".to_string(),
        background: "bg1".to_string(),
        size: 200,
        expires_at: "2026-01-02T03:04:05Z".to_string(),
    }
}

fn props(lang: Lang, avatars: Vec<AvatarView>) -> IndexProps {
    IndexProps {
        lang: lang.code().to_string(),
        texts: lang.texts(),
        default_ttl: 1,
        max_ttl: 7,
        max_session_avatars: 100,
        avatars,
    }
}

fn assert_contains_all(html: &str, needles: &[&str]) {
    for needle in needles {
        assert!(html.contains(needle), "missing {needle:?} in {html}");
    }
}

#[test]
fn index_renders_the_pt_and_en_documents_with_gallery_and_empty_state() {
    assert_eq!(Lang::parse("en"), Lang::En);
    assert_eq!(Lang::parse("pt-br"), Lang::PtBr);

    let pt = index_html(props(Lang::PtBr, Vec::new()));
    assert!(pt.starts_with("<!DOCTYPE html>"), "{pt}");
    assert_contains_all(
        &pt,
        &[
            "<html lang=\"pt-br\">",
            "<title>Avatares RoboHash</title>",
            "Nada salvo ainda",
            "Avatares salvos 0 de 100",
            ">RoboHash</span></a>",
            "data-generate-one=\"Gerar\"",
            "data-generate-busy=\"Gerando…\"",
            "data-msg-rate-limited-retry=",
            "class=\"hint\" id=\"ttl-hint\"",
            "class=\"hint\" id=\"count-hint\"",
            ">Saída</span>",
            "role=\"radiogroup\"",
            "role=\"radio\"",
            "aria-checked=\"true\"",
            "disabled",
            "name=\"avatar-props\"",
            "src=\"/static/app.js\" defer",
            "type=\"module\" src=\"/static/hydrate.js\"",
        ],
    );

    let en = index_html(props(Lang::En, vec![avatar()]));
    assert_contains_all(
        &en,
        &[
            "<html lang=\"en\">",
            ">RoboHash</span></a>",
            "data-generate-one=\"Generate\"",
            "Saved avatars 1 of 100",
            "data-id=\"0190f6f4-0000-7000-8000-000000000001\"",
            "<img src=\"/avatar/0190f6f4-0000-7000-8000-000000000001\" alt=\"\" loading=\"lazy\"",
            " · expires 01/02/2026 03:04",
            ">Output</span>",
            "aria-label=\"Download avatar seed-that-is-lon\"",
        ],
    );
    assert!(!en.contains("Nada salvo ainda"), "{en}");

    let pt_cards = index_html(props(Lang::PtBr, vec![avatar()]));
    assert_contains_all(
        &pt_cards,
        &[" · expira em 02/01/2026 03:04", "Avatares salvos 1 de 100"],
    );
}
