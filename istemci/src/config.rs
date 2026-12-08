use std::path::PathBuf;

use lab_common::crypto::random_token;
use lab_common::kurulum::load_kurulum;
use lab_common::models::{ClientBundle, Settings};
use lab_common::util::{data_dir, load_json, save_json};
use serde::{Deserialize, Serialize};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ClientConfig {
    /// Bu bilgisayarın kalıcı kimliği
    pub id: String,
    /// Sunucu adresi; boşsa ağda otomatik aranır
    pub server: String,
    /// Ağda en son bulunan yönetim paneli adresi (`server` boşken önce buna sorulur)
    pub last_server: String,
    pub group: String,
    /// Yönetim panelinden verilen ad (boş: sistemin bilgisayar adı kullanılır)
    pub name: String,
    /// Sunucudan alınan son yapılandırma (sunucuya ulaşılamazsa kullanılır)
    pub bundle: Option<ClientBundle>,
    pub shown_notifications: Vec<u64>,
    /// Telefondan gönderilip indirilmiş dosyaların kayıt kimlikleri (bir dosya bir kez indirilir)
    pub cloud_files: Vec<String>,
    /// Uzaktan güncelleme öncesindeki kilit durumu: yeni sürüm açılınca bir kez uygulanır.
    pub resume_locked: Option<bool>,
}

impl ClientConfig {
    pub fn path() -> PathBuf {
        data_dir().join("istemci.json")
    }

    pub fn load() -> Self {
        let mut c: ClientConfig = load_json(&Self::path()).unwrap_or_default();
        if c.id.is_empty() {
            c.id = random_token(8);
            c.save();
        }
        // Kurulum programının bıraktığı makine geneli ayarlar (yalnızca yönetici yazabilir).
        // Sunucu adresi kurulumda verildiyse her zaman o kullanılır; grup yalnızca boşsa
        // doldurulur, çünkü öğretmenin panelden atadığı grup kullanıcı yapılandırmasında saklanır.
        if let Some(k) = load_kurulum() {
            if !k.server.trim().is_empty() {
                c.server = k.server.trim().to_string();
            }
            if c.group.trim().is_empty() && !k.group.trim().is_empty() {
                c.group = k.group.trim().to_string();
            }
        }
        c
    }

    pub fn save(&self) {
        if let Err(e) = save_json(&Self::path(), self) {
            eprintln!("Yapılandırma kaydedilemedi: {e}");
        }
    }

    pub fn settings(&self) -> Settings {
        self.bundle.as_ref().map(|b| b.settings.clone()).unwrap_or_default()
    }
}
