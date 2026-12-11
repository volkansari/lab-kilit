use std::collections::BTreeSet;
use std::time::{Duration, Instant};

use eframe::egui::{self, vec2, Align, Align2, Color32, CornerRadius, FontId, Layout, Rect, RichText, Sense, Stroke, StrokeKind};
use lab_common::models::PowerAction;
use lab_common::protocol::ToClient;
use lab_common::util::{incoming_dir, open_path};
use lab_common::{SERVER_FILE_PORT, SERVER_PORT, VERSION};

use crate::state::{lock, SharedRef};
use crate::widgets::{dialog, tool_button, Target};
use crate::{win_announce, win_control, win_drive, win_keys, win_notify, win_school, win_settings, win_setup, win_transfer};

struct CardInfo {
    id: String,
    hostname: String,
    ip: String,
    os: String,
    version: String,
    group: String,
    online: bool,
    locked: bool,
    unlocked_by: Option<String>,
    /// 1.6+ istemci (ekran önizlemesi ve uzaktan kontrol)
    v2: bool,
    thumb: Option<egui::TextureHandle>,
    screen_error: bool,
    /// Uyandırma bilgisi (MAC adresleri ve servisin ayar sonucu); ipucunda gösterilir
    wake: String,
}

enum Action {
    Toggle(String),
    Lock(Vec<String>),
    Unlock(Vec<String>),
    Message(Vec<String>),
    Group(Vec<String>),
    Rename(String),
    SendFile(Vec<String>),
    Power(PowerAction, Vec<String>),
    Uninstall(Vec<String>),
    Wake(Vec<String>),
    Remove(String),
    Desktop(String),
}

struct GroupDlg {
    ids: Vec<String>,
    name: String,
}

struct RenameDlg {
    id: String,
    /// Bilgisayarın kendi adı (bağlanırken bildirdiği)
    own: String,
    name: String,
}

struct MsgDlg {
    ids: Vec<String>,
    title: String,
    body: String,
}

