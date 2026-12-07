//! Google Drive ortak paylaşım penceresi.

use eframe::egui::{self, Color32, RichText};
use lab_common::util::{data_dir, open_path};

use crate::drive::{self, DriveApi, DriveFolder, ALL_FOLDER_NAME, ROOT_FOLDER_NAME};
use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, section, status_line};

#[derive(Default)]
pub struct DriveWin {
    pub open: bool,
    client_id: String,
    client_secret: String,
    email: String,
    show_secret: bool,
    new_teacher: String,
    folder_link: String,
    folder_group: String,
    class_group: String,
    class_email: String,
    class_folder: String,
    msg: Option<(bool, String)>,
}

impl DriveWin {
    pub fn open_win(&mut self, sh: &SharedRef) {
        let s = lock(sh);
        let c = &s.data.drive;
        self.client_id = c.client_id.clone();
        self.client_secret = c.client_secret.clone();
        self.email = c.email.clone();
        self.msg = None;
        self.open = true;
    }

    pub fn show(&mut self, ctx: &egui::Context, sh: &SharedRef) {
        if !self.open {
            return;
        }
        let (cfg, status, groups) = {
            let s = lock(sh);
            (s.data.drive.clone(), s.drive_status.clone(), s.data.groups.clone())
        };
        if status.busy.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(400));
        }
        let mut open = self.open;
        dialog(ctx, "Google Drive Paylaşımı", &mut open, [720.0, 680.0]).show(ctx, |ui| {
            egui::ScrollArea::vertical().max_height(600.0).show(ui, |ui| {
                ui.weak(
                    "Öğretmenler Drive'daki sınıf klasörlerine dosya yükler; yönetim bilgisayarı bu dosyaları indirip \
                     öğrenci bilgisayarlarına gönderir. Öğrenci bilgisayarlarında dosyalar LabKilit\\Drive\\<klasör> \
                     altında eşitlenir. Google hesabına yalnızca bu bilgisayar bağlanır.",
                );
                ui.add_space(4.0);
                self.account_section(ui, sh, &cfg, &status);
                if cfg.connected() {
                    self.folders_section(ui, sh, &cfg, &groups);
                    self.teachers_section(ui, sh, &cfg);
                    self.sync_section(ui, sh, &cfg, &status);
                }
                self.class_section(ui, sh, &cfg, &groups);
            });
            ui.separator();
            if let Some(b) = &status.busy {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(b);
                });
            }
            status_line(ui, &status.result);
            status_line(ui, &self.msg);
        });
        self.open = open && self.open;
    }

    fn account_section(&mut self, ui: &mut egui::Ui, sh: &SharedRef, cfg: &drive::DriveConfig, status: &drive::DriveStatus) {
        section(ui, "1. Google hesabı", |ui| {
            if cfg.connected() {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("✔ Bağlı:").color(Color32::from_rgb(30, 130, 60)).strong());
                    ui.label(format!("{} {}", cfg.email, if cfg.account_name.is_empty() { String::new() } else { format!("({})", cfg.account_name) }));
                    if ui.button("Bağlantıyı kes").clicked() {
                        drive::disconnect(sh);
                        self.msg = Some((true, "Bağlantı kesildi. Öğrenci bilgisayarlarındaki Drive dosyaları kaldırılacak.".into()));
                    }
                });
                return;
            }
            egui::CollapsingHeader::new("Google Cloud kurulumu (bir kez yapılır)").default_open(cfg.client_id.is_empty()).show(ui, |ui| {
                ui.label(
                    "1) console.cloud.google.com adresinde bir proje oluşturun.\n\
                     2) \"API'ler ve Hizmetler → Kitaplık\" bölümünden Google Drive API'yi etkinleştirin.\n\
                     3) \"OAuth izin ekranı\"nı yapılandırın (Dahili ya da Harici). Harici seçtiyseniz yayın durumunu\n   \
                     \"Üretimde\" yapın; \"Test\" durumunda Google bağlantıyı 7 günde bir düşürür.\n\
                     4) \"Kimlik bilgileri → OAuth istemci kimliği → Masaüstü uygulaması\" oluşturun.\n\
                     5) İstemci kimliğini ve gizli anahtarını aşağıya yapıştırın.",
                );
                if ui.link("Google Cloud Console'u aç").clicked() {
                    drive::open_url("https://console.cloud.google.com/apis/credentials");
                }
            });
            egui::Grid::new("drive_auth").num_columns(2).spacing([10.0, 6.0]).show(ui, |ui| {
                ui.label("İstemci kimliği (Client ID):");
                ui.add(egui::TextEdit::singleline(&mut self.client_id).desired_width(420.0).hint_text("…apps.googleusercontent.com"));
                ui.end_row();
                ui.label("Gizli anahtar (Client secret):");
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut self.client_secret).password(!self.show_secret).desired_width(340.0));
                    ui.checkbox(&mut self.show_secret, "Göster");
                });
                ui.end_row();
                ui.label("Google hesabı (e-posta):");
                ui.add(egui::TextEdit::singleline(&mut self.email).desired_width(420.0).hint_text("ornek@okul.k12.tr"));
                ui.end_row();
            });
            ui.add_space(4.0);
            let ready = !self.client_id.trim().is_empty() && !self.client_secret.trim().is_empty() && self.email.contains('@');
            ui.horizontal(|ui| {
                if ui.add_enabled(ready && status.busy.is_none(), egui::Button::new("🔗 Google ile bağlan")).clicked() {
                    self.connect(sh);
                }
                ui.weak("Tarayıcıda Google girişi açılır; bu hesapla giriş yapıp izin verin.");
            });
            if let Some(url) = &status.auth_url {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Tarayıcı açılmadıysa:");
                    if ui.link("giriş sayfasını aç").clicked() {
                        drive::open_url(url);
                    }
                    if ui.small_button("📋 Adresi kopyala").clicked() {
                        ui.ctx().copy_text(url.clone());
                    }
                });
            }
        });
    }

    fn connect(&mut self, sh: &SharedRef) {
        let (id, secret, email) = (self.client_id.trim().to_string(), self.client_secret.trim().to_string(), self.email.trim().to_string());
        {
            let mut s = lock(sh);
            s.data.drive.client_id = id.clone();
            s.data.drive.client_secret = secret.clone();
            s.data.drive.email = email.clone();
            s.save();
        }
        drive::run_job(sh, "Google girişi bekleniyor (tarayıcıyı kontrol edin)…", move |sh| {
            let (refresh, got_email, name) = drive::authorize(sh, &id, &secret, &email, drive::SCOPE)?;
            {
                let mut s = lock(sh);
                s.data.drive.refresh_token = refresh;
                s.data.drive.email = got_email.clone();
                s.data.drive.account_name = name;
                s.data.drive.enabled = true;
                s.save();
            }
            let m = drive::setup_folders(sh)?;
            Ok(format!("{got_email} hesabına bağlanıldı. {m}"))
        });
    }

    fn folders_section(&mut self, ui: &mut egui::Ui, sh: &SharedRef, cfg: &drive::DriveConfig, groups: &[String]) {
        section(ui, "2. Paylaşım klasörleri", |ui| {
            ui.weak(format!(
                "Drive'da \"{ROOT_FOLDER_NAME}\" klasörü altında \"{ALL_FOLDER_NAME}\" ve her grup için bir klasör oluşturulur. \
                 \"{ALL_FOLDER_NAME}\" tüm bilgisayarlara, grup klasörleri yalnızca o gruptaki bilgisayarlara gider."
            ));
            ui.horizontal(|ui| {
                if ui.button("📁 Klasörleri oluştur / güncelle").on_hover_text("Yeni eklenen gruplar için de klasör açar").clicked() {
                    drive::run_job(sh, "Drive klasörleri hazırlanıyor…", drive::setup_folders);
                }
                if !cfg.root_id.is_empty() && ui.button("🌐 Ana klasörü Drive'da aç").clicked() {
                    drive::open_url(&drive::folder_url(&cfg.root_id));
                }
            });
            ui.add_space(4.0);
            let mut remove = None;
            egui::Grid::new("drive_folders").striped(true).num_columns(4).min_col_width(80.0).show(ui, |ui| {
                for h in ["Klasör", "Gönderildiği yer", "Dosya", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for f in &cfg.folders {
                    ui.label(&f.name);
                    ui.label(if f.groups.is_empty() { "Tüm bilgisayarlar".to_string() } else { f.groups.join(", ") });
                    ui.label(f.files.len().to_string());
                    ui.horizontal(|ui| {
                        if ui.small_button("🌐 Aç").clicked() {
                            drive::open_url(&drive::folder_url(&f.id));
                        }
                        if ui.small_button("✖ Kaldır").on_hover_text("Eşitlemeden çıkarır; Drive'daki klasör silinmez").clicked() {
                            remove = Some(f.id.clone());
                        }
                    });
                    ui.end_row();
                }
            });
            // Drive'dan silinip yalnızca sunucuda duran dosyalar: öğrencilere gitmeye devam eder, buradan kaldırılır.
            let mut remove_copy = None;
            for f in &cfg.folders {
                let kept: Vec<_> = f.files.iter().filter(|e| e.kept).collect();
                if kept.is_empty() {
                    continue;
                }
                egui::CollapsingHeader::new(format!("🗄 {}: yalnızca sunucuda {} dosya", f.name, kept.len()))
                    .id_salt(("drive_kept", &f.id))
                    .show(ui, |ui| {
                        for e in kept {
                            ui.horizontal(|ui| {
                                ui.label(&e.name);
                                ui.weak(lab_common::util::human_size(e.size));
                                if ui
                                    .small_button("🗑 Kaldır")
                                    .on_hover_text("Sunucudan ve öğrenci bilgisayarlarından kaldırır (Drive'da zaten yok)")
                                    .clicked()
                                {
                                    remove_copy = Some((f.id.clone(), e.name.clone()));
                                }
                            });
                        }
                    });
            }
            if let Some((folder, name)) = remove_copy {
                if drive::remove_server_copy(sh, &folder, &name) {
                    self.msg = Some((true, format!("\"{name}\" kaldırıldı.")));
                }
            }
            if let Some(id) = remove {
                let mut s = lock(sh);
                s.data.drive.folders.retain(|f| f.id != id);
                s.save();
                s.push_bundles();
                let _ = std::fs::remove_dir_all(drive::cache_dir(&id));
                self.msg = Some((true, "Klasör eşitlemeden çıkarıldı.".into()));
            }
            ui.add_space(6.0);
            ui.label("Var olan bir Drive klasörünü ekle:");
            ui.horizontal(|ui| {
                ui.add(egui::TextEdit::singleline(&mut self.folder_link).hint_text("Drive klasör bağlantısı veya kimliği").desired_width(300.0));
                egui::ComboBox::from_id_salt("drive_folder_group")
                    .selected_text(if self.folder_group.is_empty() { "Tüm bilgisayarlar" } else { self.folder_group.as_str() })
                    .show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.folder_group, String::new(), "Tüm bilgisayarlar");
                        for g in groups {
                            ui.selectable_value(&mut self.folder_group, g.clone(), g);
                        }
                    });
                if ui.button("➕ Ekle").clicked() {
                    match drive::parse_folder_id(&self.folder_link) {
                        None => self.msg = Some((false, "Geçerli bir Drive klasör bağlantısı girin.".into())),
                        Some(id) if cfg.folders.iter().any(|f| f.id == id) => {
                            self.msg = Some((false, "Bu klasör zaten ekli.".into()))
                        }
                        Some(id) => {
                            let group = self.folder_group.clone();
                            self.folder_link.clear();
                            drive::run_job(sh, "Klasör ekleniyor…", move |sh| {
                                let cfg = lock(sh).data.drive.clone();
                                let name = DriveApi::new(&cfg).folder_name(&id)?;
                                let mut s = lock(sh);
                                s.data.drive.folders.push(DriveFolder {
                                    id,
                                    name: name.clone(),
                                    groups: if group.is_empty() { Vec::new() } else { vec![group] },
                                    files: Vec::new(),
                                });
                                s.save();
                                s.drive_status.sync_now = true;
                                Ok(format!("\"{name}\" klasörü eşitlemeye eklendi."))
                            });
                        }
                    }
                }
            });
            ui.weak("Not: Alt klasörler eşitlenmez; dosyaları doğrudan sınıf klasörüne yükleyin. Google Dokümanlar/E-Tablolar/Slaytlar Office biçiminde (docx, xlsx, pptx) gönderilir.");
        });
    }

    fn teachers_section(&mut self, ui: &mut egui::Ui, sh: &SharedRef, cfg: &drive::DriveConfig) {
        section(ui, "3. Öğretmenler (dosya yükleme yetkisi)", |ui| {
            ui.weak(format!(
                "Eklenen öğretmenlere \"{ROOT_FOLDER_NAME}\" klasöründe düzenleyici yetkisi verilir ve Google e-posta gönderir. \
                 Öğretmen klasörü Drive'da \"Benimle paylaşılanlar\" altında görür."
            ));
            ui.horizontal(|ui| {
                let r = ui.add(egui::TextEdit::singleline(&mut self.new_teacher).hint_text("ogretmen@okul.k12.tr").desired_width(280.0));
                let enter = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                if ui.button("➕ Yetki ver").clicked() || enter {
                    let email = self.new_teacher.trim().to_lowercase();
                    if !email.contains('@') || email.contains(' ') {
                        self.msg = Some((false, "Geçerli bir e-posta adresi girin.".into()));
                    } else if cfg.teachers.iter().any(|t| t.eq_ignore_ascii_case(&email)) {
                        self.msg = Some((false, "Bu öğretmen zaten ekli.".into()));
                    } else if cfg.root_id.is_empty() {
                        self.msg = Some((false, "Önce \"Klasörleri oluştur\" düğmesine basın.".into()));
                    } else {
                        self.new_teacher.clear();
                        drive::run_job(sh, "Yetki veriliyor…", move |sh| {
                            let cfg = lock(sh).data.drive.clone();
                            DriveApi::new(&cfg).share(&cfg.root_id, &email)?;
                            let mut s = lock(sh);
                            s.data.drive.teachers.push(email.clone());
                            s.save();
                            Ok(format!("{email} artık paylaşım klasörüne dosya yükleyebilir."))
                        });
                    }
                }
            });
            let mut remove = None;
            for t in &cfg.teachers {
                ui.horizontal(|ui| {
                    if ui.small_button("✖ Yetkiyi kaldır").clicked() {
                        remove = Some(t.clone());
                    }
                    ui.label(t);
                });
            }
            if let Some(email) = remove {
                drive::run_job(sh, "Yetki kaldırılıyor…", move |sh| {
                    let cfg = lock(sh).data.drive.clone();
                    if !cfg.root_id.is_empty() {
                        DriveApi::new(&cfg).unshare(&cfg.root_id, &email)?;
                    }
                    let mut s = lock(sh);
                    s.data.drive.teachers.retain(|t| !t.eq_ignore_ascii_case(&email));
                    s.save();
                    Ok(format!("{email} yetkisi kaldırıldı."))
                });
            }
        });
    }

    fn sync_section(&mut self, ui: &mut egui::Ui, sh: &SharedRef, cfg: &drive::DriveConfig, status: &drive::DriveStatus) {
        section(ui, "4. Eşitleme", |ui| {
            let mut enabled = cfg.enabled;
            let mut poll = cfg.poll_secs.max(15);
            ui.horizontal(|ui| {
                ui.checkbox(&mut enabled, "Eşitleme açık");
                ui.label("   Drive'ı");
                ui.add(egui::DragValue::new(&mut poll).range(15..=3600).suffix(" sn"));
                ui.label("de bir kontrol et");
            });
            if enabled != cfg.enabled || poll != cfg.poll_secs {
                let mut s = lock(sh);
                s.data.drive.enabled = enabled;
                s.data.drive.poll_secs = poll;
                s.save();
                if enabled != cfg.enabled {
                    s.push_bundles();
                }
            }
            if !enabled {
                ui.colored_label(Color32::from_rgb(190, 110, 20), "Eşitleme kapalıyken öğrenci bilgisayarlarındaki Drive dosyaları kaldırılır.");
            }
            let mut del = cfg.delete_after_download;
            if ui.checkbox(&mut del, "Dosya sunucuya indirilince Drive'dan sil").changed() {
                let mut s = lock(sh);
                s.data.drive.delete_after_download = del;
                s.save();
                if del {
                    s.drive_status.sync_now = true;
                }
                self.msg = Some((true, if del { "Açıldı: indirilen dosyalar Drive'dan silinecek." } else { "Kapatıldı: dosyalar Drive'da kalacak." }.into()));
            }
            if del {
                ui.weak(
                    "Dosyalar Drive'da çöp kutusuna taşınır (30 gün içinde geri alınabilir). Dosya bir öğretmene aitse \
                     çöpe atılamaz; sınıf klasöründen çıkarılır. Sunucudaki kopya öğrencilere gitmeye devam eder; \
                     kaldırmak için yukarıdaki \"yalnızca sunucuda\" listesini kullanın. Açıldığında klasörlerde \
                     zaten bulunan dosyalar da silinir.",
                );
            }
            ui.horizontal(|ui| {
                if ui.add_enabled(enabled, egui::Button::new("🔄 Şimdi eşitle")).clicked() {
                    lock(sh).drive_status.sync_now = true;
                    self.msg = Some((true, "Eşitleme başlatıldı.".into()));
                }
                if ui.button("📂 Önbellek klasörü").clicked() {
                    open_path(&data_dir().join("drive"));
                }
            });
            ui.label(format!("Son kontrol: {}", status.last_sync.as_deref().unwrap_or("henüz yok")));
            if let Some(e) = &status.sync_error {
                ui.colored_label(Color32::from_rgb(190, 40, 40), format!("Son eşitlemede hata:\n{e}"));
            }
        });
    }

    /// Sınıf (grup) Google hesapları: o gruptaki bilgisayarlar Drive klasörünü doğrudan eşitler.
    fn class_section(&mut self, ui: &mut egui::Ui, sh: &SharedRef, cfg: &drive::DriveConfig, groups: &[String]) {
        section(ui, "5. Sınıf hesapları (sunucusuz doğrudan eşitleme)", |ui| {
            ui.weak(
                "İstenirse her sınıf (grup) kendi Google hesabıyla bağlanır. O gruptaki bilgisayarların Lab Kilit servisi \
                 klasörü yönetim bilgisayarına gerek kalmadan doğrudan Drive'dan eşitler; yönetim kapalıyken de çalışır. \
                 Hesaba yalnızca okuma izni verilir. Yetki öğrenci bilgisayarına şifreli gider ve yalnızca servisin \
                 okuyabildiği klasörde saklanır. Yönetim üzerinden gelen dosyalar da gelmeye devam eder.",
            );
            if cfg.client_id.trim().is_empty() || cfg.client_secret.trim().is_empty() {
                ui.colored_label(Color32::from_rgb(190, 110, 20), "Önce 1. bölümde OAuth istemci kimliğini ve gizli anahtarı girin.");
                return;
            }
            let mut remove = None;
            if !cfg.class_accounts.is_empty() {
                egui::Grid::new("drive_class_accounts").striped(true).num_columns(4).min_col_width(80.0).show(ui, |ui| {
                    for h in ["Grup", "Hesap", "Klasör", ""] {
                        ui.label(RichText::new(h).strong());
                    }
                    ui.end_row();
                    for a in &cfg.class_accounts {
                        ui.label(&a.group);
                        ui.label(&a.email);
                        ui.label(&a.folder_name);
                        ui.horizontal(|ui| {
                            if ui.small_button("🌐 Aç").clicked() {
                                drive::open_url(&drive::folder_url(&a.folder_id));
                            }
                            if ui
                                .small_button("✖ Kaldır")
                                .on_hover_text("Bilgisayarlardaki servisler hesabı ve doğrudan eşitlenen dosyaları siler")
                                .clicked()
                            {
                                remove = Some(a.group.clone());
                            }
                        });
                        ui.end_row();
                    }
                });
            }
            if let Some(g) = remove {
                drive::disconnect_class(sh, &g);
                self.msg = Some((true, format!("{g}: sınıf hesabı kaldırıldı.")));
            }
            ui.add_space(6.0);
            if groups.is_empty() {
                ui.weak("Sınıf hesabı eklemek için önce Ayarlar → Gruplar bölümünden grup oluşturun.");
                return;
            }
            if self.class_group.is_empty() || !groups.contains(&self.class_group) {
                self.class_group = groups[0].clone();
            }
            egui::Grid::new("drive_class_new").num_columns(2).show(ui, |ui| {
                ui.label("Grup:");
                egui::ComboBox::from_id_salt("drive_class_group").selected_text(self.class_group.as_str()).show_ui(ui, |ui| {
                    for g in groups {
                        ui.selectable_value(&mut self.class_group, g.clone(), g);
                    }
                });
                ui.end_row();
                ui.label("Sınıfın Google hesabı:");
                ui.add(egui::TextEdit::singleline(&mut self.class_email).hint_text("ornek.sinif@gmail.com").desired_width(300.0));
                ui.end_row();
                ui.label("Eşitlenecek klasör:");
                ui.add(egui::TextEdit::singleline(&mut self.class_folder).hint_text("Bu hesaptaki Drive klasör bağlantısı").desired_width(300.0));
                ui.end_row();
            });
            let exists = cfg.class_accounts.iter().any(|a| a.group == self.class_group);
            let label = if exists { "🔗 Hesabı değiştir (Google ile bağlan)" } else { "🔗 Google ile bağlan" };
            if ui.button(label).clicked() {
                if drive::parse_folder_id(&self.class_folder).is_none() {
                    self.msg = Some((false, "Geçerli bir Drive klasör bağlantısı girin.".into()));
                } else {
                    let (group, email, folder) = (self.class_group.clone(), self.class_email.trim().to_string(), self.class_folder.clone());
                    self.class_folder.clear();
                    drive::run_job(sh, "Sınıf hesabı bağlanıyor (tarayıcıda giriş yapın)…", move |sh| {
                        drive::connect_class(sh, &group, &email, &folder)
                    });
                }
            }
            ui.weak(
                "Tarayıcıda sınıfın hesabıyla giriş yapıp izin verin. Bu hesabın OAuth izin ekranındaki test kullanıcılarına \
                 eklenmesi ya da uygulamanın \"Üretimde\" olması gerekir.",
            );
        });
    }
}
