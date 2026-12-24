//! Single source of the page copy, shared by the SSR page and the app's
//! handlers. The strings are part of the HTTP contract: tests compare them.

/// The page language, chosen by the `lang` cookie.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Lang {
    PtBr,
    En,
}

impl Lang {
    #[must_use]
    pub const fn parse(value: &str) -> Self {
        if value.eq_ignore_ascii_case("en") {
            Self::En
        } else {
            Self::PtBr
        }
    }

    /// HTML `lang` attribute value, also used as the language cookie identity.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::PtBr => "pt-br",
        }
    }

    #[must_use]
    pub fn texts(self) -> Texts {
        match self {
            Self::En => EN,
            Self::PtBr => PT_BR,
        }
    }
}

/// Every string rendered by the index page. Copy, because each field is a
/// compile-time string.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Texts {
    pub app_title: &'static str,
    pub page_title: &'static str,
    pub title: &'static str,
    pub lede: &'static str,
    pub count_label: &'static str,
    pub seed_label: &'static str,
    pub seed_placeholder: &'static str,
    pub seed_note: &'static str,
    pub set_label: &'static str,
    pub background_label: &'static str,
    pub preview_label: &'static str,
    pub output_label: &'static str,
    pub preview_unavailable: &'static str,
    pub skip_to_content: &'static str,
    pub gallery_title: &'static str,
    pub gallery_of: &'static str,
    pub empty_title: &'static str,
    pub empty_hint: &'static str,
    pub footer_note: &'static str,
    pub bg_none: &'static str,
    pub size_label: &'static str,
    pub ttl_label: &'static str,
    pub ttl_hint: &'static str,
    pub expires_label: &'static str,
    pub generate_btn: &'static str,
    pub generate_btn_one: &'static str,
    pub generate_btn_busy: &'static str,
    pub download_all_btn: &'static str,
    pub clear_all_btn: &'static str,
    pub lang_nav_label: &'static str,
    pub count_hint: &'static str,
    pub new_tab: &'static str,
    pub avatar_alt: &'static str,
    pub download: &'static str,
    pub delete: &'static str,
    pub confirm_delete: &'static str,
    pub confirm_clear: &'static str,
    pub msg_generating: &'static str,
    pub msg_generated: &'static str,
    pub msg_deleted: &'static str,
    pub msg_cleared: &'static str,
    pub msg_error: &'static str,
    pub msg_invalid: &'static str,
    pub msg_ttl_invalid: &'static str,
    pub msg_archive_empty: &'static str,
    pub msg_rate_limited: &'static str,
    pub msg_rate_limited_retry: &'static str,
    pub msg_archive_ready: &'static str,
    pub msg_archive_over_cap: &'static str,
}

pub static EN: Texts = Texts {
    app_title: "RoboHash",
    page_title: "RoboHash Avatars",
    title: "Avatar generator",
    lede: "Seeded robot avatars from a local RoboHash library. Pick a set, a background and a size.",
    count_label: "How many",
    seed_label: "Seed",
    seed_placeholder: "e.g. orbital-3",
    seed_note: "A blank seed creates a random avatar.",
    set_label: "Set",
    background_label: "Background",
    preview_label: "Preview",
    output_label: "Output",
    preview_unavailable: "Preview unavailable",
    skip_to_content: "Skip to content",
    gallery_title: "Saved avatars",
    gallery_of: "of",
    empty_title: "Nothing saved yet",
    empty_hint: "Generate a batch to see the files here.",
    footer_note: "Artwork from RoboHash, rendered on this server.",
    bg_none: "None",
    size_label: "Size (px)",
    ttl_label: "Keep for",
    ttl_hint: "1 to 7 days",
    expires_label: "expires",
    generate_btn: "Generate avatars",
    generate_btn_one: "Generate",
    generate_btn_busy: "Generating…",
    download_all_btn: "Download ZIP",
    clear_all_btn: "Clear all",
    lang_nav_label: "Language",
    count_hint: "1 to 50",
    new_tab: "(opens in a new tab)",
    avatar_alt: "Avatar",
    download: "Download",
    delete: "Delete",
    confirm_delete: "Delete avatar {seed}?",
    confirm_clear: "Clear all avatars in this session? This cannot be undone.",
    msg_generating: "Generating avatars...",
    msg_generated: "Avatars generated.",
    msg_deleted: "Avatar deleted.",
    msg_cleared: "Session cleared.",
    msg_error: "Something went wrong. Please try again.",
    msg_invalid: "Enter a count between 1 and 50.",
    msg_ttl_invalid: "Enter days between 1 and 7.",
    msg_archive_empty: "There are no avatars to download.",
    msg_rate_limited: "Too many requests. Try again in a minute.",
    msg_rate_limited_retry: "Too many requests. Try again in {seconds} s.",
    msg_archive_ready: "ZIP downloaded.",
    msg_archive_over_cap: "A ZIP holds up to {cap} avatars on the Free plan. Delete a few or download them one by one.",
};

pub static PT_BR: Texts = Texts {
    app_title: "RoboHash",
    page_title: "Avatares RoboHash",
    title: "Gerador de avatares",
    lede: "Avatares de robô gerados por seed nesta máquina. Escolha conjunto, fundo e tamanho.",
    count_label: "Quantidade",
    seed_label: "Seed",
    seed_placeholder: "ex.: orbital-3",
    seed_note: "Seed vazia cria um avatar aleatório.",
    set_label: "Conjunto",
    background_label: "Fundo",
    preview_label: "Prévia",
    output_label: "Saída",
    preview_unavailable: "Prévia indisponível",
    skip_to_content: "Pular para o conteúdo",
    gallery_title: "Avatares salvos",
    gallery_of: "de",
    empty_title: "Nada salvo ainda",
    empty_hint: "Gere um lote para ver os arquivos aqui.",
    footer_note: "Arte do RoboHash, renderizada neste servidor.",
    bg_none: "Nenhum",
    size_label: "Tamanho (px)",
    ttl_label: "Guardar por",
    ttl_hint: "1 a 7 dias",
    expires_label: "expira em",
    generate_btn: "Gerar avatares",
    generate_btn_one: "Gerar",
    generate_btn_busy: "Gerando…",
    download_all_btn: "Baixar ZIP",
    clear_all_btn: "Limpar tudo",
    lang_nav_label: "Idioma",
    count_hint: "1 a 50",
    new_tab: "(abre em nova aba)",
    avatar_alt: "Avatar",
    download: "Baixar",
    delete: "Excluir",
    confirm_delete: "Excluir o avatar {seed}?",
    confirm_clear: "Limpar todos os avatares desta sessão? Isso não pode ser desfeito.",
    msg_generating: "Gerando avatares...",
    msg_generated: "Avatares gerados.",
    msg_deleted: "Avatar excluído.",
    msg_cleared: "Sessão limpa.",
    msg_error: "Algo deu errado. Tente novamente.",
    msg_invalid: "Informe uma quantidade entre 1 e 50.",
    msg_ttl_invalid: "Informe dias entre 1 e 7.",
    msg_archive_empty: "Não há avatares para baixar.",
    msg_rate_limited: "Muitos pedidos. Tente de novo em um minuto.",
    msg_rate_limited_retry: "Muitos pedidos. Tente de novo em {seconds} s.",
    msg_archive_ready: "ZIP baixado.",
    msg_archive_over_cap: "O ZIP comporta até {cap} avatares no plano Free. Exclua alguns ou baixe um por um.",
};
