use std::path::PathBuf;

use lab_common::crypto::random_token;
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
    pub group: String,
    /// Sunucudan alınan son yapılandırma (sunucuya ulaşılamazsa kullanılır)
    pub bundle: Option<ClientBundle>,
    pub shown_notifications: Vec<u64>,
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
