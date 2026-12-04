//! Yönetim panelinin HTTPS bağlantıları (GitHub güncellemeleri, Google Drive).
//!
//! ureq varsayılan olarak yalnızca programa gömülü Mozilla kök sertifikalarına güvenir. Okul
//! ağlarında HTTPS trafiği çoğunlukla bir filtre, proxy ya da antivirüs tarafından denetlenir ve
//! bunlar kendi sertifikalarını işletim sistemine ekler. Gömülü listede bulunmayan bu sertifika
//! "UnknownIssuer" hatasına yol açar. Bu yüzden gömülü listeye ek olarak işletim sisteminin
//! sertifika deposundaki (Windows sertifika deposu, Linux'ta /etc/ssl/certs) köklere de güvenilir.

use std::sync::{Arc, OnceLock};

fn tls_config() -> Arc<rustls::ClientConfig> {
    static CONFIG: OnceLock<Arc<rustls::ClientConfig>> = OnceLock::new();
    CONFIG
        .get_or_init(|| {
            let mut roots = rustls::RootCertStore { roots: webpki_roots::TLS_SERVER_ROOTS.to_vec() };
            let native = rustls_native_certs::load_native_certs();
            let (added, _ignored) = roots.add_parsable_certificates(native.certs);
            if !native.errors.is_empty() {
                eprintln!("Sistem sertifikalarının bir kısmı okunamadı: {:?}", native.errors);
            }
            eprintln!("HTTPS: {} gömülü + {added} sistem kök sertifikası", webpki_roots::TLS_SERVER_ROOTS.len());
            let provider = Arc::new(rustls::crypto::ring::default_provider());
            let config = rustls::ClientConfig::builder_with_provider(provider)
                .with_safe_default_protocol_versions()
                .expect("TLS sürümleri")
                .with_root_certificates(roots)
                .with_no_client_auth();
            Arc::new(config)
        })
        .clone()
}

/// Sistem sertifikalarına da güvenen bir ureq bağlantı kurucusu.
pub fn builder() -> ureq::AgentBuilder {
    ureq::AgentBuilder::new().tls_config(tls_config())
}

/// Bağlantı hatasını, sertifika sorunlarında ne yapılacağını da anlatan bir metne çevirir.
pub fn transport_error(t: &ureq::Transport) -> String {
    let text = t.to_string();
    if text.contains("UnknownIssuer") || text.contains("certificate") {
        format!(
            "{text}\nAğınızdaki HTTPS denetimi (filtre, proxy ya da antivirüs) bilinmeyen bir sertifika kullanıyor. \
             Ağ yöneticisinden bu sertifikayı bilgisayara (Windows: Güvenilen Kök Sertifika Yetkilileri) \
             yüklemesini isteyin ya da bu adresi denetimden muaf tutturun."
        )
    } else {
        text
    }
}

/// Bir ureq hatasını kullanıcıya gösterilecek metne çevirir.
pub fn describe(e: &ureq::Error) -> String {
    match e {
        ureq::Error::Status(code, _) => format!("sunucu yanıtı {code}"),
        ureq::Error::Transport(t) => transport_error(t),
    }
}
