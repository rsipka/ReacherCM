//! The rustls crypto provider every TLS user in the app shares.

/// rustls' *ring* provider, which the database drivers already build in.
///
/// rustls 0.23.48 marks `ring::default_provider` deprecated because *ring*
/// has no post-quantum key exchange. Moving to aws-lc-rs is a separate change
/// (native build tools on every platform), so the one allowance lives here.
#[allow(deprecated)]
pub fn ring_provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::ring::default_provider()
}