pub struct App {
    sh: SharedRef,
    selected: BTreeSet<String>,
    group_filter: Option<String>,
    keys: win_keys::KeysWin,
    school: win_school::SchoolWin,
    ann: win_announce::AnnWin,
    notif: win_notify::NotifWin,
    settings: win_settings::SettingsWin,
    setup: win_setup::SetupWin,
    drive: win_drive::DriveWin,
    media: crate::media::MediaWin,
    update: crate::update::UpdateWin,
    client_update: crate::win_clientupdate::ClientUpdateWin,
    desktop: crate::win_desktop::DesktopWin,
    textures: crate::win_desktop::ScreenTextures,
    control: win_control::ControlWin,
    transfer: win_transfer::TransferWin,
    about: bool,
    group_dlg: Option<GroupDlg>,
    rename_dlg: Option<RenameDlg>,
    msg_dlg: Option<MsgDlg>,
    confirm: Option<(PowerAction, Vec<String>)>,
    /// Lab Kilit'i kaldırma onayı bekleyen bilgisayarlar
    uninstall_confirm: Option<Vec<String>>,
    toast: Option<(String, Instant)>,
    local_ip: String,
    login: crate::win_login::LoginGate,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, sh: SharedRef) -> Self {
        lock(&sh).ctx = Some(cc.egui_ctx.clone());
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        cc.egui_ctx.style_mut(|s| {
            s.text_styles.insert(egui::TextStyle::Body, FontId::proportional(14.5));
            s.text_styles.insert(egui::TextStyle::Button, FontId::proportional(14.5));
            s.spacing.item_spacing = vec2(8.0, 6.0);
            s.spacing.button_padding = vec2(10.0, 4.0);
        });
        let mut app = Self {
            selected: BTreeSet::new(),
            group_filter: None,
            keys: Default::default(),
            school: Default::default(),
            ann: Default::default(),
            notif: Default::default(),
            settings: Default::default(),
            setup: Default::default(),
            drive: Default::default(),
            media: Default::default(),
            update: Default::default(),
            client_update: Default::default(),
            desktop: Default::default(),
            textures: Default::default(),
            control: Default::default(),
            transfer: Default::default(),
            about: false,
            group_dlg: None,
            rename_dlg: None,
            msg_dlg: None,
            confirm: None,
            uninstall_confirm: None,
            toast: None,
            local_ip: lab_common::net::local_ip().map(|i| i.to_string()).unwrap_or_else(|| "?".into()),
            login: crate::win_login::LoginGate::new(&sh),
            sh,
        };
        if let Some(p) = crate::preview() {
            app.login.open_for_preview();
            match p.as_str() {
                "duyuru" | "liste" => app.ann.preview(&app.sh, p == "liste"),
                "toplu" | "qr" => app.keys.preview(&cc.egui_ctx, &app.sh, p == "qr"),
                _ => {}
            }
        }
        app
    }

    fn toast(&mut self, msg: impl Into<String>) {
        self.toast = Some((msg.into(), Instant::now()));
    }

    fn toolbar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("toolbar")
            .frame(egui::Frame::default().fill(Color32::from_gray(232)).inner_margin(egui::Margin::symmetric(6, 3)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 2.0;
                    if tool_button(ui, "🔑", "Anahtarlar", Color32::from_rgb(214, 160, 20)).clicked() {
                        self.keys.open_win();
                    }
                    ui.separator();
                    if tool_button(ui, "🏫", "Okul Bilgileri", Color32::from_rgb(170, 70, 50)).clicked() {
                        self.school.open_win(&self.sh);
                    }
                    if tool_button(ui, "📰", "Duyurular", Color32::from_rgb(110, 110, 120)).clicked() {
                        self.ann.open_win();
                    }
                    if tool_button(ui, "🔔", "Bildirimler", Color32::from_rgb(60, 110, 190)).clicked() {
                        self.notif.open_win();
                    }
                    if tool_button(ui, "🖼", "Medya", Color32::from_rgb(150, 70, 160)).clicked() {
                        self.media.open_win();
                    }
                    ui.separator();
                    if tool_button(ui, "⚙", "Ayarlar", Color32::from_rgb(120, 125, 135)).clicked() {
                        self.settings.open_win(&self.sh);
                    }
                    if tool_button(ui, "📦", "Kurulum", Color32::from_rgb(150, 100, 40)).clicked() {
                        self.setup.open_win(&self.sh);
                    }
                    if tool_button(ui, "⬆", "Güncelle", Color32::from_rgb(40, 130, 90)).clicked() {
                        self.client_update.open = true;
                    }
                    ui.separator();
                    if tool_button(ui, "🔒", "Hepsini Kilitle", Color32::from_rgb(200, 55, 55)).clicked() {
                        let n = {
                            let s = lock(&self.sh);
                            let ids: Vec<String> = s.clients.values().filter(|c| c.online).map(|c| c.id.clone()).collect();
                            s.send_to(&ids, ToClient::Lock)
                        };
                        self.toast(format!("{n} bilgisayar kilitleniyor"));
                    }
                    if tool_button(ui, "⏰", "Hepsini Uyandır", Color32::from_rgb(230, 140, 20))
                        .on_hover_text("Kapalı bilgisayarları Wake on LAN / WLAN ile açar")
                        .clicked()
                    {
                        let text = {
                            let mut s = lock(&self.sh);
                            let ids: Vec<String> = s.clients.values().filter(|c| !c.online).map(|c| c.id.clone()).collect();
                            if ids.is_empty() {
                                "Tüm bilgisayarlar zaten açık".to_string()
                            } else {
                                s.wake(&ids).text()
                            }
                        };
                        self.toast(text);
                    }
                    if tool_button(ui, "🖥", "Kontrol", Color32::from_rgb(30, 120, 200)).clicked() {
                        self.control.open = true;
                    }
                    if tool_button(ui, "📁", "Transfer", Color32::from_rgb(90, 140, 200)).clicked() {
                        self.transfer.open = true;
                    }
                    if tool_button(ui, "☁", "Drive", Color32::from_rgb(40, 150, 90)).clicked() {
                        self.drive.open_win(&self.sh);
                    }
                    ui.separator();
                    if tool_button(ui, "❓", "Hakkında", Color32::from_rgb(30, 140, 230)).clicked() {
                        self.about = true;
                    }
                });
            });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        let (err, last, groups, online, total, recv) = {
            let s = lock(&self.sh);
            (
                s.listen_error.clone(),
                s.log.back().cloned().unwrap_or_default(),
                s.all_groups(),
                s.clients.values().filter(|c| c.online).count(),
                s.clients.len(),
                s.received.len(),
            )
        };
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                match err {
                    Some(e) => {
                        ui.colored_label(Color32::RED, format!("⚠ {e}"));
                    }
                    None => {
                        let (r, _) = ui.allocate_exact_size(vec2(10.0, 10.0), Sense::hover());
                        ui.painter().circle_filled(r.center(), 5.0, Color32::from_rgb(30, 160, 70));
                        ui.label(format!("Sunucu: {}:{SERVER_PORT}", self.local_ip));
                    }
                }
                ui.separator();
                ui.label(format!("{online}/{total} çevrimiçi"));
                self.update.status_link(ui);
                ui.separator();
                if recv > 0 && ui.link(format!("📥 {recv} gelen dosya")).clicked() {
                    self.transfer.open = true;
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let text = self.group_filter.clone().unwrap_or_else(|| "Tüm gruplar.".into());
                    egui::ComboBox::from_id_salt("group_filter").width(200.0).selected_text(text).show_ui(ui, |ui| {
                        ui.selectable_value(&mut self.group_filter, None, "Tüm gruplar.");
                        for g in &groups {
                            ui.selectable_value(&mut self.group_filter, Some(g.clone()), g);
                        }
                    });
                    ui.separator();
                    ui.add(egui::Label::new(RichText::new(last).weak()).truncate());
                });
            });
        });
    }

    fn central(&mut self, ctx: &egui::Context) {
        let cards: Vec<CardInfo> = {
            let s = lock(&self.sh);
            s.clients
                .values()
                .filter(|c| self.group_filter.as_ref().is_none_or(|g| c.group.eq_ignore_ascii_case(g)))
                .map(|c| CardInfo {
                    wake: wake_info(s.data.known.get(&c.id).map(|k| k.nics.as_slice()).unwrap_or_default(), &c.ext.info.wake),
                    id: c.id.clone(),
                    hostname: c.hostname.clone(),
                    ip: c.ip.clone(),
                    os: c.os.clone(),
                    version: c.version.clone(),
                    group: c.group.clone(),
                    online: c.online,
                    locked: c.locked,
                    unlocked_by: c.unlocked_by.clone(),
                    v2: c.v2(),
                    thumb: None,
                    screen_error: false,
                })
                .collect()
        };
        let mut cards = cards;
        // Ekran önizlemeleri
        let show_thumbs = !lock(&self.sh).data.hide_thumbs;
        if show_thumbs {
            let shots = lock(&self.sh).screens.clone();
            for c in cards.iter_mut().filter(|c| c.online) {
                if let Some(shot) = shots.get(&c.id) {
                    c.screen_error = shot.error.is_some();
                    c.thumb = self.textures.get(ctx, &c.id, shot);
                }
            }
        }
        // Artık listede olmayan seçimleri temizle
        let ids: BTreeSet<String> = lock(&self.sh).clients.keys().cloned().collect();
        self.selected.retain(|id| ids.contains(id));
        self.textures.retain(&ids);

        let mut actions: Vec<Action> = Vec::new();
        let sel: Vec<String> = self.selected.iter().cloned().collect();

        egui::CentralPanel::default()
            .frame(egui::Frame::default().fill(Color32::from_gray(242)).inner_margin(12.0))
            .show(ctx, |ui| {
                ui.horizontal_wrapped(|ui| {
                    let online = cards.iter().filter(|c| c.online).count();
                    ui.heading(format!("Bilgisayarlar  ({online} çevrimiçi / {})", cards.len()));
                    ui.add_space(16.0);
                    if ui.button("☑ Tümünü Seç").clicked() {
                        for c in &cards {
                            self.selected.insert(c.id.clone());
                        }
                    }
                    if ui.button("☐ Seçimi Temizle").clicked() {
                        self.selected.clear();
                    }
                    ui.separator();
                    let has = !sel.is_empty();
                    ui.add_enabled_ui(has, |ui| {
                        if ui.button("🔒 Kilitle").clicked() {
                            actions.push(Action::Lock(sel.clone()));
                        }
                        if ui.button("🔓 Kilidi Aç").clicked() {
                            actions.push(Action::Unlock(sel.clone()));
                        }
                        if ui.button("✉ Mesaj").clicked() {
                            actions.push(Action::Message(sel.clone()));
                        }
                        if ui.button("📁 Dosya Gönder").clicked() {
                            actions.push(Action::SendFile(sel.clone()));
                        }
                        if ui.button("🏷 Grup Ata").clicked() {
                            actions.push(Action::Group(sel.clone()));
                        }
                        if ui.button("🔄 Yeniden Başlat").clicked() {
                            actions.push(Action::Power(PowerAction::Restart, sel.clone()));
                        }
                        if ui.button("🔌 Kapat").clicked() {
                            actions.push(Action::Power(PowerAction::Shutdown, sel.clone()));
                        }
                        if ui.button("⏰ Uyandır").on_hover_text("Kapalı bilgisayarları Wake on LAN / WLAN ile açar").clicked() {
                            actions.push(Action::Wake(sel.clone()));
                        }
                        if ui
                            .button(RichText::new("🗑 Programı Kaldır").color(Color32::from_rgb(180, 30, 30)))
                            .on_hover_text("Lab Kilit'i seçilen bilgisayarlardan kaldırır")
                            .clicked()
                        {
                            actions.push(Action::Uninstall(sel.clone()));
                        }
                    });
                    if !has {
                        ui.weak("(işlem için bilgisayar kartlarına tıklayarak seçin; çift tıklama: uzak masaüstü)");
                    }
                    ui.separator();
                    let mut thumbs = show_thumbs;
                    if ui.checkbox(&mut thumbs, "🖼 Ekran önizlemesi").on_hover_text("Bilgisayar kartlarında ekranlar birkaç saniyede bir yenilenir").changed() {
                        let mut s = lock(&self.sh);
                        s.data.hide_thumbs = !thumbs;
                        s.save();
                    }
                });
                ui.add_space(8.0);

                if cards.is_empty() {
                    ui.add_space(80.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("🖥").size(64.0).color(Color32::from_gray(170)));
                        ui.label(RichText::new("Henüz bağlı bilgisayar yok").size(20.0));
                        ui.label(format!(
                            "Öğrenci bilgisayarlarında lab-istemci programını çalıştırın. İstemciler bu bilgisayarı\n\
                             ağda otomatik bulur; bulamazsa:  lab-istemci --sunucu {}",
                            self.local_ip
                        ));
                    });
                    return;
                }

                egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = vec2(12.0, 12.0);
                        for c in &cards {
                            let selected = self.selected.contains(&c.id);
                            let resp = client_card(ui, c, selected, show_thumbs);
                            if resp.double_clicked() {
                                if c.online {
                                    actions.push(Action::Desktop(c.id.clone()));
                                }
                            } else if resp.clicked() {
                                actions.push(Action::Toggle(c.id.clone()));
                            }
                            let targets = if selected && !sel.is_empty() { sel.clone() } else { vec![c.id.clone()] };
                            resp.context_menu(|ui| {
                                ui.label(RichText::new(if targets.len() > 1 {
                                    format!("{} bilgisayar", targets.len())
                                } else {
                                    c.hostname.clone()
                                }).strong());
                                ui.separator();
                                if targets.len() == 1 && c.online && ui.button("🖥 Uzak Masaüstü").clicked() {
                                    actions.push(Action::Desktop(c.id.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("🔒 Kilitle").clicked() {
                                    actions.push(Action::Lock(targets.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("🔓 Kilidi Aç").clicked() {
                                    actions.push(Action::Unlock(targets.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("✉ Mesaj Gönder…").clicked() {
                                    actions.push(Action::Message(targets.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("📁 Dosya Gönder…").clicked() {
                                    actions.push(Action::SendFile(targets.clone()));
                                    ui.close_menu();
                                }
                                if ui.button("🏷 Grup Ata…").clicked() {
                                    actions.push(Action::Group(targets.clone()));
                                    ui.close_menu();
                                }
                                if targets.len() == 1 && ui.button("✏ Adını Değiştir…").clicked() {
                                    actions.push(Action::Rename(c.id.clone()));
                                    ui.close_menu();
                                }
                                ui.separator();
                                if ui.button("⏰ Uyandır (Wake on LAN)").clicked() {
                                    actions.push(Action::Wake(targets.clone()));
                                    ui.close_menu();
                                }
                                for a in [PowerAction::Restart, PowerAction::Shutdown, PowerAction::Logoff] {
                                    if ui.button(a.label()).clicked() {
                                        actions.push(Action::Power(a, targets.clone()));
                                        ui.close_menu();
                                    }
                                }
                                if !c.online {
                                    ui.separator();
                                    if ui.button("🗑 Listeden Kaldır").clicked() {
                                        actions.push(Action::Remove(c.id.clone()));
                                        ui.close_menu();
                                    }
                                }
                            });
                        }
                    });
                });
            });

        for a in actions {
            self.apply(a);
        }
    }

    fn apply(&mut self, a: Action) {
        match a {
            Action::Toggle(id) => {
                if !self.selected.remove(&id) {
                    self.selected.insert(id);
                }
            }
            Action::Lock(ids) => {
                let n = lock(&self.sh).send_to(&ids, ToClient::Lock);
                self.toast(format!("🔒 {n} bilgisayara kilitleme komutu gönderildi"));
            }
            Action::Unlock(ids) => {
                let n = lock(&self.sh).send_to(&ids, ToClient::Unlock);
                self.toast(format!("🔓 {n} bilgisayarın kilidi açılıyor"));
            }
            Action::Message(ids) => {
                self.msg_dlg = Some(MsgDlg { ids, title: "Öğretmen Mesajı".into(), body: String::new() });
            }
            Action::Group(ids) => {
                let name = ids.first().and_then(|id| lock(&self.sh).clients.get(id).map(|c| c.group.clone())).unwrap_or_default();
                self.group_dlg = Some(GroupDlg { ids, name });
            }
            Action::Rename(id) => {
                let s = lock(&self.sh);
                let (shown, own) = s
                    .clients
                    .get(&id)
                    .map(|c| (c.hostname.clone(), c.ext.reported_name.clone()))
                    .or_else(|| s.data.known.get(&id).map(|k| (k.hostname.clone(), String::new())))
                    .unwrap_or_default();
                let name = s.data.client_names.get(&id).cloned().unwrap_or(shown);
                drop(s);
                self.rename_dlg = Some(RenameDlg { id, own, name });
            }
            Action::SendFile(ids) => {
                self.selected = ids.into_iter().collect();
                self.transfer.target = Target::Selected;
                self.transfer.open = true;
            }
            Action::Power(p, ids) => self.confirm = Some((p, ids)),
            Action::Uninstall(ids) => self.uninstall_confirm = Some(ids),
            Action::Wake(ids) => {
                let text = lock(&self.sh).wake(&ids).text();
                self.toast(text);
            }
            Action::Desktop(id) => self.desktop.open_for(&self.sh, id),
            Action::Remove(id) => {
                let mut s = lock(&self.sh);
                s.clients.remove(&id);
                s.data.known.remove(&id);
                s.data.client_groups.remove(&id);
                s.data.client_names.remove(&id);
                s.data.service_keys.remove(&id);
                s.key_conflicts.remove(&id);
                s.screens.remove(&id);
                s.save();
                self.selected.remove(&id);
            }
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        // Mesaj
        let mut close = false;
        if let Some(d) = &mut self.msg_dlg {
            let mut open = true;
            dialog(ctx, "Mesaj Gönder", &mut open, [460.0, 300.0]).show(ctx, |ui| {
                ui.label(format!("{} bilgisayara mesaj gönderilecek.", d.ids.len()));
                ui.label("Başlık:");
                ui.add(egui::TextEdit::singleline(&mut d.title).desired_width(f32::INFINITY));
                ui.label("Mesaj:");
                ui.add(egui::TextEdit::multiline(&mut d.body).desired_rows(5).desired_width(f32::INFINITY));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.add_enabled(!d.body.trim().is_empty(), egui::Button::new("✉ Gönder")).clicked() {
                        let n = lock(&self.sh).send_to(&d.ids, ToClient::Message { title: d.title.clone(), body: d.body.clone() });
                        self.toast = Some((format!("Mesaj {n} bilgisayara gönderildi"), Instant::now()));
                        close = true;
                    }
                    if ui.button("Vazgeç").clicked() {
                        close = true;
                    }
                });
            });
            if !open || close {
                self.msg_dlg = None;
            }
        }

        // Grup ata
        let mut close = false;
        if let Some(d) = &mut self.group_dlg {
            let groups = lock(&self.sh).all_groups();
            let mut open = true;
            dialog(ctx, "Grup Ata", &mut open, [380.0, 200.0]).show(ctx, |ui| {
                ui.label(format!("{} bilgisayar için sınıf/grup adı:", d.ids.len()));
                ui.horizontal(|ui| {
                    ui.add(egui::TextEdit::singleline(&mut d.name).hint_text("ör: 10-A").desired_width(200.0));
                    egui::ComboBox::from_id_salt("grp_pick").selected_text("Seç").show_ui(ui, |ui| {
                        for g in &groups {
                            if ui.selectable_label(false, g).clicked() {
                                d.name = g.clone();
                            }
                        }
                    });
                });
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Kaydet").clicked() {
                        let mut s = lock(&self.sh);
                        for id in &d.ids {
                            s.set_group(id, &d.name);
                        }
                        s.save();
                        s.push_peers();
                        close = true;
                    }
                    if ui.button("Vazgeç").clicked() {
                        close = true;
                    }
                });
            });
            if !open || close {
                self.group_dlg = None;
            }
        }

        // Ad değiştir
        let mut close = false;
        let mut toast = None;
        if let Some(d) = &mut self.rename_dlg {
            let mut open = true;
            dialog(ctx, "Adını Değiştir", &mut open, [420.0, 210.0]).show(ctx, |ui| {
                ui.label("Bilgisayarın Lab Kilit'te görünen adı:");
                ui.add(
                    egui::TextEdit::singleline(&mut d.name)
                        .hint_text("ör: Tahta 10-A")
                        .char_limit(lab_common::protocol::MAX_NAME_CHARS)
                        .desired_width(f32::INFINITY),
                );
                if !d.own.is_empty() {
                    ui.weak(format!("Boş bırakılırsa bilgisayarın kendi adı kullanılır ({}).", d.own));
                } else {
                    ui.weak("Boş bırakılırsa bilgisayarın kendi adı kullanılır.");
                }
                ui.weak(
                    "Ad panelde, kilit ekranında, tahta QR kodunda ve mobil uygulamada görünür (öğrenci bilgisayarı 1.11 \
                     veya sonrası olmalı; eski sürümlerde yalnızca panelde değişir). Windows / Linux sistem adı değişmez.",
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button("Kaydet").clicked() {
                        let name = lab_common::protocol::clean_name(&d.name);
                        lock(&self.sh).set_name(&d.id, &name);
                        toast = Some(if name.is_empty() { "✏ Bilgisayarın kendi adı kullanılacak".to_string() } else { format!("✏ Yeni ad: {name}") });
                        close = true;
                    }
                    if ui.button("Vazgeç").clicked() {
                        close = true;
                    }
                });
            });
            if !open || close {
                self.rename_dlg = None;
            }
        }
        if let Some(t) = toast {
            self.toast(t);
        }

        // Güç onayı
        let mut done = false;
        if let Some((p, ids)) = &self.confirm {
            let mut open = true;
            dialog(ctx, "Onay", &mut open, [360.0, 140.0]).show(ctx, |ui| {
                ui.label(format!("{} bilgisayara \"{}\" komutu gönderilecek. Emin misiniz?", ids.len(), p.label()));
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(RichText::new(format!("Evet, {}", p.label())).color(Color32::from_rgb(180, 30, 30))).clicked() {
                        let n = lock(&self.sh).send_to(ids, ToClient::Power(*p));
                        self.toast = Some((format!("{n} bilgisayara \"{}\" gönderildi", p.label()), Instant::now()));
                        done = true;
                    }
                    if ui.button("Vazgeç").clicked() {
                        done = true;
                    }
                });
            });
            if !open || done {
                self.confirm = None;
            }
        }

        // Programı kaldırma onayı
        let mut done = false;
        if let Some(ids) = &self.uninstall_confirm {
            let mut open = true;
            dialog(ctx, "Programı kaldır", &mut open, [420.0, 190.0]).show(ctx, |ui| {
                ui.label(format!(
                    "Lab Kilit {} bilgisayardan kaldırılacak. Bu bilgisayarlar artık kilitlenemez ve yönetilemez; \
                     yeniden kurmak için kurulum paketi gerekir. Emin misiniz?",
                    ids.len()
                ));
                ui.weak("Komut bu panelin anahtarıyla imzalanır; bilgisayardaki Lab Kilit servisi doğrulayıp kaldırır.");
                ui.add_space(8.0);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(RichText::new("Evet, kaldır").color(Color32::from_rgb(180, 30, 30))).clicked() {
                        let (n, skipped) = lock(&self.sh).uninstall(ids);
                        let mut text = format!("{n} bilgisayara kaldırma komutu gönderildi");
                        if !skipped.is_empty() {
                            text.push_str(&format!(". Gönderilemedi: {}", skipped.join("; ")));
                        }
                        self.toast = Some((text, Instant::now()));
                        done = true;
                    }
                    if ui.button("Vazgeç").clicked() {
                        done = true;
                    }
                });
            });
            if !open || done {
                self.uninstall_confirm = None;
            }
        }

        // Hakkında
        if self.about {
            let path = lock(&self.sh).data_path().display().to_string();
            let mut open = true;
            dialog(ctx, "Hakkında", &mut open, [420.0, 260.0]).show(ctx, |ui| {
                ui.vertical_centered(|ui| {
                    ui.label(RichText::new("🔒").size(48.0).color(Color32::from_rgb(30, 120, 200)));
                    ui.heading(format!("Lab Kilit Yönetim  v{VERSION}"));
                    ui.label("Bilgisayar laboratuvarı kilit ve yönetim sistemi");
                    ui.label("Rust + egui ile yazılmıştır.");
                    ui.label("Volkan Sarı tarafından yapay zekâ desteğiyle geliştirildi.");
                     ui.label("MIT lisansıyla dağıtılır.");
                });
                ui.separator();
                egui::Grid::new("about").num_columns(2).show(ui, |ui| {
                    ui.label("İstemci portu:");
                    ui.label(format!("TCP {SERVER_PORT}"));
                    ui.end_row();
                    ui.label("Dosya portu:");
                    ui.label(format!("TCP {SERVER_FILE_PORT} (öğretmen), {} (istemci)", lab_common::CLIENT_FILE_PORT));
                    ui.end_row();
                    ui.label("Keşif:");
                    ui.label(format!("UDP {}", lab_common::DISCOVERY_PORT));
                    ui.end_row();
                    ui.label("Veri dosyası:");
                    ui.label(path);
                    ui.end_row();
                });
                ui.horizontal(|ui| {
                    if ui.button("📥 Gelen dosyalar klasörünü aç").clicked() {
                        open_path(&incoming_dir());
                    }
                    if ui.button("🔄 Güncellemeleri denetle").clicked() {
                        self.update.open_win(ctx);
                    }
                });
            });
            self.about = open;
        }

        // Bildirim balonu
        if let Some((text, t)) = &self.toast {
            if t.elapsed() > Duration::from_secs(4) {
                self.toast = None;
            } else {
                egui::Area::new(egui::Id::new("toast"))
                    .anchor(Align2::RIGHT_BOTTOM, vec2(-16.0, -40.0))
                    .order(egui::Order::Foreground)
                    .show(ctx, |ui| {
                        egui::Frame::popup(ui.style()).fill(Color32::from_rgb(40, 48, 60)).show(ui, |ui| {
                            ui.label(RichText::new(text.as_str()).color(Color32::WHITE));
                        });
                    });
            }
        }
    }
}

