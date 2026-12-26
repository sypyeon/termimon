//! Settings shared by everything that uses the network.

use std::time::Duration;

use ureq::tls::{RootCerts, TlsConfig};

pub fn agent() -> ureq::Agent {
    // The system's certificates, so company networks work too.
    let tls = TlsConfig::builder()
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .tls_config(tls)
        .build()
        .into()
}
