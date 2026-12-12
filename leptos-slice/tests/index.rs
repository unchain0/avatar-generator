//! The index component is the SSR contract for `GET /`: the document is
//! complete and the gallery covers both the card and the empty state.

use avatar_leptos::{index_html, AvatarView, IndexProps, Lang};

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
        avatars,
    }
}

#[test]
fn index_renders_the_pt_and_en_documents_with_gallery_and_empty_state() {
    assert_eq!(Lang::parse("en"), Lang::En);
    assert_eq!(Lang::parse("pt-br"), Lang::PtBr);

    let pt = index_html(props(Lang::PtBr, Vec::new()));
    assert!(pt.starts_with("<!DOCTYPE html>"), "{pt}");
    assert!(pt.contains("<html lang=\"pt-br\">"), "{pt}");
    assert!(pt.contains("<title>Avatares RoboHash</title>"), "{pt}");
    assert!(pt.contains("Nada salvo ainda"), "{pt}");
    assert!(
        pt.contains("disabled"),
        "an empty gallery disables the actions"
    );
    assert!(pt.contains("name=\"avatar-props\""), "{pt}");
    assert!(pt.contains("src=\"/static/app.js\" defer"), "{pt}");
    assert!(
        pt.contains("type=\"module\" src=\"/static/hydrate.js\""),
        "{pt}"
    );

    let en = index_html(props(Lang::En, vec![avatar()]));
    assert!(en.contains("<html lang=\"en\">"), "{en}");
    assert!(en.contains("RoboHash Avatar Generator"), "{en}");
    assert!(en.contains("Generate avatars"), "{en}");
    assert!(
        en.contains("data-id=\"0190f6f4-0000-7000-8000-000000000001\""),
        "{en}"
    );
    assert!(
        en.contains(
            "<img src=\"/avatar/0190f6f4-0000-7000-8000-000000000001\" alt=\"\" loading=\"lazy\""
        ),
        "{en}"
    );
    assert!(en.contains(" · expires 2026-01-02T03:04:05Z UTC"), "{en}");
    assert!(
        en.contains("aria-label=\"Download avatar seed-that-is-lon\""),
        "{en}"
    );
    assert!(!en.contains("Nada salvo ainda"), "{en}");
}