fn client_card(ui: &mut egui::Ui, c: &CardInfo, selected: bool, thumbs: bool) -> egui::Response {
    let size = if thumbs { vec2(232.0, 212.0) } else { vec2(170.0, 132.0) };
    // Önizlemede alt yazılar ekran görüntüsünün altına kayar.
    let shift = if thumbs { 94.0 } else { 0.0 };
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let (accent, status) = if !c.online {
            (Color32::from_gray(150), "Çevrimdışı".to_string())
        } else if c.locked {
            (Color32::from_rgb(200, 55, 55), "Kilitli".to_string())
        } else {
            (
                Color32::from_rgb(35, 150, 70),
                match &c.unlocked_by {
                    Some(t) => format!("Açık — {t}"),
                    None => "Açık".into(),
                },
            )
        };
        let fill = if selected {
            Color32::from_rgb(224, 237, 255)
        } else if resp.hovered() {
            Color32::from_gray(252)
        } else {
            Color32::WHITE
        };
        p.rect_filled(rect, 8.0, fill);
        p.rect_stroke(
            rect,
            8.0,
            if selected {
                Stroke::new(2.0_f32, Color32::from_rgb(40, 110, 220))
            } else {
                Stroke::new(1.0_f32, Color32::from_gray(205))
            },
            StrokeKind::Inside,
        );
        p.rect_filled(
            Rect::from_min_size(rect.min, vec2(rect.width(), 6.0)),
            CornerRadius { nw: 8, ne: 8, sw: 0, se: 0 },
            accent,
        );
        if selected {
            p.text(rect.left_top() + vec2(14.0, 20.0), Align2::CENTER_CENTER, "✔", FontId::proportional(15.0), Color32::from_rgb(40, 110, 220));
        }
        if c.online {
            p.text(
                rect.right_top() + vec2(-16.0, 20.0),
                Align2::CENTER_CENTER,
                if c.locked { "🔒" } else { "🔓" },
                FontId::proportional(15.0),
                accent,
            );
        }
        if thumbs {
            // Ekran önizlemesi (16:9 kutu, görüntü en-boy oranı korunarak sığdırılır)
            let bx = Rect::from_min_size(rect.left_top() + vec2(10.0, 30.0), vec2(rect.width() - 20.0, 117.0));
            p.rect_filled(bx, 4.0, Color32::from_gray(if c.online { 40 } else { 215 }));
            match &c.thumb {
                Some(tex) => {
                    let t = tex.size_vec2();
                    let scale = (bx.width() / t.x).min(bx.height() / t.y);
                    let img = Rect::from_center_size(bx.center(), t * scale);
                    p.image(tex.id(), img, Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)), Color32::WHITE);
                }
                None => {
                    let note = if !c.online {
                        ""
                    } else if !c.v2 {
                        "Önizleme için istemciyi güncelleyin"
                    } else if c.screen_error {
                        "Ekran görüntüsü alınamıyor"
                    } else {
                        "Bekleniyor…"
                    };
                    let col = if c.online { Color32::from_gray(170) } else { Color32::from_gray(150) };
                    p.text(bx.center() - vec2(0.0, 8.0), Align2::CENTER_CENTER, "🖥", FontId::proportional(30.0), col);
                    p.text(bx.center() + vec2(0.0, 24.0), Align2::CENTER_CENTER, note, FontId::proportional(11.0), col);
                }
            }
        } else {
            p.text(rect.center_top() + vec2(0.0, 34.0), Align2::CENTER_CENTER, "🖥", FontId::proportional(34.0), accent);
        }
        let name: String = if c.hostname.chars().count() > 24 {
            c.hostname.chars().take(23).collect::<String>() + "…"
        } else {
            c.hostname.clone()
        };
        p.text(rect.center_top() + vec2(0.0, 66.0 + shift), Align2::CENTER_CENTER, name, FontId::proportional(14.5), Color32::from_gray(20));
        if thumbs {
            // Önizlemede IP ve grup tek satır
            let group = if c.group.is_empty() { String::new() } else { format!("  ·  {}", c.group) };
            p.text(rect.center_top() + vec2(0.0, 84.0 + shift), Align2::CENTER_CENTER, format!("{}{group}", c.ip), FontId::proportional(12.0), Color32::from_gray(100));
        } else {
            p.text(rect.center_top() + vec2(0.0, 84.0), Align2::CENTER_CENTER, &c.ip, FontId::proportional(12.0), Color32::from_gray(110));
            let group = if c.group.is_empty() { "Grup yok".to_string() } else { c.group.clone() };
            p.text(rect.center_top() + vec2(0.0, 100.0), Align2::CENTER_CENTER, group, FontId::proportional(12.0), Color32::from_gray(90));
        }
        let status: String = if status.chars().count() > 28 { status.chars().take(27).collect::<String>() + "…" } else { status };
        let status_y = if thumbs { 102.0 + shift } else { 118.0 };
        p.text(rect.center_top() + vec2(0.0, status_y), Align2::CENTER_CENTER, status, FontId::proportional(12.5), accent);
    }
    resp.on_hover_text(format!(
        "{}\nIP: {}\nSistem: {}\nSürüm: {}\nGrup: {}\n{}",
        c.hostname,
        c.ip,
        c.os,
        if c.version.is_empty() { "-" } else { &c.version },
        if c.group.is_empty() { "-" } else { &c.group },
        c.wake
    ))
}

