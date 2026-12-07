// Nested UI action scopes intentionally mirror enabled state and confirmation boundaries.
#![allow(clippy::collapsible_if)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
use eframe::egui::{self, Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};
use hearth_core::{Instance, Manifest, Settings, Version};
use std::{
    io::{BufRead, BufReader},
    path::PathBuf,
    sync::mpsc,
    time::{Duration, Instant},
};

const BG: Color32 = Color32::from_rgb(19, 23, 25);
const PANEL: Color32 = Color32::from_rgb(27, 32, 34);
const MUTED: Color32 = Color32::from_rgb(146, 157, 156);
const TEXT: Color32 = Color32::from_rgb(237, 235, 224);
enum Message {
    Manifest(Manifest),
    Accounts(Vec<hearth_auth::Session>),
    Status(String),
    Progress(usize, usize),
    Device(String, String),
    Log(String),
    Started,
    Exited(i32),
    Done,
    Instance(Instance),
    Deleted(String),
    /// The result of reading Prism's account list.
    Prism(Result<(PathBuf, hearth_auth::PrismAccounts), String>),
    /// A failure to show next to the action that caused it.
    Failure(String),
    /// Offer to delete a token file that was imported successfully.
    OfferDelete(PathBuf),
}
/// What an authentication worker was asked to do.
enum AuthAction {
    Hearth,
    Prism(hearth_auth::PrismAccount),
    TokenFile(PathBuf),
}
struct Hearth {
    root: PathBuf,
    settings: Settings,
    manifest: Manifest,
    accounts: Vec<hearth_auth::Session>,
    account: usize,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
    screen: usize,
    search: String,
    filter: usize,
    status: String,
    busy: bool,
    game: bool,
    progress: f32,
    logs: std::collections::VecDeque<String>,
    device: Option<(String, String)>,
    started: Instant,
    first: bool,
    trace: bool,
    smoke: bool,
    token_file: String,
    archive: String,
    notice: String,
    delete_candidate: Option<Instance>,
    status_error: bool,
    prism: Option<(PathBuf, hearth_auth::PrismAccounts)>,
    delete_offer: Option<PathBuf>,
}
fn send(tx: &mpsc::Sender<Message>, ctx: &egui::Context, m: Message) {
    let _ = tx.send(m);
    ctx.request_repaint();
}
impl Hearth {
    fn new(cc: &eframe::CreationContext<'_>, started: Instant, trace: bool) -> Self {
        let mut style = (*cc.egui_ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = PANEL;
        style.visuals.override_text_color = Some(TEXT);
        style.spacing.item_spacing = Vec2::new(12., 12.);
        style.spacing.button_padding = Vec2::new(14., 9.);
        cc.egui_ctx.set_style(style);
        let root = hearth_core::data_dir().unwrap_or_else(|_| PathBuf::from("hearth-data"));
        let settings = hearth_core::read_json(&root.join("settings.json")).unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        Self {
            root,
            settings,
            manifest: Manifest::default(),
            accounts: Vec::new(),
            account: 0,
            tx,
            rx,
            screen: 0,
            search: String::new(),
            filter: 0,
            status: "Ready when you are.".into(),
            busy: false,
            game: false,
            progress: 0.,
            logs: Default::default(),
            device: None,
            started,
            first: true,
            trace,
            smoke: std::env::args().any(|a| a == "--smoke-test"),
            token_file: String::new(),
            archive: String::new(),
            notice: String::new(),
            delete_candidate: None,
            status_error: false,
            prism: None,
            delete_offer: None,
        }
    }
    fn background(
        &self,
        work: impl FnOnce(mpsc::Sender<Message>, egui::Context) + Send + 'static,
        ctx: &egui::Context,
    ) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || work(tx, ctx));
    }
    fn persist(&self) {
        static WRITER: std::sync::OnceLock<mpsc::Sender<(PathBuf, Settings)>> =
            std::sync::OnceLock::new();
        let writer = WRITER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(PathBuf, Settings)>();
            std::thread::spawn(move || {
                for (path, settings) in rx {
                    if let Err(e) = hearth_core::write_json(&path, &settings) {
                        tracing::error!("Settings could not be saved: {e}");
                    }
                }
            });
            tx
        });
        let _ = writer.send((self.root.join("settings.json"), self.settings.clone()));
    }

    fn selected(&self) -> Option<&Instance> {
        self.settings
            .instances
            .iter()
            .find(|i| i.id == self.settings.selected)
    }
    /// The client ID and helper paths every sign-in, import and renewal uses.
    fn env(&self) -> hearth_auth::SignInEnv {
        let client = std::env::var("MSA_CLIENT_ID")
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| self.settings.client_id.clone());
        hearth_auth::SignInEnv::new(
            &self.settings.helper_java,
            &self.settings.helper_jar,
            &client,
            &self.root,
        )
    }
    fn auth(&mut self, action: AuthAction, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_error = false;
        self.status = match &action {
            AuthAction::Hearth => "Connecting your account…".into(),
            AuthAction::Prism(a) => format!("Importing {} from Prism…", a.name),
            AuthAction::TokenFile(_) => "Checking the token file…".into(),
        };
        let env = self.env();
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<(Option<String>, Option<PathBuf>)> {
                    let (session, notice, file) = match action {
                        AuthAction::Hearth => {
                            let command = env.helper.clone()?;
                            let session = hearth_auth::helper(
                                &command,
                                serde_json::json!({"command":"login","client_id":env.client_id}),
                                Duration::from_secs(360),
                                |e| match e {
                                    hearth_auth::Event::DeviceCode {
                                        verification_url,
                                        user_code,
                                    } => send(
                                        &tx,
                                        &ctx,
                                        Message::Device(verification_url, user_code),
                                    ),
                                    hearth_auth::Event::Progress { stage } => send(
                                        &tx,
                                        &ctx,
                                        Message::Status(format!("Signing in · {stage}")),
                                    ),
                                    _ => {}
                                },
                            )?;
                            (session, None, None)
                        }
                        AuthAction::Prism(account) => {
                            let imported = hearth_auth::import_prism_account(&account, &env)?;
                            (imported.session, imported.notice, None)
                        }
                        AuthAction::TokenFile(path) => {
                            let imported = hearth_auth::import_token_file(&path, &env)?;
                            (imported.session, imported.notice, Some(path))
                        }
                    };
                    hearth_auth::save(session)?;
                    send(&tx, &ctx, Message::Accounts(hearth_auth::load()?));
                    Ok((notice, file))
                })();
                match result {
                    Ok((notice, file)) => {
                        let text = match notice {
                            Some(n) => {
                                format!("Account connected and secured in your OS keychain. {n}")
                            }
                            None => "Account connected and secured in your OS keychain.".into(),
                        };
                        send(&tx, &ctx, Message::Status(text));
                        if let Some(path) = file {
                            send(&tx, &ctx, Message::OfferDelete(path));
                        }
                    }
                    Err(e) => send(&tx, &ctx, Message::Failure(format!("{e:#}"))),
                }
                send(&tx, &ctx, Message::Done);
            },
            ctx,
        );
    }
    /// Reads Prism's account list so the user can pick which account to import.
    fn load_prism(&mut self, ctx: &egui::Context) {
        if self.busy {
            return;
        }
        self.busy = true;
        self.status_error = false;
        self.status = "Looking for Prism accounts…".into();
        let root = self.root.clone();
        let configured = self.settings.prism_dir.clone();
        self.background(
            move |tx, ctx| {
                send(
                    &tx,
                    &ctx,
                    Message::Prism(hearth_auth::prism_accounts(&configured, &root)),
                );
                send(&tx, &ctx, Message::Done);
            },
            ctx,
        );
    }
    fn launch(&mut self, ctx: &egui::Context) {
        if self.busy || self.game {
            return;
        }
        let Some(instance) = self.selected().cloned() else {
            return;
        };
        let Some(session) = self.accounts.get(self.account).cloned() else {
            self.status = "Account Expired or missing. Connect an account that owns Minecraft: Java Edition first.".into();
            self.screen = 2;
            return;
        };
        if session.source == "mock" {
            self.status="Mock authentication is for UI development only. Connect a real owned account to play.".into();
            return;
        }
        let Some(entry) = self
            .manifest
            .versions
            .iter()
            .find(|v| v.id == instance.version)
            .cloned()
        else {
            self.status = "Choose a Minecraft version first.".into();
            self.screen = 1;
            return;
        };
        let root = self.root.clone();
        let java = self.settings.java.clone();
        let env = self.env();
        self.busy = true;
        self.progress = 0.;
        self.status = "Preparing your world…".into();
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<()> {
                    let session = match hearth_auth::refresh(&session, &env) {
                        Ok(s) => {
                            hearth_auth::save(s.clone())?;
                            s
                        }
                        Err(e) if session.valid() && hearth_auth::allows_cached_session(&e) => {
                            send(
                                &tx,
                                &ctx,
                                Message::Status(format!(
                                    "Could not renew your session: {e} Using your unexpired, verified session for this launch."
                                )),
                            );
                            session
                        }
                        Err(e) => anyhow::bail!("Account Expired or sign-in refused. {e}"),
                    };
                    let d = hearth_core::download::Downloader::new()?;
                    let version =
                        hearth_core::install::version(&d, &root, &entry).or_else(|_| {
                            hearth_core::read_json::<Version>(
                                &root.join("versions").join(&entry.id).join("installed.json"),
                            )
                        })?;
                    let progress = |n, total| send(&tx, &ctx, Message::Progress(n, total));
                    hearth_core::install::install(&d, &root, &version, &progress)?;
                    send(
                        &tx,
                        &ctx,
                        Message::Status("Preparing the right Java runtime…".into()),
                    );
                    let runtime =
                        hearth_core::install::java(&d, &root, &version, &java, &progress)?;
                    let mut child = hearth_core::launch::spawn(
                        &root,
                        &instance,
                        &version,
                        &runtime,
                        hearth_core::launch::Identity {
                            name: &session.name,
                            uuid: &session.uuid,
                            token: &session.access_token,
                        },
                    )?;
                    send(&tx, &ctx, Message::Started);
                    for pipe in [
                        child
                            .stdout
                            .take()
                            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
                        child
                            .stderr
                            .take()
                            .map(|p| Box::new(p) as Box<dyn std::io::Read + Send>),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let tx = tx.clone();
                        let ctx = ctx.clone();
                        let token = session.access_token.clone();
                        std::thread::spawn(move || {
                            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                                let clean = line.replace(&token, "[redacted]");
                                send(&tx, &ctx, Message::Log(clean));
                            }
                        });
                    }
                    let status = child.wait()?;
                    send(&tx, &ctx, Message::Exited(status.code().unwrap_or(-1)));
                    Ok(())
                })();
                if let Err(e) = result {
                    send(&tx, &ctx, Message::Failure(format!("{e:#}")));
                }
                send(&tx, &ctx, Message::Done);
            },
            ctx,
        );
    }
    fn header(ui: &mut egui::Ui, kicker: &str, title: &str, subtitle: &str) {
        ui.add_space(16.);
        ui.label(RichText::new(kicker).color(MUTED).size(11.).strong());
        ui.add_space(2.);
        ui.heading(RichText::new(title).size(30.));
        ui.label(RichText::new(subtitle).color(MUTED));
        ui.add_space(16.);
    }
    fn home(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "YOUR NEXT ADVENTURE",
            "A little closer to home.",
            "Your worlds, your way. Make yourself comfortable.",
        );
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 240.), egui::Sense::hover());
        let p = ui.painter();
        p.rect_filled(rect, 12., Color32::from_rgb(42, 62, 58));
        landscape(p, rect);
        p.text(
            rect.min + Vec2::new(26., 26.),
            egui::Align2::LEFT_TOP,
            "THE WORLD IS YOURS",
            egui::FontId::proportional(11.),
            Color32::from_rgb(205, 223, 204),
        );
        p.text(
            rect.min + Vec2::new(26., 55.),
            egui::Align2::LEFT_TOP,
            "One more block.\nOne more adventure.",
            egui::FontId::proportional(30.),
            TEXT,
        );
        p.text(
            rect.min + Vec2::new(26., 146.),
            egui::Align2::LEFT_TOP,
            "A familiar place. A fresh beginning.",
            egui::FontId::proportional(14.),
            Color32::from_rgb(195, 211, 197),
        );
        ui.add_space(22.);
        ui.horizontal(|ui| {
            ui.heading("Your instances");
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui.button("+ New instance").clicked() {
                    let n = self.settings.instances.len() + 1;
                    let id = format!("world-{}", hearth_auth::now());
                    self.settings.instances.push(Instance {
                        id: id.clone(),
                        name: format!("World {n}"),
                        ..Instance::default()
                    });
                    self.settings.selected = id;
                    self.persist();
                }
            });
        });
        ui.add_space(8.);
        let items = self.settings.instances.clone();
        for i in &items {
            let selected = i.id == self.settings.selected;
            egui::Frame::new()
                .fill(if selected {
                    Color32::from_rgb(45, 49, 43)
                } else {
                    PANEL
                })
                .stroke(Stroke::new(
                    1.0_f32,
                    if selected {
                        self.accent()
                    } else {
                        Color32::from_rgb(44, 51, 52)
                    },
                ))
                .corner_radius(10)
                .inner_margin(18.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(44.), egui::Sense::hover());
                        block(ui.painter(), r, Color32::from_rgb(109, 139, 94));
                        ui.vertical(|ui| {
                            if ui
                                .selectable_label(
                                    selected,
                                    RichText::new(&i.name).size(18.).strong(),
                                )
                                .clicked()
                            {
                                self.settings.selected = i.id.clone();
                                self.persist();
                            }
                            ui.label(
                                RichText::new(if i.version.is_empty() {
                                    "Choose a version".into()
                                } else {
                                    format!(
                                        "Vanilla  /  {}  /  {} GB RAM",
                                        i.version,
                                        i.ram_mb / 1024
                                    )
                                })
                                .size(12.)
                                .color(MUTED),
                            );
                        });
                    });
                });
            ui.add_space(8.);
        }
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    !self.busy && !self.game,
                    egui::Button::new("Clone selected"),
                )
                .clicked()
            {
                self.instance_action("clone", ctx);
            }
            if ui
                .add_enabled(
                    !self.busy && !self.game,
                    egui::Button::new("Export selected"),
                )
                .clicked()
            {
                self.instance_action("export", ctx);
            }
        });
        ui.add_space(10.);
        ui.horizontal(|ui| {
            ui.label(
                RichText::new("BUILT FOR QUIET EVENINGS & BIG IDEAS")
                    .size(10.)
                    .color(MUTED),
            );
        });
        if self.selected().is_some_and(|i| i.version.is_empty())
            && ui.button("Choose your first version →").clicked()
        {
            self.screen = 1;
        }
    }
    fn versions(&mut self, ui: &mut egui::Ui) {
        Self::header(
            ui,
            "FIND YOUR ERA",
            "Every world starts somewhere.",
            "Official releases, snapshots, and the versions you grew up with.",
        );
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search versions…")
                    .desired_width(200.),
            );
            for (n, label) in ["All", "Releases", "Snapshots", "Alpha / Beta"]
                .iter()
                .enumerate()
            {
                ui.selectable_value(&mut self.filter, n, *label);
            }
        });
        ui.add_space(12.);
        let versions: Vec<_> = self
            .manifest
            .versions
            .iter()
            .filter(|v| {
                v.id.to_lowercase().contains(&self.search.to_lowercase())
                    && match self.filter {
                        1 => v.kind == "release",
                        2 => v.kind == "snapshot",
                        3 => v.kind == "old_alpha" || v.kind == "old_beta",
                        _ => true,
                    }
            })
            .cloned()
            .collect();
        let current = self
            .selected()
            .map(|i| i.version.clone())
            .unwrap_or_default();
        egui::ScrollArea::vertical().show(ui,|ui|{if versions.is_empty(){ui.label("No versions yet. Connect to the internet and restart to load the official manifest.");}for v in versions{ui.horizontal(|ui|{let selected=current==v.id;if ui.selectable_label(selected,RichText::new(&v.id).size(17.)).clicked(){if let Some(i)=self.settings.instances.iter_mut().find(|i|i.id==self.settings.selected){i.version=v.id.clone();}self.persist();}ui.label(RichText::new(v.kind.replace('_'," ")).color(MUTED).size(12.));});ui.separator();}});
    }
    fn accounts_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "A PLACE OF YOUR OWN",
            "Bring your account.",
            "Minecraft: Java Edition ownership is required. Tokens stay in your OS keychain.",
        );
        let mut remove = None;
        for (n, a) in self.accounts.iter().enumerate() {
            ui.horizontal(|ui| {
                ui.selectable_value(
                    &mut self.account,
                    n,
                    RichText::new(&a.name).strong().size(19.),
                );
                ui.label(if a.valid() {
                    "Connected"
                } else {
                    "Account Expired"
                });
                ui.label(RichText::new(a.source_label()).color(MUTED).size(12.));
                if ui.small_button("Sign out").clicked() {
                    remove = Some(a.uuid.clone());
                }
            });
        }
        if let Some(uuid) = remove {
            self.background(
                move |tx, ctx| {
                    let r = hearth_auth::remove(&uuid).and_then(|_| hearth_auth::load());
                    match r {
                        Ok(a) => {
                            send(&tx, &ctx, Message::Accounts(a));
                            send(
                                &tx,
                                &ctx,
                                Message::Status(
                                    "Signed out. The account was removed from your OS keychain."
                                        .into(),
                                ),
                            );
                        }
                        Err(e) => send(&tx, &ctx, Message::Failure(e.to_string())),
                    }
                },
                ctx,
            );
        }
        ui.add_space(20.);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(!self.busy, egui::Button::new("Sign-in via Hearth"))
                .clicked()
            {
                self.auth(AuthAction::Hearth, ctx);
            }
            if ui
                .add_enabled(!self.busy, egui::Button::new("Import from Prism"))
                .clicked()
            {
                self.load_prism(ctx);
            }
        });
        ui.add_space(10.);
        ui.label(
            RichText::new(
                "Standalone sign-in needs your personal MSA Client ID, the sign-in helper and Java 17+. Configure them in Settings > Sign-in.",
            )
            .color(MUTED),
        );
        if let Some((path, list)) = self.prism.clone() {
            ui.add_space(14.);
            ui.label(RichText::new(format!("Prism accounts in {}", path.display())).color(MUTED));
            for account in &list.accounts {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(&account.name).strong());
                    if account.active {
                        ui.label(RichText::new("active in Prism").color(MUTED).size(12.));
                    }
                    if ui
                        .add_enabled(!self.busy, egui::Button::new("Import"))
                        .clicked()
                    {
                        self.auth(AuthAction::Prism(account.clone()), ctx);
                    }
                });
            }
            if ui.button("Close the Prism list").clicked() {
                self.prism = None;
            }
        }
        ui.add_space(18.);
        ui.label("Temporary token file import");
        ui.label(
            RichText::new(
                "Full path to a JSON file with a Minecraft access token (or a Prism accounts.json with one Microsoft account). The file is only read.",
            )
            .color(MUTED)
            .size(12.),
        );
        ui.text_edit_singleline(&mut self.token_file);
        if ui
            .add_enabled(
                !self.busy && !self.token_file.trim().is_empty(),
                egui::Button::new("Validate and import token file"),
            )
            .clicked()
        {
            self.auth(
                AuthAction::TokenFile(PathBuf::from(self.token_file.trim())),
                ctx,
            );
        }
        if !self.status.is_empty() {
            ui.add_space(12.);
            ui.label(RichText::new(&self.status).color(if self.status_error {
                Color32::from_rgb(232, 134, 122)
            } else {
                MUTED
            }));
        }
        if let Some((url, code)) = &self.device {
            ui.add_space(20.);
            ui.heading("Finish in your browser");
            ui.hyperlink_to("Open Microsoft sign-in", url);
            ui.label(RichText::new(code).size(28.).monospace());
            if ui.button("Copy code").clicked() {
                ctx.copy_text(code.clone());
            }
        }
    }
    fn instance_action(&mut self, action: &str, ctx: &egui::Context) {
        let Some(i) = self.selected().cloned() else {
            return;
        };
        self.busy = true;
        let root = self.root.clone();
        let action = action.to_owned();
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<()> {
                    if action == "clone" {
                        let i = hearth_core::instance::clone_instance(
                            &root,
                            &i,
                            &format!("copy-{}", hearth_auth::now()),
                        )?;
                        send(&tx, &ctx, Message::Instance(i));
                    } else {
                        let file = root.join("exports").join(format!(
                            "{}-{}.hearth.zip",
                            i.id,
                            hearth_auth::now()
                        ));
                        hearth_core::instance::export(&root, &i, &file)?;
                        send(
                            &tx,
                            &ctx,
                            Message::Status(format!("Exported to {}", file.display())),
                        );
                    }
                    Ok(())
                })();
                if let Err(e) = result {
                    send(&tx, &ctx, Message::Failure(e.to_string()));
                }
                send(&tx, &ctx, Message::Done);
            },
            ctx,
        );
    }
    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        Self::header(
            ui,
            "MAKE IT YOURS",
            "Small details. Big difference.",
            "Changes are saved locally. Your worlds stay isolated.",
        );
        let mut changed = false;
        egui::ScrollArea::vertical().show(ui,|ui| {
            ui.heading("Appearance");
            changed |= ui.checkbox(&mut self.settings.reduce_motion,"Reduce motion").changed();
            ui.horizontal(|ui| {
                ui.label("Accent");
                for c in [[237,165,89],[125,181,154],[143,160,219],[209,146,169]] {
                    if ui.add(egui::Button::new("   ").fill(Color32::from_rgb(c[0],c[1],c[2]))).clicked(){self.settings.accent=c;changed=true;}
                }
            });
            ui.add_space(12.);ui.heading("Sign-in");
            ui.label("Personal MSA Client ID (or set the MSA_CLIENT_ID environment variable)");
            changed |= ui.text_edit_singleline(&mut self.settings.client_id).changed();
            ui.label("Sign-in helper jar (empty uses the installed or bundled auth-helper.jar)");
            changed |= ui.text_edit_singleline(&mut self.settings.helper_jar).changed();
            ui.label("Sign-in helper Java 17+ executable (empty uses java from PATH)");
            changed |= ui.text_edit_singleline(&mut self.settings.helper_java).changed();
            ui.add_space(12.);ui.heading("Prism import");
            ui.label("Prism data folder (empty uses Prism's default folder)");
            changed |= ui.text_edit_singleline(&mut self.settings.prism_dir).changed();
            ui.add_space(12.);ui.heading("Java");
            ui.label("Optional full path to Java. Must match the game's Java requirement.");
            changed |= ui.text_edit_singleline(&mut self.settings.java).changed();
            ui.add_space(12.);ui.heading("Current instance");
            if let Some(i)=self.settings.instances.iter_mut().find(|i|i.id==self.settings.selected) {
                changed |= ui.text_edit_singleline(&mut i.name).changed();
                changed |= ui.add(egui::Slider::new(&mut i.ram_mb,512..=32768).text("RAM (MB)").step_by(512.)).changed();
                let mut args=i.jvm_args.join("\n");ui.label("JVM arguments (one per line)");
                if ui.text_edit_multiline(&mut args).changed(){i.jvm_args=args.lines().filter(|l|!l.is_empty()).map(String::from).collect();changed=true;}
            }
            ui.add_space(16.);ui.heading("Import a Hearth instance");
            ui.label("Full path to a .hearth.zip archive. Only import archives you trust: JVM arguments and mods can execute code.");
            ui.text_edit_singleline(&mut self.archive);
            if ui.add_enabled(!self.busy && !self.archive.trim().is_empty(),egui::Button::new("Import instance")).clicked() {
                let root=self.root.clone();let file=PathBuf::from(self.archive.trim());self.busy=true;
                self.background(move|tx,ctx| {
                    match hearth_core::instance::import(&root,&file,&format!("import-{}",hearth_auth::now())) {
                        Ok(i)=>send(&tx,&ctx,Message::Instance(i)),Err(e)=>send(&tx,&ctx,Message::Status(e.to_string()))
                    } send(&tx,&ctx,Message::Done);
                },ui.ctx());
            }
            ui.add_space(16.);
            ui.label(RichText::new(format!("Data directory: {}",self.root.display())).color(MUTED));
            ui.label("Hearth 0.1 · Independent software. Not affiliated with Mojang or Microsoft.");
        });
        if changed {
            self.persist();
        }
    }
    fn accent(&self) -> Color32 {
        let c = self.settings.accent;
        Color32::from_rgb(c[0], c[1], c[2])
    }
}
impl eframe::App for Hearth {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Message::Deleted(id) => {
                    self.settings.instances.retain(|i| i.id != id);
                    self.settings.selected = self
                        .settings
                        .instances
                        .first()
                        .map(|i| i.id.clone())
                        .unwrap_or_default();
                    self.persist();
                    self.status = "Instance deleted.".into();
                }
                Message::Instance(i) => {
                    self.settings.selected = i.id.clone();
                    self.settings.instances.push(i);
                    self.persist();
                    self.status = "Instance ready.".into();
                }
                Message::Manifest(m) => {
                    self.manifest = m;
                }
                Message::Accounts(a) => {
                    self.accounts = a;
                    #[cfg(feature = "mock-auth")]
                    if self.accounts.is_empty() {
                        self.accounts.push(hearth_auth::mock_session());
                    }
                    self.account = self.account.min(self.accounts.len().saturating_sub(1));
                }
                Message::Status(s) => {
                    self.status = s;
                    self.status_error = false;
                }
                Message::Failure(s) => {
                    self.status = s;
                    self.status_error = true;
                }
                Message::Prism(result) => match result {
                    Ok(found) => {
                        self.status = format!(
                            "Found {} Microsoft account(s) in Prism. Choose which to import.",
                            found.1.accounts.len()
                        );
                        self.prism = Some(found);
                    }
                    Err(e) => {
                        self.prism = None;
                        self.status = e;
                        self.status_error = true;
                    }
                },
                Message::OfferDelete(path) => self.delete_offer = Some(path),
                Message::Progress(n, total) => {
                    self.progress = n as f32 / total.max(1) as f32;
                    self.status = format!("Preparing files · {n} / {total}");
                }
                Message::Device(url, code) => self.device = Some((url, code)),
                Message::Done => {
                    self.busy = false;
                    self.device = None;
                }
                Message::Log(s) => {
                    if self.logs.len() >= 2000 {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(s);
                }
                Message::Started => {
                    self.game = true;
                    self.busy = false;
                    self.status = "Minecraft is running. Go make something wonderful.".into();
                }
                Message::Exited(code) => {
                    self.game = false;
                    self.status = if code == 0 {
                        "Welcome home.".into()
                    } else {
                        format!(
                            "Minecraft stopped (exit {code}). Check Console for details. A mod or Java incompatibility is a common cause."
                        )
                    };
                }
            }
        }
        if self.smoke {
            if self.started.elapsed() > Duration::from_secs(2) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        let accent = self.accent();
        egui::TopBottomPanel::bottom("launch_bar")
            .frame(egui::Frame::new().fill(PANEL).inner_margin(18.))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.label(
                            RichText::new(
                                self.selected()
                                    .map(|i| i.name.as_str())
                                    .unwrap_or("No instance"),
                            )
                            .strong(),
                        );
                        ui.add(
                            egui::Label::new(RichText::new(&self.status).color(MUTED).size(12.))
                                .wrap(),
                        );
                    });
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(
                                !self.busy && !self.game,
                                egui::Button::new(
                                    RichText::new(if self.game {
                                        "Playing"
                                    } else if self.busy {
                                        "Preparing…"
                                    } else {
                                        "▶   Let's play"
                                    })
                                    .strong()
                                    .size(17.)
                                    .color(BG),
                                )
                                .fill(accent)
                                .min_size(Vec2::new(160., 46.)),
                            )
                            .clicked()
                        {
                            self.launch(ctx);
                        }
                    });
                });
                if self.busy {
                    ui.add(
                        egui::ProgressBar::new(self.progress)
                            .fill(accent)
                            .animate(!self.settings.reduce_motion),
                    );
                }
            });
        egui::SidePanel::left("navigation")
            .resizable(false)
            .exact_width(185.)
            .frame(
                egui::Frame::new()
                    .fill(Color32::from_rgb(23, 28, 29))
                    .inner_margin(20.),
            )
            .show(ctx, |ui| {
                ui.add_space(14.);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(27.), egui::Sense::hover());
                    block(ui.painter(), r, accent);
                    ui.label(RichText::new("hearth").size(26.).strong());
                });
                ui.add_space(8.);
                ui.label(RichText::new("YOUR WORLDS LIVE HERE").size(9.).color(MUTED));
                ui.add_space(35.);
                for (n, label) in [
                    "⌂   Home",
                    "▦   Versions",
                    "◎   Accounts",
                    "≡   Console",
                    "⚙   Settings",
                ]
                .iter()
                .enumerate()
                {
                    let active = self.screen == n;
                    let response = ui.add_sized(
                        [145., 42.],
                        egui::Button::new(
                            RichText::new(*label)
                                .color(if active { accent } else { MUTED })
                                .size(15.),
                        )
                        .fill(if active {
                            Color32::from_rgb(49, 48, 39)
                        } else {
                            Color32::TRANSPARENT
                        })
                        .corner_radius(8),
                    );
                    if response.clicked() {
                        self.screen = n;
                    }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    ui.label(
                        RichText::new("INDEPENDENT. PERSONAL.")
                            .size(9.)
                            .color(MUTED),
                    );
                    ui.label(
                        RichText::new("A good place to begin.")
                            .size(12.)
                            .color(MUTED),
                    );
                });
            });
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(28.))
            .show(ctx, |ui| match self.screen {
                0 => {
                    egui::ScrollArea::vertical().show(ui, |ui| self.home(ui, ctx));
                }
                1 => self.versions(ui),
                2 => self.accounts_ui(ui, ctx),
                3 => {
                    Self::header(
                        ui,
                        "BEHIND THE BLOCKS",
                        "Live console",
                        "Game output stays in memory. Access tokens are redacted.",
                    );
                    if ui.button("Clear console").clicked() {
                        self.logs.clear();
                    }
                    egui::ScrollArea::vertical()
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            for line in &self.logs {
                                ui.label(RichText::new(line).monospace().size(11.));
                            }
                        });
                }
                _ => self.settings_ui(ui),
            });
        if let Some(i) = self.delete_candidate.clone() {
            egui::Window::new("Permanently delete instance?").collapsible(false).resizable(false).show(ctx,|ui| {
                ui.label(format!("Delete {} and ALL its worlds, screenshots and settings? This cannot be undone. Export a backup first.",i.name));
                ui.horizontal(|ui| {
                    if ui.button("Keep instance").clicked(){self.delete_candidate=None;}
                    if ui.button("Delete permanently").clicked() {
                        let root=self.root.clone();let instance=i.clone();self.busy=true;self.delete_candidate=None;
                        self.background(move|tx,ctx| {
                            match hearth_core::instance::delete(&root,&instance) {
                                Ok(())=>send(&tx,&ctx,Message::Deleted(instance.id)),Err(e)=>send(&tx,&ctx,Message::Status(e.to_string()))
                            }send(&tx,&ctx,Message::Done);
                        },ctx);
                    }
                });
            });
        }
        if let Some(path) = self.delete_offer.clone() {
            egui::Window::new("Token file imported")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label(format!(
                        "{} was imported and is no longer needed. Delete the file from disk?",
                        path.display()
                    ));
                    ui.horizontal(|ui| {
                        if ui.button("Keep the file").clicked() {
                            self.delete_offer = None;
                        }
                        if ui.button("Delete the file").clicked() {
                            self.delete_offer = None;
                            self.background(
                                move |tx, ctx| match std::fs::remove_file(&path) {
                                    Ok(()) => send(
                                        &tx,
                                        &ctx,
                                        Message::Status(format!("Deleted {}.", path.display())),
                                    ),
                                    Err(_) => send(
                                        &tx,
                                        &ctx,
                                        Message::Failure(format!(
                                            "{} could not be deleted. Delete it yourself if you no longer need it.",
                                            path.display()
                                        )),
                                    ),
                                },
                                ctx,
                            );
                        }
                    });
                });
        }
        if !self.notice.is_empty() {
            egui::Window::new("Notice").show(ctx, |ui| {
                ui.label(&self.notice);
                if ui.button("Dismiss").clicked() {
                    self.notice.clear();
                }
            });
        }
        if self.first {
            self.first = false;
            ctx.send_viewport_cmd(egui::ViewportCommand::Visible(true));
            if self.trace {
                tracing::info!(
                    stage = "first_frame_submitted",
                    ms = self.started.elapsed().as_secs_f64() * 1000.,
                    "startup"
                );
            }
            if self.smoke {
                return;
            }
            // Runs only after the first frame has been built. No runtime, scans or keychain on startup.
            let root = self.root.clone();
            self.background(
                move |tx, ctx| {
                    match hearth_auth::load() {
                        Ok(a) => send(&tx, &ctx, Message::Accounts(a)),
                        Err(_) => send(
                            &tx,
                            &ctx,
                            Message::Status(
                                "OS keychain unavailable. Unlock it before connecting an account."
                                    .into(),
                            ),
                        ),
                    }
                    if let Ok(d) = hearth_core::download::Downloader::new() {
                        match hearth_core::install::manifest(&d, &root) {
                            Ok(m) => send(&tx, &ctx, Message::Manifest(m)),
                            Err(e) => send(&tx, &ctx, Message::Status(e.to_string())),
                        }
                    }
                },
                ctx,
            );
        }
    }
}
fn block(p: &egui::Painter, r: Rect, c: Color32) {
    let x = r.left();
    let y = r.top();
    let s = r.width();
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(x + s * 0.5, y),
            Pos2::new(x + s, y + s * 0.25),
            Pos2::new(x + s * 0.5, y + s * 0.5),
            Pos2::new(x, y + s * 0.25),
        ],
        c,
        Stroke::NONE,
    ));
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(x, y + s * 0.25),
            Pos2::new(x + s * 0.5, y + s * 0.5),
            Pos2::new(x + s * 0.5, y + s),
            Pos2::new(x, y + s * 0.75),
        ],
        c.gamma_multiply(0.65),
        Stroke::NONE,
    ));
    p.add(egui::Shape::convex_polygon(
        vec![
            Pos2::new(x + s * 0.5, y + s * 0.5),
            Pos2::new(x + s, y + s * 0.25),
            Pos2::new(x + s, y + s * 0.75),
            Pos2::new(x + s * 0.5, y + s),
        ],
        c.gamma_multiply(0.45),
        Stroke::NONE,
    ));
}
fn landscape(p: &egui::Painter, r: Rect) {
    let p = p.with_clip_rect(r);
    let base = r.right() - 245.;
    for (layer, color) in [
        Color32::from_rgb(66, 90, 75),
        Color32::from_rgb(58, 80, 64),
        Color32::from_rgb(46, 67, 54),
        Color32::from_rgb(35, 53, 45),
    ]
    .into_iter()
    .enumerate()
    {
        for x in 0..18 {
            let height = (((x * 7 + layer * 11) % 13) as f32) * 5. + layer as f32 * 24.;
            let left = base + x as f32 * 24.;
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(left, r.bottom() - height - 40.),
                    Pos2::new(left + 24., r.bottom()),
                ),
                CornerRadius::ZERO,
                color,
            );
        }
    }
    p.rect_filled(
        Rect::from_min_size(Pos2::new(r.right() - 90., r.top() + 30.), Vec2::splat(34.)),
        0.,
        Color32::from_rgb(211, 179, 119),
    );
    for n in 0..10 {
        let pos = Pos2::new(
            base + ((n * 43) % 240) as f32,
            r.bottom() - ((n * 23) % 85) as f32 - 20.,
        );
        p.rect_filled(
            Rect::from_min_size(pos, Vec2::splat(3.)),
            0.,
            Color32::from_rgb(155, 169, 104),
        );
    }
}
fn main() -> eframe::Result {
    let started = Instant::now();
    tracing_subscriber::fmt()
        .with_target(false)
        .with_env_filter(
            tracing_subscriber::EnvFilter::from_default_env()
                .add_directive(tracing::Level::INFO.into()),
        )
        .init();
    let trace = std::env::args().any(|a| a == "--trace-startup");
    let options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow,
        viewport: egui::ViewportBuilder::default()
            .with_title("Hearth · Your worlds live here")
            .with_inner_size([1100., 760.])
            .with_min_inner_size([850., 620.])
            .with_visible(false),
        ..Default::default()
    };
    eframe::run_native(
        "Hearth",
        options,
        Box::new(move |cc| Ok(Box::new(Hearth::new(cc, started, trace)))),
    )
}
