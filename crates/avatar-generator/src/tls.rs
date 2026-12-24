//! Post-quantum TLS configuration for outbound HTTP and database connections.

use std::sync::Once;

static INSTALL: Once = Once::new();

/// Installs the process-wide rustls provider with hybrid post-quantum key
/// exchange (`X25519MLKEM768`) preferred.
pub fn install() {
    INSTALL.call_once(|| {
        let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::NamedGroup;

    #[test]
    fn prefers_x25519_mlkem768() {
        install();
        let provider = rustls::crypto::CryptoProvider::get_default().expect("provider installed");
        assert_eq!(provider.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
    }
}