/// Kart ipucundaki uyandırma satırı: MAC adresleri ve servisin ayar sonucu.
fn wake_info(nics: &[lab_common::wol::NetIface], status: &str) -> String {
    if nics.is_empty() {
        return "Uyandırma: MAC adresi bilinmiyor".into();
    }
    let macs: Vec<String> = nics.iter().map(|n| format!("{} ({})", n.mac, if n.wireless { "Wi-Fi" } else { "kablolu" })).collect();
    let mut t = format!("Uyandırma: {}", macs.join(", "));
    if !status.is_empty() {
        t.push_str(&format!("\nKartlarda uyandırma: {status}"));
    }
    t
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        ctx.request_repaint_after(Duration::from_secs(1));
        // Şifre sorulurken arayüz kapalıdır; ağ ve öğrenci bilgisayarları arka planda çalışmaya devam eder.
        if !self.login.show(ctx, &self.sh) {
            return;
        }
        if std::mem::take(&mut self.settings.password.lock_request) {
            self.settings.open = false;
            self.login.lock_now(&self.sh);
            return;
        }
        self.toolbar(ctx);
        self.status_bar(ctx);
        self.central(ctx);
        self.keys.show(ctx, &self.sh);
        self.school.show(ctx, &self.sh);
        self.ann.show(ctx, &self.sh);
        self.notif.show(ctx, &self.sh);
        self.settings.show(ctx, &self.sh);
        self.setup.show(ctx);
        self.drive.show(ctx, &self.sh);
        self.media.show(ctx, &self.sh);
        self.update.auto_check(ctx, &self.sh);
        self.update.show(ctx, &self.sh);
        self.control.show(ctx, &self.sh, &self.selected);
        if let Some(id) = self.control.desktop_request.take() {
            self.desktop.open_for(&self.sh, id);
        }
        self.desktop.show(ctx, &self.sh, &mut self.textures);
        self.client_update.show(ctx, &self.sh);
        {
            let mut s = lock(&self.sh);
            let thumbs = !s.data.hide_thumbs;
            s.sync_screens(self.desktop.active(), thumbs);
        }
        self.transfer.show(ctx, &self.sh, &self.selected);
        self.dialogs(ctx);
    }
}
