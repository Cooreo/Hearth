// Nested UI action scopes intentionally mirror enabled state and confirmation boundaries.
#![allow(clippy::collapsible_if)]
pub use eframe::egui;
use egui::{Color32, CornerRadius, Pos2, Rect, RichText, Stroke, Vec2};
use hearth_core::{Instance, Manifest, Settings, VersionEntry};
use std::{
    collections::{HashMap, HashSet},
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    sync::mpsc,
    time::{Duration, Instant},
};

const BG: Color32 = Color32::from_rgb(19, 23, 25);
const SIDEBAR: Color32 = Color32::from_rgb(23, 28, 29);
const PANEL: Color32 = Color32::from_rgb(27, 32, 34);
const RAISED: Color32 = Color32::from_rgb(38, 44, 45);
const SELECTED: Color32 = Color32::from_rgb(45, 49, 43);
const LINE: Color32 = Color32::from_rgb(52, 60, 61);
const MUTED: Color32 = Color32::from_rgb(146, 157, 156);
const DIM: Color32 = Color32::from_rgb(96, 105, 104);
const TEXT: Color32 = Color32::from_rgb(237, 235, 224);
const GOOD: Color32 = Color32::from_rgb(125, 181, 154);
const BAD: Color32 = Color32::from_rgb(232, 134, 122);
const WARN: Color32 = Color32::from_rgb(237, 165, 89);
const ACCENTS: [[u8; 3]; 4] = [
    [237, 165, 89],
    [125, 181, 154],
    [143, 160, 219],
    [209, 146, 169],
];

const LOADING_VERSIONS: &str = "Loading the official version list…";
const PICKER_OPEN: &str = "A file picker is already open";

// Records layout rects for the headless layout tests. A no-op outside tests.
#[cfg(test)]
thread_local! {
    static LAYOUT_PROBE: std::cell::RefCell<Vec<(&'static str, Rect)>> =
        const { std::cell::RefCell::new(Vec::new()) };
}
#[cfg(not(test))]
fn probe(_tag: &'static str, _rect: Rect) {}
#[cfg(test)]
fn probe(tag: &'static str, rect: Rect) {
    LAYOUT_PROBE.with(|p| p.borrow_mut().push((tag, rect)));
}
#[cfg(test)]
fn take_probe() -> Vec<(&'static str, Rect)> {
    LAYOUT_PROBE.with(|p| std::mem::take(&mut *p.borrow_mut()))
}

const HOME: usize = 0;
const VERSIONS: usize = 1;
const ACCOUNTS: usize = 2;
const CONSOLE: usize = 3;
const SETTINGS: usize = 4;

enum Message {
    Manifest(Manifest),
    /// The ids of every version installed under the data folder.
    Installed(HashSet<String>),
    Accounts(Vec<hearth_auth::Session>),
    Status(String),
    Progress(usize, usize),
    Device(String, String),
    Log(String),
    /// The game process started; carries its log file path.
    Started(PathBuf),
    Exited(i32),
    Done,
    ModsSearched(Vec<hearth_core::modrinth::SearchHit>),
    ModsPlan(hearth_core::modrinth::InstallPlan),
    ModsRefreshed(Vec<hearth_core::modrinth::InstalledRecord>),
    ModsFinished,
    Instance(Instance),
    Deleted(String),
    /// The result of reading Prism's account list.
    Prism(Result<(PathBuf, hearth_auth::PrismAccounts), String>),
    /// A failure to show next to the action that caused it.
    Failure(String),
    /// Offer to delete a token file that was imported successfully.
    OfferDelete(PathBuf),
    /// The path a file picker returned, or `None` when it was cancelled.
    Picked(Pick, Option<PathBuf>),
    /// The outcome of a Validate button.
    Checked(Check, Result<String, String>),
}
/// What an authentication worker was asked to do.
enum AuthAction {
    Hearth,
    Prism(hearth_auth::PrismAccount),
    TokenFile(PathBuf),
}
/// What a file picker was opened for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Pick {
    PrismFolder,
    TokenFile,
    HelperJar,
    HelperJava,
    GameJava,
    Archive,
}
/// What a Validate button checks.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Check {
    SignIn,
    Prism,
    GameJava,
}
impl Check {
    fn slot(self) -> usize {
        self as usize
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum InstanceAction {
    Clone,
    Export,
}
/// What the "New instance" dialog collects. Nothing is created until the
/// user confirms; cancelling simply drops this.
struct NewInstanceForm {
    name: String,
    version: String,
    ram_mb: u32,
    loader: String,
    show_prerelease: bool,
}
impl NewInstanceForm {
    fn can_create(&self) -> bool {
        !self.version.is_empty() && !self.name.trim().is_empty()
    }
}
/// What the "Change version" dialog collects for one existing instance.
struct ChangeVersionForm {
    instance_id: String,
    version: String,
    show_prerelease: bool,
}
impl ChangeVersionForm {
    fn can_apply(&self) -> bool {
        !self.version.is_empty()
    }
}
pub struct Hearth {
    root: PathBuf,
    settings: Settings,
    manifest: Manifest,
    installed: HashSet<String>,
    accounts: Vec<hearth_auth::Session>,
    account: usize,
    tx: mpsc::Sender<Message>,
    rx: mpsc::Receiver<Message>,
    pub screen: usize,
    search: String,
    filter: usize,
    status: String,
    busy: bool,
    loading: bool,
    game: bool,
    game_log: Option<PathBuf>,
    game_exit: Option<i32>,
    launch_stage: String,
    game_since: Option<Instant>,
    game_instance: Option<String>,
    worlds_for: Option<String>,
    world_list: Vec<hearth_core::instance::World>,
    icon_textures: HashMap<PathBuf, egui::TextureHandle>,
    mods_packs: bool,
    mod_query: String,
    search_hits: Vec<hearth_core::modrinth::SearchHit>,
    mods_busy: bool,
    install_plan: Option<hearth_core::modrinth::InstallPlan>,
    installed_records: Vec<hearth_core::modrinth::InstalledRecord>,
    remove_file: Option<(String, String)>,
    progress: f32,
    logs: std::collections::VecDeque<String>,
    device: Option<(String, String)>,
    started: Instant,
    first: bool,
    trace: bool,
    smoke: bool,
    token_file: String,
    archive: String,
    delete_candidate: Option<Instance>,
    status_error: bool,
    prism: Option<(PathBuf, hearth_auth::PrismAccounts)>,
    delete_offer: Option<PathBuf>,
    checks: [Option<Result<String, String>>; 3],
    checking: [bool; 3],
    picking: bool,
    new_instance: Option<NewInstanceForm>,
    change_version: Option<ChangeVersionForm>,
}
fn send(tx: &mpsc::Sender<Message>, ctx: &egui::Context, m: Message) {
    let _ = tx.send(m);
    ctx.request_repaint();
}
impl Hearth {
    pub fn new(cc: &eframe::CreationContext<'_>, started: Instant, trace: bool) -> Self {
        Self::new_in(
            cc.egui_ctx.clone(),
            hearth_core::data_dir().unwrap_or_else(|_| PathBuf::from("hearth-data")),
            started,
            trace,
        )
    }
    pub fn new_in(ctx: egui::Context, root: PathBuf, started: Instant, trace: bool) -> Self {
        let mut style = (*ctx.style()).clone();
        style.visuals = egui::Visuals::dark();
        style.visuals.panel_fill = BG;
        style.visuals.window_fill = PANEL;
        style.visuals.extreme_bg_color = Color32::from_rgb(30, 35, 36);
        style.visuals.override_text_color = Some(TEXT);
        style.visuals.selection.bg_fill = Color32::from_rgb(62, 74, 68);
        for state in [
            &mut style.visuals.widgets.inactive,
            &mut style.visuals.widgets.hovered,
            &mut style.visuals.widgets.active,
            &mut style.visuals.widgets.noninteractive,
        ] {
            state.weak_bg_fill = RAISED;
            state.bg_stroke = Stroke::new(1_f32, LINE);
            state.corner_radius = CornerRadius::same(6);
        }
        style.spacing.item_spacing = Vec2::new(12., 12.);
        style.spacing.button_padding = Vec2::new(14., 9.);
        // Solid scroll bars stay visible, so long lists are obviously scrollable.
        style.spacing.scroll.floating = false;
        style.spacing.scroll.bar_width = 10.;
        ctx.set_style(style);
        let settings: Settings =
            hearth_core::read_json(&root.join("settings.json")).unwrap_or_default();
        Self::apply_motion(&ctx, settings.reduce_motion);
        let (tx, rx) = mpsc::channel();
        Self {
            root,
            settings,
            manifest: Manifest::default(),
            installed: HashSet::new(),
            accounts: Vec::new(),
            account: 0,
            tx,
            rx,
            screen: HOME,
            search: String::new(),
            filter: 0,
            status: "Ready when you are.".into(),
            busy: false,
            loading: false,
            game: false,
            game_log: None,
            game_exit: None,
            launch_stage: String::new(),
            game_since: None,
            game_instance: None,
            worlds_for: None,
            world_list: Vec::new(),
            icon_textures: HashMap::new(),
            mods_packs: false,
            mod_query: String::new(),
            search_hits: Vec::new(),
            mods_busy: false,
            install_plan: None,
            installed_records: Vec::new(),
            remove_file: None,
            progress: 0.,
            logs: Default::default(),
            device: None,
            started,
            first: true,
            trace,
            smoke: std::env::args().any(|a| a == "--smoke-test"),
            token_file: String::new(),
            archive: String::new(),
            delete_candidate: None,
            status_error: false,
            prism: None,
            delete_offer: None,
            checks: Default::default(),
            checking: [false; 3],
            picking: false,
            new_instance: None,
            change_version: None,
        }
    }
    /// Turns interface animation and smooth scrolling on or off.
    fn apply_motion(ctx: &egui::Context, reduce: bool) {
        ctx.style_mut(|style| {
            style.animation_time = if reduce { 0. } else { 6. / 60. };
            style.scroll_animation = if reduce {
                egui::style::ScrollAnimation::none()
            } else {
                egui::style::ScrollAnimation::default()
            };
        });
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
    fn accent(&self) -> Color32 {
        let c = self.settings.accent;
        Color32::from_rgb(c[0], c[1], c[2])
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
    /// Why the selected instance cannot be launched yet, and the screen that fixes it.
    fn blocker(&self) -> Option<(&'static str, usize)> {
        let Some(instance) = self.selected() else {
            return Some(("Create an instance first", HOME));
        };
        if instance.version.is_empty() {
            return Some(("Choose a version first", VERSIONS));
        }
        if self.manifest.versions.is_empty() {
            return Some(("The version list has not loaded yet", VERSIONS));
        }
        if !self
            .manifest
            .versions
            .iter()
            .any(|v| v.id == instance.version)
        {
            return Some(("Choose a version from the official list", VERSIONS));
        }
        let Some(session) = self.accounts.get(self.account) else {
            return Some(("Connect an account first", ACCOUNTS));
        };
        if session.source == "mock" {
            return Some(("Connect a real account that owns Minecraft", ACCOUNTS));
        }
        if !session.valid() {
            return Some(("Reconnect your account", ACCOUNTS));
        }
        None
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
    /// Downloads the official version list, and notes which versions are installed.
    fn load_manifest(&mut self, ctx: &egui::Context) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.status_error = false;
        self.status = LOADING_VERSIONS.into();
        let root = self.root.clone();
        self.background(
            move |tx, ctx| {
                send(&tx, &ctx, Message::Installed(installed_versions(&root)));
                match hearth_core::download::Downloader::new()
                    .and_then(|d| hearth_core::install::manifest(&d, &root))
                {
                    Ok(m) => send(&tx, &ctx, Message::Manifest(m)),
                    Err(e) => send(&tx, &ctx, Message::Failure(e.to_string())),
                }
                send(&tx, &ctx, Message::Done);
            },
            ctx,
        );
    }
    /// Opens the "New instance" dialog, defaulting to the latest stable
    /// release once the version list is available.
    fn open_new_instance(&mut self, ctx: &egui::Context) {
        self.new_instance = Some(NewInstanceForm {
            name: next_world_name(&self.settings.instances),
            version: latest_stable(&self.manifest).unwrap_or_default(),
            ram_mb: 4096,
            loader: "vanilla".into(),
            show_prerelease: false,
        });
        if self.manifest.versions.is_empty() && !self.loading {
            self.load_manifest(ctx);
        }
    }
    fn create_from_form(&mut self, form: &NewInstanceForm) {
        let mut id = format!("world-{}", hearth_auth::now());
        let base = id.clone();
        let mut n = 2;
        while self.settings.instances.iter().any(|i| i.id == id) {
            id = format!("{base}-{n}");
            n += 1;
        }
        let name = form.name.trim().to_owned();
        self.settings.instances.push(Instance {
            id: id.clone(),
            name: name.clone(),
            version: form.version.clone(),
            ram_mb: form.ram_mb.clamp(512, 32768),
            loader: form.loader.clone(),
            ..Instance::default()
        });
        self.settings.selected = id;
        self.persist();
        self.status_error = false;
        self.status = format!("{name} is ready.");
    }
    /// Opens the "Change version" dialog for the selected instance, including
    /// instances that have no version yet.
    fn open_change_version(&mut self, ctx: &egui::Context) {
        let Some(instance) = self.selected().cloned() else {
            return;
        };
        let version = if instance.version.is_empty() {
            latest_stable(&self.manifest).unwrap_or_default()
        } else {
            instance.version.clone()
        };
        self.change_version = Some(ChangeVersionForm {
            instance_id: instance.id,
            version,
            show_prerelease: false,
        });
        if self.manifest.versions.is_empty() && !self.loading {
            self.load_manifest(ctx);
        }
    }
    fn apply_change_version(&mut self, form: &ChangeVersionForm) {
        let mut chosen: Option<String> = None;
        if let Some(i) = self
            .settings
            .instances
            .iter_mut()
            .find(|i| i.id == form.instance_id)
        {
            i.version = form.version.clone();
            chosen = Some(i.name.clone());
        }
        if let Some(name) = chosen {
            self.status_error = false;
            self.status = format!("{name} now uses {}.", form.version);
            self.persist();
        }
    }
    /// Runs a Validate button's checks off the UI thread and reports the outcome inline.
    fn check(&mut self, what: Check, ctx: &egui::Context) {
        let slot = what.slot();
        if self.checking[slot] {
            return;
        }
        self.checking[slot] = true;
        self.checks[slot] = None;
        let env = self.env();
        let root = self.root.clone();
        let prism = self.settings.prism_dir.clone();
        let java = self.settings.java.clone();
        self.background(
            move |tx, ctx| {
                let result = match what {
                    Check::SignIn => check_sign_in(&env),
                    Check::Prism => check_prism(&prism, &root),
                    Check::GameJava => check_game_java(&java),
                };
                send(&tx, &ctx, Message::Checked(what, result));
            },
            ctx,
        );
    }
    /// Opens the system file picker. The dialog's future is created on the UI thread, as
    /// rfd recommends for macOS, and awaited on a worker so the window keeps painting.
    fn pick(&mut self, what: Pick, ctx: &egui::Context) {
        if self.picking {
            return;
        }
        let current = match what {
            Pick::PrismFolder => &self.settings.prism_dir,
            Pick::TokenFile => &self.token_file,
            Pick::HelperJar => &self.settings.helper_jar,
            Pick::HelperJava => &self.settings.helper_java,
            Pick::GameJava => &self.settings.java,
            Pick::Archive => &self.archive,
        };
        let mut dialog = rfd::AsyncFileDialog::new().set_title(match what {
            Pick::PrismFolder => "Choose Prism's data folder",
            Pick::TokenFile => "Choose a token file",
            Pick::HelperJar => "Choose the sign-in helper jar",
            Pick::HelperJava => "Choose the Java executable for the sign-in helper",
            Pick::GameJava => "Choose the Java executable for Minecraft",
            Pick::Archive => "Choose a Hearth archive",
        });
        if let Some(dir) = start_dir(current) {
            dialog = dialog.set_directory(dir);
        }
        match what {
            Pick::TokenFile => dialog = dialog.add_filter("JSON files", &["json"]),
            Pick::HelperJar => dialog = dialog.add_filter("Java archives", &["jar"]),
            Pick::Archive => dialog = dialog.add_filter("Hearth archives", &["zip"]),
            Pick::PrismFolder | Pick::HelperJava | Pick::GameJava => {}
        };
        self.picking = true;
        match what {
            Pick::PrismFolder => {
                let future = dialog.pick_folder();
                self.background(
                    move |tx, ctx| finish_pick(what, block_on(future), &tx, &ctx),
                    ctx,
                );
            }
            _ => {
                let future = dialog.pick_file();
                self.background(
                    move |tx, ctx| finish_pick(what, block_on(future), &tx, &ctx),
                    ctx,
                );
            }
        }
    }
    /// Adds the finished session's length to the launched instance's play
    /// time. Called when the game exits (cleanly or crashing) and when a
    /// launch fails after the process started.
    fn record_play_time(&mut self) {
        let Some(since) = self.game_since.take() else {
            return;
        };
        let secs = since.elapsed().as_secs();
        let id = self
            .game_instance
            .take()
            .or_else(|| self.selected().map(|i| i.id.clone()));
        if secs > 0
            && let Some(id) = id
            && let Some(instance) = self.settings.instances.iter_mut().find(|i| i.id == id)
        {
            instance.play_seconds = instance.play_seconds.saturating_add(secs);
            self.persist();
        }
    }
    fn launch(&mut self, ctx: &egui::Context) {
        self.launch_with(ctx, None);
    }
    /// Opens the world list for an instance, scanning its saves folder.
    fn open_worlds(&mut self, instance_id: &str) {
        self.worlds_for = Some(instance_id.to_owned());
        self.refresh_worlds();
        self.refresh_mods();
    }
    fn instance_dir(&self, id: &str) -> PathBuf {
        self.root.join("instances").join(id)
    }
    fn refresh_mods(&mut self) {
        let Some(id) = self.worlds_for.clone() else {
            return;
        };
        self.installed_records = hearth_core::modrinth::load_records(&self.instance_dir(&id));
    }
    /// The loader to search mods for, or None for vanilla instances.
    fn instance_loader(instance: &Instance) -> Option<String> {
        let loader = instance.loader.trim().to_lowercase();
        if loader.is_empty() || loader == "vanilla" {
            None
        } else {
            Some(loader)
        }
    }
    fn search_mods(&mut self, ctx: &egui::Context) {
        if self.mods_busy {
            return;
        }
        let Some(instance) = self
            .settings
            .instances
            .iter()
            .find(|i| Some(&i.id) == self.worlds_for.as_ref())
            .cloned()
        else {
            return;
        };
        let kind = if self.mods_packs {
            "resourcepack"
        } else {
            "mod"
        };
        let loader = Self::instance_loader(&instance);
        let query = self.mod_query.clone();
        let version = instance.version.clone();
        self.mods_busy = true;
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<Vec<hearth_core::modrinth::SearchHit>> {
                    let client = hearth_core::modrinth::client()?;
                    hearth_core::modrinth::search(
                        &client,
                        hearth_core::modrinth::BASE,
                        &query,
                        kind,
                        &version,
                        loader.as_deref(),
                        0,
                    )
                })();
                match result {
                    Ok(hits) => send(&tx, &ctx, Message::ModsSearched(hits)),
                    Err(e) => send(&tx, &ctx, Message::Failure(format!("{e:#}"))),
                }
                send(&tx, &ctx, Message::ModsFinished);
            },
            ctx,
        );
    }
    fn plan_mod_install(&mut self, ctx: &egui::Context, hit: &hearth_core::modrinth::SearchHit) {
        if self.mods_busy {
            return;
        }
        let Some(instance) = self
            .settings
            .instances
            .iter()
            .find(|i| Some(&i.id) == self.worlds_for.as_ref())
            .cloned()
        else {
            return;
        };
        let kind = if self.mods_packs {
            "resourcepack"
        } else {
            "mod"
        };
        let loader = Self::instance_loader(&instance);
        let installed: Vec<String> = self
            .installed_records
            .iter()
            .map(|r| r.project_id.clone())
            .collect();
        let project_id = hit.project_id.clone();
        let slug = hit.slug.clone();
        let title = hit.title.clone();
        let version = instance.version.clone();
        self.mods_busy = true;
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<hearth_core::modrinth::InstallPlan> {
                    let client = hearth_core::modrinth::client()?;
                    hearth_core::modrinth::plan_install(
                        &client,
                        hearth_core::modrinth::BASE,
                        &project_id,
                        &slug,
                        &title,
                        kind,
                        &version,
                        loader.as_deref(),
                        &installed,
                    )
                })();
                match result {
                    Ok(plan) => send(&tx, &ctx, Message::ModsPlan(plan)),
                    Err(e) => send(&tx, &ctx, Message::Failure(format!("{e:#}"))),
                }
                send(&tx, &ctx, Message::ModsFinished);
            },
            ctx,
        );
    }
    fn confirm_mod_install(&mut self, ctx: &egui::Context) {
        let Some(plan) = self.install_plan.take() else {
            return;
        };
        let Some(id) = self.worlds_for.clone() else {
            return;
        };
        let dir = self.instance_dir(&id);
        self.mods_busy = true;
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<String> {
                    let client = hearth_core::modrinth::client()?;
                    let mut records = hearth_core::modrinth::load_records(&dir);
                    let mut names = Vec::new();
                    for planned in &plan.files {
                        let dest_dir = hearth_core::modrinth::kind_dir(&dir, &planned.kind);
                        hearth_core::modrinth::install_file(
                            &client,
                            &planned.file,
                            &planned.file.hashes,
                            &dest_dir,
                        )?;
                        hearth_core::modrinth::upsert_record(
                            &mut records,
                            hearth_core::modrinth::InstalledRecord {
                                project_id: planned.project_id.clone(),
                                slug: planned.slug.clone(),
                                title: planned.title.clone(),
                                version_id: planned.version_id.clone(),
                                file_name: planned.file.filename.clone(),
                                kind: planned.kind.clone(),
                            },
                        );
                        hearth_core::modrinth::save_records(&dir, &records)?;
                        names.push(planned.title.clone());
                    }
                    Ok(names.join(", "))
                })();
                match result {
                    Ok(names) => {
                        send(&tx, &ctx, Message::Status(format!("Installed {names}.")));
                        send(
                            &tx,
                            &ctx,
                            Message::ModsRefreshed(hearth_core::modrinth::load_records(&dir)),
                        );
                    }
                    Err(e) => send(&tx, &ctx, Message::Failure(format!("{e:#}"))),
                }
                send(&tx, &ctx, Message::ModsFinished);
            },
            ctx,
        );
    }
    fn remove_mod_file(&mut self, ctx: &egui::Context) {
        let Some((kind, file_name)) = self.remove_file.take() else {
            return;
        };
        let Some(id) = self.worlds_for.clone() else {
            return;
        };
        let dir = self.instance_dir(&id);
        self.mods_busy = true;
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<()> {
                    let path = hearth_core::modrinth::kind_dir(&dir, &kind).join(&file_name);
                    if path.is_file() {
                        std::fs::remove_file(&path)?;
                    }
                    let mut records = hearth_core::modrinth::load_records(&dir);
                    records.retain(|r| r.file_name != file_name);
                    hearth_core::modrinth::save_records(&dir, &records)
                })();
                match result {
                    Ok(()) => {
                        send(&tx, &ctx, Message::Status(format!("Removed {file_name}.")));
                        send(
                            &tx,
                            &ctx,
                            Message::ModsRefreshed(hearth_core::modrinth::load_records(&dir)),
                        );
                    }
                    Err(e) => send(&tx, &ctx, Message::Failure(format!("{e:#}"))),
                }
                send(&tx, &ctx, Message::ModsFinished);
            },
            ctx,
        );
    }
    fn refresh_worlds(&mut self) {
        let Some(id) = self.worlds_for.clone() else {
            return;
        };
        match hearth_core::instance::list_worlds(&self.root, &id) {
            Ok(worlds) => self.world_list = worlds,
            Err(e) => {
                self.world_list.clear();
                self.status_error = true;
                self.status = format!("{e:#}");
            }
        }
    }
    /// Launches the game straight into a world on versions that support
    /// quick play; older versions are told to use Play instead.
    fn open_world(&mut self, ctx: &egui::Context, world: &hearth_core::instance::World) {
        if !world.path.join("level.dat").is_file() {
            self.status_error = true;
            self.status = format!(
                "The world '{}' is gone. The list has been refreshed.",
                world.name
            );
            self.refresh_worlds();
            return;
        }
        let Some(instance) = self
            .settings
            .instances
            .iter()
            .find(|i| Some(&i.id) == self.worlds_for.as_ref())
            .cloned()
        else {
            return;
        };
        if mc_at_least_1_20(&instance.version) {
            self.launch_with(ctx, Some(world.name.clone()));
        } else {
            self.status_error = false;
            self.status =
                "This version can't open worlds directly. Press Play and choose the world.".into();
        }
    }
    fn icon_texture(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureHandle> {
        if let Some(texture) = self.icon_textures.get(path) {
            return Some(texture.clone());
        }
        let image = image::load_from_memory(&std::fs::read(path).ok()?).ok()?;
        let image = image.to_rgba8();
        let color = egui::ColorImage::from_rgba_unmultiplied(
            [image.width() as usize, image.height() as usize],
            image.as_raw(),
        );
        let texture = ctx.load_texture(
            path.to_string_lossy().into_owned(),
            color,
            egui::TextureOptions::LINEAR,
        );
        self.icon_textures
            .insert(path.to_path_buf(), texture.clone());
        Some(texture)
    }
    fn world_icon(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        world: &hearth_core::instance::World,
    ) {
        if let Some(path) = &world.icon
            && let Some(texture) = self.icon_texture(ctx, path)
        {
            ui.add(egui::Image::from_texture(&texture).fit_to_exact_size(Vec2::splat(64.)));
            return;
        }
        let (rect, _) = ui.allocate_exact_size(Vec2::splat(64.), egui::Sense::hover());
        block(ui.painter(), rect, block_color(&world.name));
        let initial = world
            .name
            .chars()
            .next()
            .unwrap_or('?')
            .to_uppercase()
            .collect::<String>();
        ui.painter().text(
            rect.center(),
            egui::Align2::CENTER_CENTER,
            initial,
            egui::FontId::proportional(26.),
            TEXT,
        );
    }
    fn worlds_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let accent = self.accent();
        let Some(instance) = self
            .settings
            .instances
            .iter()
            .find(|i| Some(&i.id) == self.worlds_for.as_ref())
            .cloned()
        else {
            self.worlds_for = None;
            return;
        };
        let subtitle = if instance.version.is_empty() {
            format!("{} · No version chosen", loader_label(&instance.loader))
        } else {
            format!("{} · {}", loader_label(&instance.loader), instance.version)
        };
        Self::header(ui, "INSTANCE", &instance.name, &subtitle);
        if action(ui, accent, Tone::Plain, None, "Back", true, "").clicked() {
            self.worlds_for = None;
            return;
        }
        ui.add_space(14.);
        ui.heading(RichText::new("Worlds").size(20.));
        ui.add_space(8.);
        let worlds = self.world_list.clone();
        if worlds.is_empty() {
            ui.label(RichText::new("No worlds yet. Press Play to create one.").color(MUTED));
        }
        for world in &worlds {
            let response = egui::Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1.0_f32, LINE))
                .corner_radius(10)
                .inner_margin(12.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        self.world_icon(ui, ctx, world);
                        ui.add_space(12.);
                        ui.vertical(|ui| {
                            ui.label(RichText::new(&world.name).size(16.).strong());
                            ui.label(
                                RichText::new(hearth_core::launch::format_date_time(
                                    world.modified,
                                ))
                                .color(MUTED)
                                .size(12.),
                            );
                        });
                    });
                })
                .response
                .interact(egui::Sense::click());
            if response.clicked() {
                self.open_world(ctx, world);
            }
        }
        ui.add_space(18.);
        ui.heading(RichText::new("Mods & packs").size(20.));
        ui.add_space(8.);
        let loader_name = instance.loader.trim().to_lowercase();
        let has_loader = !(loader_name.is_empty() || loader_name == "vanilla");
        if !self.mods_packs && !has_loader {
            ui.label(RichText::new("This instance has no mod loader").color(WARN));
            ui.add_space(6.);
        } else if has_loader {
            ui.label(RichText::new(format!(
                "Mods are searched for the '{loader_name}' loader. \
                 Hearth can't install mod loaders yet."
            )));
            ui.add_space(6.);
        }
        ui.horizontal(|ui| {
            if action(
                ui,
                accent,
                if self.mods_packs {
                    Tone::Plain
                } else {
                    Tone::Primary
                },
                None,
                "Mods",
                true,
                "",
            )
            .clicked()
            {
                self.mods_packs = false;
            }
            if action(
                ui,
                accent,
                if self.mods_packs {
                    Tone::Primary
                } else {
                    Tone::Plain
                },
                None,
                "Resource packs",
                true,
                "",
            )
            .clicked()
            {
                self.mods_packs = true;
            }
        });
        ui.add_space(8.);
        ui.horizontal(|ui| {
            let edit = ui
                .add(egui::TextEdit::singleline(&mut self.mod_query).hint_text("Search Modrinth"));
            if edit.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
                self.search_mods(ctx);
            }
            if action(
                ui,
                accent,
                Tone::Primary,
                Some(Icon::Search),
                if self.mods_busy {
                    "Searching…"
                } else {
                    "Search"
                },
                !self.mods_busy,
                "",
            )
            .clicked()
            {
                self.search_mods(ctx);
            }
        });
        ui.add_space(8.);
        let kind = if self.mods_packs {
            "resourcepack"
        } else {
            "mod"
        };
        let hits = self.search_hits.clone();
        for hit in &hits {
            ui.horizontal(|ui| {
                ui.vertical(|ui| {
                    ui.label(RichText::new(&hit.title).strong());
                    if !hit.description.is_empty() {
                        ui.label(RichText::new(&hit.description).color(MUTED).size(12.));
                    }
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let can_install = !self.mods_busy && (kind == "resourcepack" || has_loader);
                    let hint = if kind == "resourcepack" || has_loader {
                        ""
                    } else {
                        "This instance has no mod loader"
                    };
                    if action(
                        ui,
                        accent,
                        Tone::Primary,
                        None,
                        "Install",
                        can_install,
                        hint,
                    )
                    .clicked()
                    {
                        self.plan_mod_install(ctx, hit);
                    }
                });
            });
            ui.add_space(6.);
        }
        ui.add_space(12.);
        ui.heading(
            RichText::new(if self.mods_packs {
                "Installed resource packs"
            } else {
                "Installed mods"
            })
            .size(16.),
        );
        ui.add_space(6.);
        let installed =
            hearth_core::modrinth::installed_files(&self.instance_dir(&instance.id), kind);
        if installed.is_empty() {
            ui.label(RichText::new("Nothing installed yet.").color(MUTED));
        }
        for file_name in &installed {
            let display = self
                .installed_records
                .iter()
                .find(|r| &r.file_name == file_name)
                .map(|r| r.title.clone())
                .unwrap_or_else(|| file_name.clone());
            ui.horizontal(|ui| {
                ui.label(&display);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if action(
                        ui,
                        accent,
                        Tone::Quiet,
                        Some(Icon::Trash),
                        "Remove",
                        !self.mods_busy,
                        "",
                    )
                    .clicked()
                    {
                        self.remove_file = Some((kind.to_owned(), file_name.clone()));
                    }
                });
            });
            ui.add_space(4.);
        }
    }
    fn launch_with(&mut self, ctx: &egui::Context, quick_play: Option<String>) {
        if self.busy || self.game {
            return;
        }
        if let Some((reason, screen)) = self.blocker() {
            self.status = reason.into();
            self.status_error = false;
            self.screen = screen;
            return;
        }
        let Some(instance) = self.selected().cloned() else {
            return;
        };
        let Some(session) = self.accounts.get(self.account).cloned() else {
            return;
        };
        let Some(entry) = self
            .manifest
            .versions
            .iter()
            .find(|v| v.id == instance.version)
            .cloned()
        else {
            return;
        };
        let root = self.root.clone();
        let java = self.settings.java.clone();
        let env = self.env();
        let quick_args: Vec<String> = quick_play
            .map(|w| vec!["--quickPlaySingleplayer".to_owned(), w])
            .unwrap_or_default();
        self.busy = true;
        self.progress = 0.;
        self.game_exit = None;
        self.launch_stage = "Checking files…".into();
        self.game_instance = Some(instance.id.clone());
        self.game_since = None;
        self.status_error = false;
        self.status = self.launch_stage.clone();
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
                            hearth_core::read_json::<hearth_core::Version>(
                                &root.join("versions").join(&entry.id).join("installed.json"),
                            )
                        })?;
                    let progress = |n, total| send(&tx, &ctx, Message::Progress(n, total));
                    hearth_core::install::install(&d, &root, &version, &progress)?;
                    send(
                        &tx,
                        &ctx,
                        Message::Status("Starting Java".into()),
                    );
                    let runtime =
                        hearth_core::install::java(&d, &root, &version, &java, &progress)?;
                    let log_path = hearth_core::launch::create_game_log(
                        &root,
                        &instance,
                        hearth_auth::now(),
                    )?;
                    let log_file = std::sync::Arc::new(std::sync::Mutex::new(
                        std::fs::OpenOptions::new()
                            .create(true)
                            .append(true)
                            .open(&log_path)?,
                    ));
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
                        &quick_args,
                    )?;
                    send(&tx, &ctx, Message::Started(log_path));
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
                        let log_file = log_file.clone();
                        std::thread::spawn(move || {
                            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                                let clean = line.replace(&token, "[redacted]");
                                if let Ok(mut file) = log_file.lock() {
                                    let _ = writeln!(file, "{clean}");
                                    let _ = file.flush();
                                }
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
    fn instance_action(&mut self, action: InstanceAction, ctx: &egui::Context) {
        let Some(i) = self.selected().cloned() else {
            return;
        };
        self.busy = true;
        self.status_error = false;
        self.status = match action {
            InstanceAction::Clone => format!("Cloning {}…", i.name),
            InstanceAction::Export => format!("Exporting {}…", i.name),
        };
        let root = self.root.clone();
        self.background(
            move |tx, ctx| {
                let result = (|| -> anyhow::Result<()> {
                    match action {
                        InstanceAction::Clone => {
                            let copy = hearth_core::instance::clone_instance(
                                &root,
                                &i,
                                &format!("copy-{}", hearth_auth::now()),
                            )?;
                            send(&tx, &ctx, Message::Instance(copy));
                        }
                        InstanceAction::Export => {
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
    fn header(ui: &mut egui::Ui, kicker: &str, title: &str, subtitle: &str) {
        ui.add_space(6.);
        ui.label(RichText::new(kicker).color(MUTED).size(11.).strong());
        ui.add_space(2.);
        ui.heading(RichText::new(title).size(30.));
        ui.label(RichText::new(subtitle).color(MUTED));
        ui.add_space(18.);
    }
    fn home(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "YOUR NEXT ADVENTURE",
            "A little closer to home.",
            "Your worlds, your way. Make yourself comfortable.",
        );
        let accent = self.accent();
        let width = ui.available_width();
        let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 200.), egui::Sense::hover());
        landscape(ui.painter(), rect);
        let p = ui.painter().with_clip_rect(rect);
        p.text(
            rect.min + Vec2::new(26., 24.),
            egui::Align2::LEFT_TOP,
            "THE WORLD IS YOURS",
            egui::FontId::proportional(11.),
            Color32::from_rgb(205, 223, 204),
        );
        p.text(
            rect.min + Vec2::new(26., 50.),
            egui::Align2::LEFT_TOP,
            "One more block.\nOne more adventure.",
            egui::FontId::proportional(30.),
            TEXT,
        );
        p.text(
            rect.min + Vec2::new(26., 134.),
            egui::Align2::LEFT_TOP,
            "A familiar place. A fresh beginning.",
            egui::FontId::proportional(14.),
            Color32::from_rgb(195, 211, 197),
        );
        ui.add_space(22.);
        ui.horizontal(|ui| {
            ui.heading("Your instances");
            ui.label(
                RichText::new(self.settings.instances.len().to_string())
                    .color(MUTED)
                    .size(12.),
            );
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // Keep the button inset from the right edge so it is never
                // flush with (or clipped by) the scroll area's edge.
                ui.add_space(12.);
                let new_instance = action(
                    ui,
                    accent,
                    Tone::Primary,
                    Some(Icon::Plus),
                    "New instance",
                    true,
                    "",
                );
                probe("new_instance", new_instance.rect);
                if new_instance.clicked() {
                    self.open_new_instance(ctx);
                }
            });
        });
        ui.add_space(10.);
        let items = self.settings.instances.clone();
        // Top-aligned wrapping row: `horizontal_wrapped` centres each card
        // vertically in its row, so a shorter card sits lower than its
        // neighbour. With Align::Min every card in a row shares the row's
        // top edge, whatever its height and however the row was reached.
        if items.is_empty() {
            ui.label(
                RichText::new("You don't have any instances yet.")
                    .color(MUTED)
                    .size(14.),
            );
            ui.add_space(8.);
            if action(
                ui,
                accent,
                Tone::Primary,
                Some(Icon::Plus),
                "Create your first instance",
                true,
                "",
            )
            .clicked()
            {
                self.open_new_instance(ctx);
            }
            ui.add_space(10.);
        }
        let mut cards: Vec<egui::Response> = Vec::new();
        ui.with_layout(
            egui::Layout::left_to_right(egui::Align::Min).with_main_wrap(true),
            |ui| {
                for i in &items {
                    let selected = i.id == self.settings.selected;
                    let detail = if i.version.is_empty() {
                        "No version chosen".to_owned()
                    } else {
                        format!(
                            "{} · {} · {} GB RAM",
                            loader_label(&i.loader),
                            i.version,
                            i.ram_mb / 1024
                        )
                    };
                    let response = egui::Frame::new()
                        .fill(if selected { SELECTED } else { PANEL })
                        .stroke(Stroke::new(1.0_f32, if selected { accent } else { LINE }))
                        .corner_radius(10)
                        .inner_margin(14.)
                        .show(ui, |ui| {
                            ui.set_width(232_f32.min(ui.available_width() - 28.));
                            // Same minimum height for every card, so a row of
                            // cards also lines up at the bottom.
                            ui.set_min_height(48.);
                            ui.horizontal(|ui| {
                                let (r, _) =
                                    ui.allocate_exact_size(Vec2::splat(40.), egui::Sense::hover());
                                block(ui.painter(), r, block_color(&i.id));
                                ui.vertical(|ui| {
                                    ui.add(
                                        egui::Label::new(RichText::new(&i.name).size(16.).strong())
                                            .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(RichText::new(detail).size(12.).color(
                                            if i.version.is_empty() { WARN } else { MUTED },
                                        ))
                                        .truncate(),
                                    );
                                    ui.add(
                                        egui::Label::new(
                                            RichText::new(played_label(i.play_seconds))
                                                .size(12.)
                                                .color(MUTED),
                                        )
                                        .truncate(),
                                    );
                                });
                            });
                        })
                        .response
                        .interact(egui::Sense::click());
                    probe("card", response.rect);
                    cards.push(response.clone());
                    if response.clicked() {
                        self.settings.selected = i.id.clone();
                        self.persist();
                        response.request_focus();
                        self.open_worlds(&i.id);
                    } else if response.hovered() && !selected {
                        ui.painter().rect_stroke(
                            response.rect,
                            10.,
                            Stroke::new(1_f32, MUTED),
                            egui::StrokeKind::Inside,
                        );
                    }
                }
            },
        );
        // Arrow keys move focus (and selection) between the cards; Enter on
        // the focused card presses Play for the selected instance.
        let dialog_open = self.new_instance.is_some()
            || self.change_version.is_some()
            || self.delete_candidate.is_some()
            || self.prism.is_some()
            || self.delete_offer.is_some();
        if !dialog_open && !items.is_empty() {
            let forward = ctx.input(|i| i.key_pressed(egui::Key::ArrowRight))
                || ctx.input(|i| i.key_pressed(egui::Key::ArrowDown));
            let back = ctx.input(|i| i.key_pressed(egui::Key::ArrowLeft))
                || ctx.input(|i| i.key_pressed(egui::Key::ArrowUp));
            if forward || back {
                let current = items
                    .iter()
                    .position(|i| i.id == self.settings.selected)
                    .unwrap_or(0);
                let next = next_card(current, items.len(), forward);
                self.settings.selected = items[next].id.clone();
                self.persist();
                if let Some(card) = cards.get(next) {
                    card.request_focus();
                }
            }
            let enter = ctx.input(|i| i.key_pressed(egui::Key::Enter));
            if enter && cards.iter().any(|c| c.has_focus()) {
                self.launch(ctx);
            }
        }
        ui.add_space(8.);
        let has = self.selected().is_some();
        let free = has && !self.busy && !self.game;
        let busy_hint = if self.busy || self.game {
            "Hearth is busy"
        } else {
            "Select an instance first"
        };
        ui.horizontal(|ui| {
            if action(
                ui,
                accent,
                Tone::Plain,
                Some(Icon::Versions),
                "Change version",
                has,
                "Select an instance first",
            )
            .clicked()
            {
                self.open_change_version(ctx);
            }
            if action(
                ui,
                accent,
                Tone::Quiet,
                Some(Icon::Copy),
                "Clone",
                free,
                busy_hint,
            )
            .clicked()
            {
                self.instance_action(InstanceAction::Clone, ctx);
            }
            if action(
                ui,
                accent,
                Tone::Quiet,
                Some(Icon::Export),
                "Export",
                free,
                busy_hint,
            )
            .clicked()
            {
                self.instance_action(InstanceAction::Export, ctx);
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.add_space(12.);
                let delete = action(
                    ui,
                    accent,
                    Tone::Danger,
                    Some(Icon::Trash),
                    "Delete",
                    free,
                    busy_hint,
                );
                probe("delete", delete.rect);
                if delete.clicked() {
                    self.delete_candidate = self.selected().cloned();
                }
            });
        });
        if !has {
            ui.add_space(4.);
            ui.label(
                RichText::new(
                    "Select an instance to change its version, clone it, export it or delete it.",
                )
                .color(MUTED)
                .size(12.),
            );
        }
        ui.add_space(14.);
        ui.label(
            RichText::new("BUILT FOR QUIET EVENINGS & BIG IDEAS")
                .size(10.)
                .color(MUTED),
        );
    }
    fn versions(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "FIND YOUR ERA",
            "Every world starts somewhere.",
            "Official releases, snapshots, and the versions you grew up with.",
        );
        let accent = self.accent();
        let target = self.selected().map(|i| i.name.clone());
        ui.horizontal_wrapped(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), egui::Sense::hover());
            icon(ui.painter(), r, Icon::Search, MUTED);
            ui.add(
                egui::TextEdit::singleline(&mut self.search)
                    .hint_text("Search versions…")
                    .desired_width(200.),
            );
            for (n, label) in ["All", "Releases", "Snapshots", "Alpha / Beta"]
                .iter()
                .enumerate()
            {
                if filter_chip(ui, accent, label, self.filter == n).clicked() {
                    self.filter = n;
                }
            }
        });
        ui.add_space(6.);
        ui.horizontal(|ui| {
            match &target {
                Some(name) => ui.add(
                    egui::Label::new(
                        RichText::new(format!("Choosing a version for {name}.")).color(MUTED),
                    )
                    .truncate(),
                ),
                None => ui.add(
                    egui::Label::new(
                        RichText::new(
                            "No instance is selected. Create or select one on Home first.",
                        )
                        .color(WARN),
                    )
                    .truncate(),
                ),
            };
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if action(
                    ui,
                    accent,
                    Tone::Quiet,
                    Some(Icon::Reload),
                    "Reload",
                    !self.loading,
                    "The version list is already loading",
                )
                .clicked()
                {
                    self.load_manifest(ctx);
                }
            });
        });
        ui.add_space(8.);
        let needle = self.search.to_lowercase();
        let rows: Vec<usize> = self
            .manifest
            .versions
            .iter()
            .enumerate()
            .filter(|(_, v)| {
                contains_ignore_case(&v.id, &needle)
                    && match self.filter {
                        1 => v.kind == "release",
                        2 => v.kind == "snapshot",
                        3 => v.kind == "old_alpha" || v.kind == "old_beta",
                        _ => true,
                    }
            })
            .map(|(n, _)| n)
            .collect();
        let current = self
            .selected()
            .map(|i| i.version.clone())
            .unwrap_or_default();
        let total = self.manifest.versions.len();
        if total == 0 {
            ui.add_space(24.);
            if self.loading {
                ui.label(RichText::new(LOADING_VERSIONS).color(MUTED));
            } else {
                ui.label(
                    RichText::new(
                        "The version list has not loaded. Check your connection and reload.",
                    )
                    .color(MUTED),
                );
                if action(
                    ui,
                    accent,
                    Tone::Plain,
                    Some(Icon::Reload),
                    "Reload the version list",
                    true,
                    "",
                )
                .clicked()
                {
                    self.load_manifest(ctx);
                }
            }
        } else if rows.is_empty() {
            ui.add_space(24.);
            ui.label(RichText::new("No version matches this search.").color(MUTED));
        } else {
            // Leaves room for the count below the list.
            let height = (ui.available_height() - 30.).max(160.);
            ui.allocate_ui_with_layout(
                Vec2::new(ui.available_width(), height),
                egui::Layout::top_down(egui::Align::LEFT),
                |ui| {
                    // 38 points per row plus the spacing between rows.
                    egui::ScrollArea::vertical().show_rows(ui, 50., rows.len(), |ui, range| {
                        for &n in &rows[range] {
                            let v = &self.manifest.versions[n];
                            let id = v.id.clone();
                            let installed = self.installed.contains(&id);
                            if version_row(
                                ui,
                                accent,
                                v,
                                id == current,
                                installed,
                                target.is_some(),
                            )
                            .clicked()
                            {
                                let mut chosen = None;
                                if let Some(i) = self
                                    .settings
                                    .instances
                                    .iter_mut()
                                    .find(|i| i.id == self.settings.selected)
                                {
                                    i.version = id.clone();
                                    chosen = Some(i.name.clone());
                                }
                                if let Some(name) = chosen {
                                    self.status_error = false;
                                    self.status = format!("{name} now uses {id}.");
                                    self.persist();
                                }
                            }
                        }
                    });
                },
            );
            ui.add_space(4.);
            ui.label(
                RichText::new(format!("Showing {} of {total} versions.", rows.len()))
                    .size(11.)
                    .color(MUTED),
            );
        }
    }
    fn accounts_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "A PLACE OF YOUR OWN",
            "Bring your account.",
            "Minecraft: Java Edition ownership is required. Tokens stay in your OS keychain.",
        );
        let accent = self.accent();
        let mut remove = None;
        if self.accounts.is_empty() {
            egui::Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(10)
                .inner_margin(16.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), egui::Sense::hover());
                        icon(ui.painter(), r, Icon::Accounts, MUTED);
                        ui.label(RichText::new("No account is connected yet.").strong());
                    });
                    ui.add_space(4.);
                    ui.label(
                        RichText::new(
                            "Sign in with Hearth, or import an account from Prism or a token file.",
                        )
                        .color(MUTED)
                        .size(12.),
                    );
                });
            ui.add_space(10.);
        }
        for (n, a) in self.accounts.iter().enumerate() {
            let active = n == self.account;
            let mut button_clicked = false;
            let mut use_clicked = false;
            let response = egui::Frame::new()
                .fill(if active { SELECTED } else { PANEL })
                .stroke(Stroke::new(1.0_f32, if active { accent } else { LINE }))
                .corner_radius(10)
                .inner_margin(14.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        let (r, _) = ui.allocate_exact_size(Vec2::splat(40.), egui::Sense::hover());
                        avatar(ui.painter(), r, &a.uuid);
                        ui.vertical(|ui| {
                            ui.add(
                                egui::Label::new(RichText::new(&a.name).size(16.).strong())
                                    .truncate(),
                            );
                            ui.horizontal(|ui| {
                                let (label, color) = if a.valid() {
                                    ("Connected", GOOD)
                                } else {
                                    ("Account expired", BAD)
                                };
                                chip_inline(ui, label, color);
                                ui.add(
                                    egui::Label::new(
                                        RichText::new(a.source_label()).color(MUTED).size(12.),
                                    )
                                    .truncate(),
                                );
                            });
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if action(
                                ui,
                                accent,
                                Tone::Quiet,
                                Some(Icon::Power),
                                "Sign out",
                                true,
                                "",
                            )
                            .clicked()
                            {
                                button_clicked = true;
                                remove = Some(a.uuid.clone());
                            }
                            if !active {
                                use_clicked = action(
                                    ui,
                                    accent,
                                    Tone::Plain,
                                    Some(Icon::Check),
                                    "Use this account",
                                    true,
                                    "",
                                )
                                .clicked();
                                button_clicked |= use_clicked;
                            }
                        });
                    });
                })
                .response
                .interact(egui::Sense::click());
            if use_clicked || (response.clicked() && !button_clicked) {
                self.account = n;
            }
            ui.add_space(8.);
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
        ui.add_space(10.);
        let env = self.env();
        let ready = !env.client_id.is_empty();
        let helper_problem = env.helper.as_ref().err().map(|e| e.to_string());
        ui.horizontal(|ui| {
            if action(
                ui,
                accent,
                Tone::Primary,
                Some(Icon::Key),
                "Sign in with Hearth",
                !self.busy && ready,
                if self.busy {
                    "Hearth is busy"
                } else {
                    "Add your MSA Client ID in Settings > Sign-in first"
                },
            )
            .clicked()
            {
                self.auth(AuthAction::Hearth, ctx);
            }
            if action(
                ui,
                accent,
                Tone::Plain,
                Some(Icon::Import),
                "Import from Prism",
                !self.busy,
                "Hearth is busy",
            )
            .clicked()
            {
                self.load_prism(ctx);
            }
        });
        ui.add_space(8.);
        match (&helper_problem, ready) {
            (_, false) => {
                ui.horizontal_top(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), egui::Sense::hover());
                    icon(ui.painter(), r, Icon::Warning, WARN);
                    ui.add(
                        egui::Label::new(RichText::new(hearth_auth::CLIENT_ID_MISSING).color(WARN))
                            .wrap(),
                    );
                });
            }
            (Some(problem), true) => {
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), egui::Sense::hover());
                    icon(ui.painter(), r, Icon::Warning, WARN);
                    ui.label(RichText::new("The sign-in helper is not ready.").color(WARN));
                });
                ui.add(egui::Label::new(RichText::new(problem).color(MUTED).size(12.)).wrap());
            }
            (None, true) => {
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Standalone sign-in uses your personal MSA Client ID, the sign-in helper and Java 17+.",
                        )
                        .color(MUTED)
                        .size(12.),
                    )
                    .wrap(),
                );
            }
        }
        if !ready || helper_problem.is_some() {
            if action(
                ui,
                accent,
                Tone::Plain,
                None,
                "Open Settings > Sign-in",
                true,
                "",
            )
            .clicked()
            {
                self.screen = SETTINGS;
            }
        }
        if let Some((path, list)) = self.prism.clone() {
            ui.add_space(14.);
            egui::Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1_f32, LINE))
                .corner_radius(10)
                .inner_margin(16.)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("Prism accounts in {}", path.display()))
                                    .color(MUTED)
                                    .size(12.),
                            )
                            .truncate(),
                        );
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if action(ui, accent, Tone::Quiet, None, "Close", true, "").clicked() {
                                self.prism = None;
                            }
                        });
                    });
                    ui.add_space(4.);
                    if list.accounts.is_empty() {
                        ui.label("This Prism account list has no Microsoft account to import.");
                    }
                    for account in &list.accounts {
                        ui.horizontal(|ui| {
                            ui.label(RichText::new(&account.name).strong());
                            if account.active {
                                chip_inline(ui, "Active in Prism", GOOD);
                            }
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if action(
                                        ui,
                                        accent,
                                        Tone::Primary,
                                        Some(Icon::Import),
                                        "Import",
                                        !self.busy,
                                        "Hearth is busy",
                                    )
                                    .clicked()
                                    {
                                        self.auth(AuthAction::Prism(account.clone()), ctx);
                                    }
                                },
                            );
                        });
                    }
                });
        }
        ui.add_space(18.);
        ui.label(RichText::new("Temporary token file import").strong());
        ui.add(
            egui::Label::new(
                RichText::new(
                    "Pick a JSON file with a Minecraft access token, or a Prism accounts.json with one Microsoft account. The file is only read.",
                )
                .color(MUTED)
                .size(12.),
            )
            .wrap(),
        );
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.token_file)
                    .hint_text("Path to a token file")
                    .desired_width(380.),
            );
            if action(
                ui,
                accent,
                Tone::Plain,
                Some(Icon::Folder),
                "Browse…",
                !self.picking,
                PICKER_OPEN,
            )
            .clicked()
            {
                self.pick(Pick::TokenFile, ctx);
            }
        });
        let token_ready = !self.busy && !self.token_file.trim().is_empty();
        if action(
            ui,
            accent,
            Tone::Plain,
            Some(Icon::Check),
            "Validate and import token file",
            token_ready,
            if self.busy {
                "Hearth is busy"
            } else {
                "Choose a token file first"
            },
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
            ui.add(
                egui::Label::new(RichText::new(&self.status).color(if self.status_error {
                    BAD
                } else {
                    MUTED
                }))
                .wrap(),
            );
        }
        if let Some((url, code)) = &self.device {
            ui.add_space(18.);
            egui::Frame::new()
                .fill(PANEL)
                .stroke(Stroke::new(1_f32, accent))
                .corner_radius(10)
                .inner_margin(16.)
                .show(ui, |ui| {
                    ui.heading("Finish in your browser");
                    ui.add(
                        egui::Label::new(
                            RichText::new(
                                "Open Microsoft's sign-in page and enter this code. Hearth continues on its own.",
                            )
                            .color(MUTED)
                            .size(12.),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.);
                    ui.label(RichText::new(code).size(28.).monospace().color(accent));
                    ui.add_space(6.);
                    ui.horizontal(|ui| {
                        if action(
                            ui,
                            accent,
                            Tone::Plain,
                            Some(Icon::Copy),
                            "Copy code",
                            true,
                            "",
                        )
                        .clicked()
                        {
                            ctx.copy_text(code.clone());
                        }
                        ui.hyperlink_to(RichText::new("Open Microsoft sign-in").strong(), url);
                    });
                });
        }
    }
    fn console(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "BEHIND THE BLOCKS",
            "Live console",
            "Game output stays in memory. Access tokens are redacted.",
        );
        let accent = self.accent();
        let has = !self.logs.is_empty();
        ui.horizontal(|ui| {
            if action(
                ui,
                accent,
                Tone::Quiet,
                Some(Icon::Trash),
                "Clear console",
                has,
                "There is nothing to clear",
            )
            .clicked()
            {
                self.logs.clear();
            }
            if action(
                ui,
                accent,
                Tone::Quiet,
                Some(Icon::Copy),
                "Copy all",
                has,
                "There is nothing to copy",
            )
            .clicked()
            {
                ctx.copy_text(self.logs.make_contiguous().join("\n"));
            }
            ui.label(
                RichText::new(format!("{} lines", self.logs.len()))
                    .color(MUTED)
                    .size(12.),
            );
        });
        ui.add_space(6.);
        if !has {
            ui.add_space(30.);
            ui.label(
                RichText::new("Nothing here yet. Start Minecraft to see its output.").color(MUTED),
            );
        } else {
            egui::ScrollArea::vertical()
                .stick_to_bottom(true)
                .show(ui, |ui| {
                    for line in &self.logs {
                        ui.label(RichText::new(line).monospace().size(11.));
                    }
                });
        }
    }
    /// A labelled text field, with a Browse button when a file picker applies.
    /// Returns whether the text changed and whether Browse was pressed.
    fn field(
        ui: &mut egui::Ui,
        accent: Color32,
        label: &str,
        value: &mut String,
        hint: &str,
        pick: Option<Pick>,
        picking: bool,
    ) -> (bool, bool) {
        ui.label(RichText::new(label).size(13.));
        ui.horizontal(|ui| {
            let edit = ui.add(
                egui::TextEdit::singleline(value)
                    .hint_text(hint)
                    .desired_width(420.),
            );
            let browse = pick.is_some()
                && action(
                    ui,
                    accent,
                    Tone::Plain,
                    Some(Icon::Folder),
                    "Browse…",
                    !picking,
                    PICKER_OPEN,
                )
                .clicked();
            (edit.changed(), browse)
        })
        .inner
    }
    fn verdict(ui: &mut egui::Ui, result: &Option<Result<String, String>>) {
        let Some(result) = result else {
            return;
        };
        let (glyph, color, text) = match result {
            Ok(t) => (Icon::Check, GOOD, t),
            Err(t) => (Icon::Cross, BAD, t),
        };
        ui.add_space(4.);
        ui.horizontal_top(|ui| {
            let (r, _) = ui.allocate_exact_size(Vec2::splat(18.), egui::Sense::hover());
            icon(ui.painter(), r, glyph, color);
            ui.add(egui::Label::new(RichText::new(text).color(color).size(12.)).wrap());
        });
    }
    fn validate_row(ui: &mut egui::Ui, accent: Color32, label: &str, checking: bool) -> bool {
        let pressed = action(
            ui,
            accent,
            Tone::Plain,
            Some(Icon::Check),
            label,
            !checking,
            "This check is already running",
        )
        .clicked();
        if checking {
            ui.label(RichText::new("Checking…").color(MUTED).size(12.));
        }
        pressed
    }
    fn settings_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        Self::header(
            ui,
            "MAKE IT YOURS",
            "Small details. Big difference.",
            "Changes are saved locally. Your worlds stay isolated.",
        );
        let accent = self.accent();
        let mut changed = false;
        let mut browse = None;
        let mut check = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            section(ui, "Appearance", |ui| {
                let toggled = ui
                    .checkbox(&mut self.settings.reduce_motion, "Reduce motion")
                    .changed();
                if toggled {
                    changed = true;
                    Self::apply_motion(ctx, self.settings.reduce_motion);
                }
                ui.label(
                    RichText::new("Turns off interface animation and smooth scrolling.")
                        .color(MUTED)
                        .size(12.),
                );
                ui.add_space(4.);
                ui.horizontal(|ui| {
                    ui.label("Accent");
                    for c in ACCENTS {
                        let chosen = self.settings.accent == c;
                        let (rect, response) =
                            ui.allocate_exact_size(Vec2::splat(30.), egui::Sense::click());
                        let p = ui.painter();
                        p.rect_filled(rect, 8., Color32::from_rgb(c[0], c[1], c[2]));
                        if chosen {
                            p.rect_stroke(
                                rect.expand(3.),
                                10.,
                                Stroke::new(2_f32, TEXT),
                                egui::StrokeKind::Outside,
                            );
                        } else if response.hovered() {
                            p.rect_stroke(
                                rect,
                                8.,
                                Stroke::new(1_f32, MUTED),
                                egui::StrokeKind::Inside,
                            );
                        }
                        if response.clicked() {
                            self.settings.accent = c;
                            changed = true;
                        }
                    }
                });
            });
            section(ui, "Sign-in", |ui| {
                let slot = Check::SignIn.slot();
                let (edit, _) = Self::field(
                    ui,
                    accent,
                    "Personal MSA Client ID (or set the MSA_CLIENT_ID environment variable)",
                    &mut self.settings.client_id,
                    "00000000-0000-0000-0000-000000000000",
                    None,
                    self.picking,
                );
                changed |= edit;
                if edit {
                    self.checks[slot] = None;
                }
                let (edit, pick_jar) = Self::field(
                    ui,
                    accent,
                    "Sign-in helper jar (empty uses the installed or bundled auth-helper.jar)",
                    &mut self.settings.helper_jar,
                    "auth-helper.jar",
                    Some(Pick::HelperJar),
                                    self.picking,
                );
                changed |= edit;
                if edit {
                    self.checks[slot] = None;
                }
                if pick_jar {
                    browse = Some(Pick::HelperJar);
                }
                let (edit, pick_java) = Self::field(
                    ui,
                    accent,
                    "Sign-in helper Java 17+ executable (empty uses java from PATH)",
                    &mut self.settings.helper_java,
                    "C:\\Program Files\\Java\\jdk-17\\bin\\java.exe",
                    Some(Pick::HelperJava),
                                    self.picking,
                );
                changed |= edit;
                if edit {
                    self.checks[slot] = None;
                }
                if pick_java {
                    browse = Some(Pick::HelperJava);
                }
                ui.add_space(4.);
                if Self::validate_row(ui, accent, "Validate sign-in setup", self.checking[slot]) {
                    check = Some(Check::SignIn);
                }
                Self::verdict(ui, &self.checks[slot]);
            });
            section(ui, "Prism import", |ui| {
                let slot = Check::Prism.slot();
                let (edit, pick) = Self::field(
                    ui,
                    accent,
                    "Prism data folder (empty uses Prism's default folder)",
                    &mut self.settings.prism_dir,
                    "C:\\Users\\you\\AppData\\Roaming\\PrismLauncher",
                    Some(Pick::PrismFolder),
                                    self.picking,
                );
                changed |= edit;
                if edit {
                    self.checks[slot] = None;
                }
                if pick {
                    browse = Some(Pick::PrismFolder);
                }
                ui.add_space(4.);
                if Self::validate_row(ui, accent, "Validate Prism folder", self.checking[slot]) {
                    check = Some(Check::Prism);
                }
                Self::verdict(ui, &self.checks[slot]);
            });
            section(ui, "Java", |ui| {
                let slot = Check::GameJava.slot();
                let (edit, pick) = Self::field(
                    ui,
                    accent,
                    "Optional full path to Java. Must match the game's Java requirement.",
                    &mut self.settings.java,
                    "Leave empty to let Hearth download the right runtime",
                    Some(Pick::GameJava),
                                    self.picking,
                );
                changed |= edit;
                if edit {
                    self.checks[slot] = None;
                }
                if pick {
                    browse = Some(Pick::GameJava);
                }
                ui.add_space(4.);
                if Self::validate_row(ui, accent, "Validate Java", self.checking[slot]) {
                    check = Some(Check::GameJava);
                }
                Self::verdict(ui, &self.checks[slot]);
            });
            section(ui, "Current instance", |ui| {
                if let Some(i) = self
                    .settings
                    .instances
                    .iter_mut()
                    .find(|i| i.id == self.settings.selected)
                {
                    ui.label("Name");
                    changed |= ui.text_edit_singleline(&mut i.name).changed();
                    ui.add_space(4.);
                    changed |= ui
                        .add(
                            egui::Slider::new(&mut i.ram_mb, 512..=32768)
                                .text("MB of RAM")
                                .step_by(512.),
                        )
                        .changed();
                    ui.label(
                        RichText::new(format!("{} GB", i.ram_mb / 1024))
                            .color(MUTED)
                            .size(12.),
                    );
                    ui.add_space(4.);
                    ui.label("JVM arguments (one per line)");
                    let mut args = i.jvm_args.join("\n");
                    if ui.text_edit_multiline(&mut args).changed() {
                        i.jvm_args = args
                            .lines()
                            .filter(|l| !l.is_empty())
                            .map(String::from)
                            .collect();
                        changed = true;
                    }
                } else {
                    ui.label(
                        RichText::new("No instance is selected. Create or select one on Home.")
                            .color(MUTED),
                    );
                }
            });
            section(ui, "Import a Hearth instance", |ui| {
                let (_edit, pick) = Self::field(
                    ui,
                    accent,
                    "Full path to a .hearth.zip archive",
                    &mut self.archive,
                    "C:\\path\\to\\world.hearth.zip",
                    Some(Pick::Archive),
                                    self.picking,
                );
                if pick {
                    browse = Some(Pick::Archive);
                }
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Only import archives you trust: JVM arguments and mods can execute code.",
                        )
                        .color(MUTED)
                        .size(12.),
                    )
                    .wrap(),
                );
                ui.add_space(4.);
                let ready = !self.busy && !self.archive.trim().is_empty();
                if action(
                    ui,
                    accent,
                    Tone::Plain,
                    Some(Icon::Import),
                    "Import instance",
                    ready,
                    if self.busy {
                        "Hearth is busy"
                    } else {
                        "Choose an archive first"
                    },
                )
                .clicked()
                {
                    let root = self.root.clone();
                    let file = PathBuf::from(self.archive.trim());
                    self.busy = true;
                    self.status_error = false;
                    self.status = "Importing the instance…".into();
                    self.background(
                        move |tx, ctx| {
                            match hearth_core::instance::import(
                                &root,
                                &file,
                                &format!("import-{}", hearth_auth::now()),
                            ) {
                                Ok(i) => send(&tx, &ctx, Message::Instance(i)),
                                Err(e) => send(&tx, &ctx, Message::Failure(e.to_string())),
                            }
                            send(&tx, &ctx, Message::Done);
                        },
                        ctx,
                    );
                }
            });
            section(ui, "About", |ui| {
                ui.add(
                    egui::Label::new(
                        RichText::new(format!("Data directory: {}", self.root.display()))
                            .color(MUTED)
                            .size(12.),
                    )
                    .wrap(),
                );
                if action(
                    ui,
                    accent,
                    Tone::Quiet,
                    Some(Icon::Copy),
                    "Copy data path",
                    true,
                    "",
                )
                .clicked()
                {
                    ctx.copy_text(self.root.display().to_string());
                }
                ui.add_space(4.);
                ui.add(
                    egui::Label::new(
                        RichText::new(
                            "Hearth 0.1 · Independent software. Not affiliated with Mojang or Microsoft.",
                        )
                        .color(MUTED)
                        .size(12.),
                    )
                    .wrap(),
                );
            });
        });
        if changed {
            self.persist();
        }
        if let Some(what) = browse {
            self.pick(what, ctx);
        }
        if let Some(what) = check {
            self.check(what, ctx);
        }
    }
    fn launch_bar(&mut self, ctx: &egui::Context) {
        let accent = self.accent();
        let blocker = self.blocker();
        // Side margins match the page margin (28) on both sides.
        egui::TopBottomPanel::bottom("launch_bar")
            .frame(
                egui::Frame::new()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(28, 12)),
            )
            .show(ctx, |ui| {
                let (track, _) = ui
                    .allocate_exact_size(Vec2::new(ui.available_width(), 3.), egui::Sense::hover());
                probe("play_track", track);
                let p = ui.painter();
                p.rect_filled(track, 1.5, LINE);
                if self.busy || self.game {
                    let fill = if self.game {
                        1.
                    } else {
                        self.progress.clamp(0., 1.)
                    };
                    p.rect_filled(
                        Rect::from_min_size(track.min, Vec2::new(track.width() * fill, 3.)),
                        1.5,
                        accent,
                    );
                }
                ui.add_space(10.);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let playable = blocker.is_none() && !self.busy && !self.game;
                    let stage = play_label(self.game, self.busy, &self.launch_stage);
                    let hint = if self.game || self.busy {
                        stage.as_str()
                    } else {
                        blocker.map(|(reason, _)| reason).unwrap_or("")
                    };
                    let play = Action {
                        tone: Tone::Primary,
                        icon: Some(Icon::Play),
                        label: &stage,
                        enabled: playable,
                        hint,
                        min_size: Vec2::new(168., 46.),
                    }
                    .show(ui, accent);
                    probe("play", play.rect);
                    if play.clicked() {
                        self.launch(ctx);
                    }
                    ui.add_space(14.);
                    let width = ui.available_width();
                    ui.allocate_ui_with_layout(
                        Vec2::new(width, 52.),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.horizontal(|ui| {
                                ui.label(
                                    RichText::new(
                                        self.selected()
                                            .map(|i| i.name.as_str())
                                            .unwrap_or("No instance"),
                                    )
                                    .strong()
                                    .size(15.),
                                );
                                if let Some(session) = self.accounts.get(self.account) {
                                    ui.label(
                                        RichText::new(format!("as {}", session.name))
                                            .color(MUTED)
                                            .size(12.),
                                    );
                                }
                                if !self.busy && !self.game {
                                    if let Some((reason, screen)) = blocker {
                                        if (Action {
                                            tone: Tone::Warn,
                                            icon: Some(Icon::Warning),
                                            label: reason,
                                            enabled: true,
                                            hint: "",
                                            min_size: Vec2::new(0., 26.),
                                        })
                                        .show(ui, accent)
                                        .clicked()
                                        {
                                            self.screen = screen;
                                        }
                                    }
                                    if self.game_exit.is_some_and(|c| c != 0) {
                                        if let Some(log) = self.game_log.clone() {
                                            if (Action {
                                                tone: Tone::Quiet,
                                                icon: Some(Icon::Folder),
                                                label: "Open log",
                                                enabled: true,
                                                hint: "",
                                                min_size: Vec2::new(0., 26.),
                                            })
                                            .show(ui, accent)
                                            .clicked()
                                            {
                                                open_path(&log);
                                            }
                                        }
                                    }
                                    if self.status_error {
                                        if (Action {
                                            tone: Tone::Quiet,
                                            icon: Some(Icon::Copy),
                                            label: "Copy error",
                                            enabled: true,
                                            hint: "",
                                            min_size: Vec2::new(0., 26.),
                                        })
                                        .show(ui, accent)
                                        .clicked()
                                        {
                                            ctx.copy_text(self.status.clone());
                                        }
                                    }
                                }
                            });
                            let (rect, response) =
                                ui.allocate_exact_size(Vec2::new(width, 30.), egui::Sense::hover());
                            let galley = ui.painter().layout(
                                self.status.clone(),
                                egui::FontId::proportional(12.),
                                Color32::PLACEHOLDER,
                                width,
                            );
                            let overflow = galley.size().y > rect.height() + 1.;
                            ui.painter().with_clip_rect(rect).galley(
                                rect.min,
                                galley,
                                if self.status_error { BAD } else { MUTED },
                            );
                            if overflow {
                                response.on_hover_text(&self.status);
                            }
                        },
                    );
                });
            });
    }
    fn sidebar(&mut self, ctx: &egui::Context) {
        let accent = self.accent();
        egui::SidePanel::left("navigation")
            .resizable(false)
            .exact_width(200.)
            .frame(
                egui::Frame::new()
                    .fill(SIDEBAR)
                    .inner_margin(egui::Margin::symmetric(18, 20)),
            )
            .show(ctx, |ui| {
                ui.add_space(10.);
                ui.horizontal(|ui| {
                    let (r, _) = ui.allocate_exact_size(Vec2::splat(27.), egui::Sense::hover());
                    block(ui.painter(), r, accent);
                    ui.label(RichText::new("hearth").size(26.).strong());
                });
                ui.add_space(6.);
                ui.label(RichText::new("YOUR WORLDS LIVE HERE").size(9.).color(MUTED));
                ui.add_space(30.);
                for (n, glyph, label) in [
                    (HOME, Icon::Home, "Home"),
                    (VERSIONS, Icon::Versions, "Versions"),
                    (ACCOUNTS, Icon::Accounts, "Accounts"),
                    (CONSOLE, Icon::Console, "Console"),
                    (SETTINGS, Icon::Settings, "Settings"),
                ] {
                    if nav_item(ui, accent, glyph, label, self.screen == n).clicked() {
                        self.screen = n;
                        self.worlds_for = None;
                    }
                    ui.add_space(4.);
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
    }
    /// Closes the topmost open dialog, if any. Wired to the Esc key.
    fn close_top_dialog(&mut self) {
        if self.new_instance.is_some() {
            self.new_instance = None;
        } else if self.change_version.is_some() {
            self.change_version = None;
        } else if self.delete_candidate.is_some() {
            self.delete_candidate = None;
        } else if self.prism.is_some() {
            self.prism = None;
        } else if self.delete_offer.is_some() {
            self.delete_offer = None;
        } else if self.install_plan.is_some() {
            self.install_plan = None;
        } else if self.remove_file.is_some() {
            self.remove_file = None;
        } else if self.worlds_for.is_some() {
            self.worlds_for = None;
        }
    }
    fn dialogs(&mut self, ctx: &egui::Context) {
        let accent = self.accent();
        let frame = egui::Frame::new()
            .fill(PANEL)
            .stroke(Stroke::new(1_f32, LINE))
            .corner_radius(12)
            .inner_margin(22.);
        if let Some(mut form) = self.new_instance.take() {
            // Once the list arrives, default to the latest stable release.
            if form.version.is_empty() {
                if let Some(latest) = latest_stable(&self.manifest) {
                    form.version = latest;
                }
            }
            let mut confirm = false;
            let mut cancel = false;
            let mut retry = false;
            let response = egui::Modal::new(egui::Id::new("new_instance"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(150))
                .show(ctx, |ui| {
                    ui.set_max_width(440.);
                    ui.heading("New instance");
                    ui.add_space(6.);
                    ui.label("Name");
                    ui.text_edit_singleline(&mut form.name);
                    ui.add_space(8.);
                    ui.label("Version");
                    retry |= version_picker(
                        ui,
                        accent,
                        &self.manifest,
                        &self.installed,
                        self.loading,
                        &mut form.version,
                        &mut form.show_prerelease,
                    );
                    ui.add_space(8.);
                    ui.label("RAM");
                    ui.add(
                        egui::Slider::new(&mut form.ram_mb, 512..=32768)
                            .text("MB of RAM")
                            .step_by(512.),
                    );
                    ui.label(
                        RichText::new(format!("{} GB", form.ram_mb / 1024))
                            .color(MUTED)
                            .size(12.),
                    );
                    ui.add_space(8.);
                    ui.label("Loader");
                    egui::ComboBox::from_id_salt("new_instance_loader")
                        .selected_text(loader_label(&form.loader))
                        .show_ui(ui, |ui| {
                            ui.selectable_value(&mut form.loader, "vanilla".to_owned(), "Vanilla");
                        });
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        if action(ui, accent, Tone::Plain, None, "Cancel", true, "").clicked() {
                            cancel = true;
                        }
                        let hint = if form.version.is_empty() {
                            "Choose a version first"
                        } else if form.name.trim().is_empty() {
                            "Give the instance a name"
                        } else {
                            ""
                        };
                        if action(
                            ui,
                            accent,
                            Tone::Primary,
                            None,
                            "Create",
                            form.can_create(),
                            hint,
                        )
                        .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if response.should_close() {
                cancel = true;
            }
            if retry {
                self.load_manifest(ctx);
            }
            if confirm {
                self.create_from_form(&form);
            } else if !cancel {
                self.new_instance = Some(form);
            }
        }
        if let Some(mut form) = self.change_version.take() {
            if form.version.is_empty() {
                if let Some(latest) = latest_stable(&self.manifest) {
                    form.version = latest;
                }
            }
            let instance_name = self
                .settings
                .instances
                .iter()
                .find(|i| i.id == form.instance_id)
                .map(|i| i.name.clone())
                .unwrap_or_default();
            let title = if instance_name.is_empty() {
                "Change version".to_owned()
            } else {
                format!("Change version for {instance_name}")
            };
            let mut confirm = false;
            let mut cancel = false;
            let mut retry = false;
            let response = egui::Modal::new(egui::Id::new("change_version"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(150))
                .show(ctx, |ui| {
                    ui.set_max_width(440.);
                    ui.heading(title);
                    ui.add_space(6.);
                    retry |= version_picker(
                        ui,
                        accent,
                        &self.manifest,
                        &self.installed,
                        self.loading,
                        &mut form.version,
                        &mut form.show_prerelease,
                    );
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        if action(ui, accent, Tone::Plain, None, "Cancel", true, "").clicked() {
                            cancel = true;
                        }
                        if action(
                            ui,
                            accent,
                            Tone::Primary,
                            None,
                            "Apply",
                            form.can_apply(),
                            "Choose a version first",
                        )
                        .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if response.should_close() {
                cancel = true;
            }
            if retry {
                self.load_manifest(ctx);
            }
            if confirm {
                self.apply_change_version(&form);
            } else if !cancel {
                self.change_version = Some(form);
            }
        }
        if let Some(i) = self.delete_candidate.clone() {
            let mut confirm = false;
            let response = egui::Modal::new(egui::Id::new("delete_instance"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(150))
                .show(ctx, |ui| {
                    ui.set_max_width(440.);
                    ui.heading("Permanently delete this instance?");
                    ui.add_space(6.);
                    ui.add(
                        egui::Label::new(format!(
                            "Delete {} and ALL its worlds, screenshots and settings? This cannot be undone. Export a backup first.",
                            i.name
                        ))
                        .wrap(),
                    );
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        if action(ui, accent, Tone::Plain, None, "Keep instance", true, "").clicked()
                        {
                            self.delete_candidate = None;
                        }
                        if action(
                            ui,
                            accent,
                            Tone::Danger,
                            Some(Icon::Trash),
                            "Delete permanently",
                            true,
                            "",
                        )
                        .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if response.should_close() {
                self.delete_candidate = None;
            }
            if confirm {
                let root = self.root.clone();
                self.busy = true;
                self.status_error = false;
                self.status = format!("Deleting {}…", i.name);
                self.delete_candidate = None;
                self.background(
                    move |tx, ctx| {
                        match hearth_core::instance::delete(&root, &i) {
                            Ok(()) => send(&tx, &ctx, Message::Deleted(i.id)),
                            Err(e) => send(&tx, &ctx, Message::Failure(e.to_string())),
                        }
                        send(&tx, &ctx, Message::Done);
                    },
                    ctx,
                );
            }
        }
        if let Some(path) = self.delete_offer.clone() {
            let mut confirm = false;
            let response = egui::Modal::new(egui::Id::new("delete_token_file"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(150))
                .show(ctx, |ui| {
                    ui.set_max_width(440.);
                    ui.heading("Token file imported");
                    ui.add_space(6.);
                    ui.add(
                        egui::Label::new(format!(
                            "{} was imported and is no longer needed. Delete the file from disk?",
                            path.display()
                        ))
                        .wrap(),
                    );
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        if action(ui, accent, Tone::Plain, None, "Keep the file", true, "")
                            .clicked()
                        {
                            self.delete_offer = None;
                        }
                        if action(
                            ui,
                            accent,
                            Tone::Danger,
                            Some(Icon::Trash),
                            "Delete the file",
                            true,
                            "",
                        )
                        .clicked()
                        {
                            confirm = true;
                        }
                    });
                });
            if response.should_close() {
                self.delete_offer = None;
            }
            if confirm {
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
        }
        if let Some(plan) = self.install_plan.clone() {
            let mut install = false;
            let response = egui::Modal::new(egui::Id::new("modrinth_install"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(150))
                .show(ctx, |ui| {
                    ui.set_max_width(440.);
                    ui.heading("Install from Modrinth?");
                    ui.add_space(6.);
                    for planned in &plan.files {
                        ui.label(format!("{} — {}", planned.title, planned.file.filename));
                    }
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        if action(ui, accent, Tone::Plain, None, "Cancel", true, "").clicked() {
                            self.install_plan = None;
                        }
                        if action(ui, accent, Tone::Primary, None, "Install", true, "").clicked() {
                            install = true;
                        }
                    });
                });
            if response.should_close() {
                self.install_plan = None;
            }
            if install {
                self.confirm_mod_install(ctx);
            }
        }
        if let Some((_kind, file_name)) = self.remove_file.clone() {
            let mut remove = false;
            let response = egui::Modal::new(egui::Id::new("modrinth_remove"))
                .frame(frame)
                .backdrop_color(Color32::from_black_alpha(150))
                .show(ctx, |ui| {
                    ui.set_max_width(440.);
                    ui.heading("Remove this file?");
                    ui.add_space(6.);
                    ui.add(
                        egui::Label::new(format!("Delete {file_name} from this instance?")).wrap(),
                    );
                    ui.add_space(14.);
                    ui.horizontal(|ui| {
                        if action(ui, accent, Tone::Plain, None, "Keep it", true, "").clicked() {
                            self.remove_file = None;
                        }
                        if action(
                            ui,
                            accent,
                            Tone::Danger,
                            Some(Icon::Trash),
                            "Remove",
                            true,
                            "",
                        )
                        .clicked()
                        {
                            remove = true;
                        }
                    });
                });
            if response.should_close() {
                self.remove_file = None;
            }
            if remove {
                self.remove_mod_file(ctx);
            }
        }
    }
    fn drain(&mut self, ctx: &egui::Context) {
        while let Ok(m) = self.rx.try_recv() {
            match m {
                Message::Manifest(m) => {
                    let n = m.versions.len();
                    self.manifest = m;
                    if self.status == LOADING_VERSIONS {
                        self.status = format!("Loaded {n} official versions.");
                    }
                }
                Message::Installed(set) => self.installed = set,
                Message::Accounts(a) => {
                    self.accounts = a;
                    #[cfg(feature = "mock-auth")]
                    if self.accounts.is_empty() {
                        self.accounts.push(hearth_auth::mock_session());
                    }
                    self.account = self.account.min(self.accounts.len().saturating_sub(1));
                }
                Message::Status(s) => {
                    if s == "Starting Java" {
                        self.launch_stage = s.clone();
                    }
                    self.status = s;
                    self.status_error = false;
                }
                Message::Failure(s) => {
                    self.mods_busy = false;
                    self.record_play_time();
                    self.launch_stage.clear();
                    self.status = s;
                    self.status_error = true;
                }
                Message::Prism(result) => match result {
                    Ok(found) => {
                        self.status_error = false;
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
                Message::Picked(what, path) => {
                    self.picking = false;
                    let Some(path) = path else {
                        continue;
                    };
                    let text = path.display().to_string();
                    match what {
                        Pick::PrismFolder => self.settings.prism_dir = text,
                        Pick::HelperJar => self.settings.helper_jar = text,
                        Pick::HelperJava => self.settings.helper_java = text,
                        Pick::GameJava => self.settings.java = text,
                        Pick::TokenFile => self.token_file = text,
                        Pick::Archive => self.archive = text,
                    }
                    if !matches!(what, Pick::TokenFile | Pick::Archive) {
                        self.persist();
                        self.check(
                            match what {
                                Pick::PrismFolder => Check::Prism,
                                Pick::GameJava => Check::GameJava,
                                _ => Check::SignIn,
                            },
                            ctx,
                        );
                    }
                }
                Message::Checked(what, result) => {
                    self.checking[what.slot()] = false;
                    self.checks[what.slot()] = Some(result);
                }
                Message::Progress(n, total) => {
                    self.progress = n as f32 / total.max(1) as f32;
                    // File counts belong to the checking stage; later stages
                    // (starting Java) keep their own label.
                    if self.launch_stage.starts_with("Checking files") {
                        self.launch_stage = checking_label(n, total);
                        self.status = self.launch_stage.clone();
                    }
                }
                Message::Device(url, code) => self.device = Some((url, code)),
                Message::Done => {
                    self.busy = false;
                    self.launch_stage.clear();
                    self.loading = false;
                    self.device = None;
                }
                Message::ModsSearched(hits) => {
                    self.search_hits = hits;
                }
                Message::ModsPlan(plan) => {
                    self.install_plan = Some(plan);
                }
                Message::ModsRefreshed(records) => {
                    self.installed_records = records;
                }
                Message::ModsFinished => {
                    self.mods_busy = false;
                }
                Message::Log(s) => {
                    if self.logs.len() >= 2000 {
                        self.logs.pop_front();
                    }
                    self.logs.push_back(s);
                }
                Message::Started(log_path) => {
                    self.game = true;
                    self.busy = false;
                    self.game_since = Some(Instant::now());
                    self.game_log = Some(log_path);
                    self.game_exit = None;
                    self.launch_stage = "Game running".into();
                    self.installed = installed_versions(&self.root);
                    self.status_error = false;
                    self.status = "Game running".into();
                }
                Message::Exited(code) => {
                    self.game = false;
                    self.record_play_time();
                    self.game_instance = None;
                    self.launch_stage.clear();
                    self.game_exit = Some(code);
                    self.status_error = code != 0;
                    self.status = if code == 0 {
                        "Welcome home.".into()
                    } else {
                        format!("Game exited with code {code}")
                    };
                }
                Message::Deleted(id) => {
                    self.settings.instances.retain(|i| i.id != id);
                    self.settings.selected = self
                        .settings
                        .instances
                        .first()
                        .map(|i| i.id.clone())
                        .unwrap_or_default();
                    self.persist();
                    self.status_error = false;
                    self.status = "Instance deleted.".into();
                }
                Message::Instance(i) => {
                    self.status_error = false;
                    self.status = format!("{} is ready.", i.name);
                    self.settings.selected = i.id.clone();
                    self.settings.instances.push(i);
                    self.persist();
                }
            }
        }
    }
}
impl eframe::App for Hearth {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ui(ctx);
    }
}
impl Hearth {
    pub fn ui(&mut self, ctx: &egui::Context) {
        self.drain(ctx);
        if self.smoke {
            if self.started.elapsed() > Duration::from_secs(2) {
                ctx.send_viewport_cmd(egui::ViewportCommand::Close);
            }
            ctx.request_repaint_after(Duration::from_millis(100));
        }
        self.launch_bar(ctx);
        self.sidebar(ctx);
        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(BG).inner_margin(28.))
            .show(ctx, |ui| {
                if self.worlds_for.is_some() {
                    egui::ScrollArea::vertical().show(ui, |ui| self.worlds_ui(ui, ctx));
                } else {
                    match self.screen {
                        HOME => {
                            egui::ScrollArea::vertical().show(ui, |ui| self.home(ui, ctx));
                        }
                        VERSIONS => self.versions(ui, ctx),
                        ACCOUNTS => {
                            egui::ScrollArea::vertical().show(ui, |ui| self.accounts_ui(ui, ctx));
                        }
                        CONSOLE => self.console(ui, ctx),
                        _ => self.settings_ui(ui, ctx),
                    }
                }
            });
        if ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.close_top_dialog();
        }
        self.dialogs(ctx);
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
                    send(&tx, &ctx, Message::Installed(installed_versions(&root)));
                },
                ctx,
            );
            self.load_manifest(ctx);
        }
    }
}

/// A pixel-art icon, drawn as a grid of squares so it never depends on a font glyph.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Icon {
    Home,
    Versions,
    Accounts,
    Console,
    Settings,
    Play,
    Plus,
    Folder,
    Check,
    Cross,
    Warning,
    Trash,
    Copy,
    Export,
    Import,
    Search,
    Reload,
    Key,
    Power,
}
impl Icon {
    /// `#` is the full colour, `+` a shade of it and `.` empty.
    fn rows(self) -> &'static [&'static str] {
        match self {
            Self::Home => &[
                "....#....",
                "...###...",
                "..#####..",
                ".#######.",
                "#########",
                ".#######.",
                ".##+++##.",
                ".##+++##.",
                ".##+++##.",
            ],
            Self::Versions => &[
                ".........",
                "##.++++++",
                ".........",
                "##.++++++",
                ".........",
                "##.++++++",
                ".........",
                "##.++++++",
                ".........",
            ],
            Self::Accounts => &[
                "...###...",
                "..#####..",
                "..#####..",
                "...###...",
                ".........",
                "..#####..",
                ".#######.",
                ".#######.",
                ".#######.",
            ],
            Self::Console => &[
                "#########",
                "#.......#",
                "#.##....#",
                "#...##..#",
                "#.....##.",
                "#...##..#",
                "#.##..###",
                "#.......#",
                "#########",
            ],
            Self::Settings => &[
                "...###...",
                ".#.###.#.",
                ".#######.",
                "..#####..",
                "###.#.###",
                "..#####..",
                ".#######.",
                ".#.###.#.",
                "...###...",
            ],
            Self::Play => &[
                ".##......",
                ".####....",
                ".######..",
                ".########",
                ".########",
                ".########",
                ".######..",
                ".####....",
                ".##......",
            ],
            Self::Plus => &[
                "....#....",
                "....#....",
                "....#....",
                "....#....",
                "#########",
                "....#....",
                "....#....",
                "....#....",
                "....#....",
            ],
            Self::Folder => &[
                ".####....",
                "#####....",
                "#########",
                "#########",
                "#########",
                "#########",
                "#########",
                "#########",
                ".#######.",
            ],
            Self::Check => &[
                "........#",
                ".......##",
                "......##.",
                ".....##..",
                "#...##...",
                "##.##....",
                ".###.....",
                "..#......",
                ".........",
            ],
            Self::Cross => &[
                "#.......#",
                "##.....##",
                ".##...##.",
                "..##.##..",
                "...###...",
                "..##.##..",
                ".##...##.",
                "##.....##",
                "#.......#",
            ],
            Self::Warning => &[
                "....#....",
                "....#....",
                "...###...",
                "...###...",
                "...###...",
                "...###...",
                "...###...",
                ".........",
                "...###...",
            ],
            Self::Trash => &[
                "...###...",
                "#########",
                ".........",
                ".#######.",
                ".#+#+#+#.",
                ".#+#+#+#.",
                ".#+#+#+#.",
                ".#######.",
                "..#####..",
            ],
            Self::Copy => &[
                "#####....",
                "##.......",
                "##.#####.",
                "##.#...#.",
                "##.#...#.",
                "##.#...#.",
                "#####...#.",
                "...#...#.",
                "...#####.",
            ],
            Self::Export => &[
                "....#....",
                "...###...",
                "..#####..",
                "....#....",
                "....#....",
                ".#######.",
                ".#.....#.",
                ".#.....#.",
                ".#######.",
            ],
            Self::Import => &[
                "....#....",
                "....#....",
                "....#....",
                "..#####..",
                "...###...",
                "....#....",
                ".#######.",
                ".#.....#.",
                ".#######.",
            ],
            Self::Search => &[
                ".#####...",
                "#.....#..",
                "#.....#..",
                "#.....#..",
                ".#####...",
                "....##...",
                ".....##..",
                "......##.",
                ".......##",
            ],
            Self::Reload => &[
                "..####.#.",
                ".#....##.",
                "#.....###",
                "#.......#",
                "#.......#",
                "#.......#",
                ".#.....#.",
                "..#####..",
                ".........",
            ],
            Self::Key => &[
                ".####....",
                "#....#...",
                "#....#...",
                ".####....",
                "..#......",
                "..#####..",
                "..#......",
                "..####...",
                "..#......",
            ],
            Self::Power => &[
                "..#####..",
                ".#.....#.",
                ".#..#..#.",
                "....#....",
                "....#....",
                "....#....",
                ".#..#..#.",
                ".#.....#.",
                "..#####..",
            ],
        }
    }
}
fn icon(p: &egui::Painter, rect: Rect, glyph: Icon, color: Color32) {
    let rows = glyph.rows();
    let cols = rows.iter().map(|r| r.len()).max().unwrap_or(1) as f32;
    // Whole physical pixels keep the squares crisp at any scale factor.
    let ppp = p.pixels_per_point();
    let cell = ((rect.width() / cols).min(rect.height() / rows.len() as f32) * ppp)
        .round()
        .max(1.)
        / ppp;
    let origin = rect.center() - Vec2::new(cols, rows.len() as f32) * cell * 0.5;
    let origin = Pos2::new(
        (origin.x * ppp).round() / ppp,
        (origin.y * ppp).round() / ppp,
    );
    for (y, row) in rows.iter().enumerate() {
        let bytes = row.as_bytes();
        let mut x = 0;
        while x < bytes.len() {
            let mut end = x + 1;
            while end < bytes.len() && bytes[end] == bytes[x] {
                end += 1;
            }
            let shade = match bytes[x] {
                b'#' => 1.,
                b'+' => 0.5,
                _ => 0.,
            };
            if shade > 0. {
                let cell_rect = Rect::from_min_max(
                    origin + Vec2::new(x as f32 * cell, y as f32 * cell),
                    origin + Vec2::new(end as f32 * cell, (y + 1) as f32 * cell),
                );
                p.rect_filled(
                    cell_rect,
                    CornerRadius::ZERO,
                    if shade >= 1. {
                        color
                    } else {
                        color.gamma_multiply(shade)
                    },
                );
            }
            x = end;
        }
    }
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tone {
    Primary,
    Plain,
    Quiet,
    Warn,
    Danger,
}
/// A button drawn from scratch so its states, icon and label stay consistent.
struct Action<'a> {
    tone: Tone,
    icon: Option<Icon>,
    label: &'a str,
    enabled: bool,
    /// Shown on hover while the action is unavailable.
    hint: &'a str,
    min_size: Vec2,
}
impl Action<'_> {
    fn show(self, ui: &mut egui::Ui, accent: Color32) -> egui::Response {
        let galley = ui.painter().layout_no_wrap(
            self.label.to_owned(),
            egui::FontId::proportional(14.),
            Color32::PLACEHOLDER,
        );
        let icon_size = 18.;
        let gap = if self.icon.is_some() { 8. } else { 0. };
        let size = Vec2::new(
            (galley.size().x + icon_size + gap + 28.).max(self.min_size.x),
            (galley.size().y + 16.).max(self.min_size.y),
        );
        let sense = if self.enabled {
            egui::Sense::click()
        } else {
            egui::Sense::hover()
        };
        let (rect, response) = ui.allocate_exact_size(size, sense);
        let hovered = self.enabled && response.hovered();
        let pressed = self.enabled && response.is_pointer_button_down_on();
        let (fill, stroke, fg) = match self.tone {
            Tone::Primary => {
                let fill = if !self.enabled {
                    RAISED
                } else if pressed {
                    accent.gamma_multiply(0.82)
                } else if hovered {
                    accent.gamma_multiply(1.1)
                } else {
                    accent
                };
                (fill, Stroke::NONE, if self.enabled { BG } else { DIM })
            }
            Tone::Plain => {
                let fill = if pressed {
                    Color32::from_rgb(52, 60, 61)
                } else if hovered {
                    Color32::from_rgb(46, 53, 54)
                } else {
                    RAISED
                };
                (
                    fill,
                    Stroke::new(1_f32, LINE),
                    if self.enabled { TEXT } else { DIM },
                )
            }
            Tone::Quiet => {
                let fill = if pressed {
                    RAISED
                } else if hovered {
                    Color32::from_rgb(32, 38, 39)
                } else {
                    Color32::TRANSPARENT
                };
                let fg = if !self.enabled {
                    DIM
                } else if hovered {
                    TEXT
                } else {
                    MUTED
                };
                (fill, Stroke::NONE, fg)
            }
            Tone::Warn => {
                let fill = if pressed {
                    Color32::from_rgb(60, 50, 36)
                } else if hovered {
                    Color32::from_rgb(48, 42, 33)
                } else {
                    Color32::TRANSPARENT
                };
                (fill, Stroke::NONE, WARN)
            }
            Tone::Danger => {
                let fill = if pressed {
                    Color32::from_rgb(96, 44, 40)
                } else if hovered {
                    Color32::from_rgb(70, 36, 34)
                } else {
                    Color32::TRANSPARENT
                };
                let stroke = Stroke::new(
                    1_f32,
                    if self.enabled {
                        BAD.gamma_multiply(0.6)
                    } else {
                        LINE
                    },
                );
                (fill, stroke, if self.enabled { BAD } else { DIM })
            }
        };
        let p = ui.painter();
        p.rect(rect, 8., fill, stroke, egui::StrokeKind::Inside);
        if self.enabled && response.has_focus() {
            p.rect_stroke(
                rect.expand(2.),
                10.,
                Stroke::new(1.5_f32, accent),
                egui::StrokeKind::Outside,
            );
        }
        let mut x = rect.center().x - (galley.size().x + icon_size + gap) / 2.;
        if let Some(glyph) = self.icon {
            icon(
                p,
                Rect::from_min_size(
                    Pos2::new(x, rect.center().y - icon_size / 2.),
                    Vec2::splat(icon_size),
                ),
                glyph,
                fg,
            );
            x += icon_size + gap;
        }
        p.galley(
            Pos2::new(x, rect.center().y - galley.size().y / 2.),
            galley,
            fg,
        );
        if self.enabled || self.hint.is_empty() {
            response
        } else {
            response.on_hover_text(self.hint)
        }
    }
}
fn action(
    ui: &mut egui::Ui,
    accent: Color32,
    tone: Tone,
    icon: Option<Icon>,
    label: &str,
    enabled: bool,
    hint: &str,
) -> egui::Response {
    Action {
        tone,
        icon,
        label,
        enabled,
        hint,
        min_size: Vec2::ZERO,
    }
    .show(ui, accent)
}
fn nav_item(
    ui: &mut egui::Ui,
    accent: Color32,
    glyph: Icon,
    label: &str,
    active: bool,
) -> egui::Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.), egui::Sense::click());
    let p = ui.painter();
    if active {
        p.rect_filled(rect, 8., SELECTED);
        p.rect_filled(
            Rect::from_min_size(
                rect.min + Vec2::new(0., 9.),
                Vec2::new(3., rect.height() - 18.),
            ),
            1.5,
            accent,
        );
    } else if response.hovered() {
        p.rect_filled(rect, 8., Color32::from_rgb(31, 37, 38));
    }
    let fg = if active {
        accent
    } else if response.hovered() {
        TEXT
    } else {
        MUTED
    };
    icon(
        p,
        Rect::from_min_size(
            Pos2::new(rect.min.x + 12., rect.center().y - 9.),
            Vec2::splat(18.),
        ),
        glyph,
        fg,
    );
    let galley = p.layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(15.),
        Color32::PLACEHOLDER,
    );
    p.galley(
        Pos2::new(rect.min.x + 42., rect.center().y - galley.size().y / 2.),
        galley,
        fg,
    );
    response
}
fn filter_chip(ui: &mut egui::Ui, accent: Color32, label: &str, active: bool) -> egui::Response {
    let galley = ui.painter().layout_no_wrap(
        label.to_owned(),
        egui::FontId::proportional(13.),
        Color32::PLACEHOLDER,
    );
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(galley.size().x + 24., 28.), egui::Sense::click());
    let (fill, fg) = if active {
        (accent.gamma_multiply(0.22), accent)
    } else if response.hovered() {
        (RAISED, TEXT)
    } else {
        (Color32::TRANSPARENT, MUTED)
    };
    let p = ui.painter();
    p.rect(
        rect,
        14.,
        fill,
        Stroke::new(1_f32, if active { accent } else { LINE }),
        egui::StrokeKind::Inside,
    );
    p.galley(
        Pos2::new(
            rect.center().x - galley.size().x / 2.,
            rect.center().y - galley.size().y / 2.,
        ),
        galley,
        fg,
    );
    response
}
fn chip_width(ui: &egui::Ui, text: &str) -> f32 {
    ui.painter()
        .layout_no_wrap(
            text.to_owned(),
            egui::FontId::proportional(11.),
            Color32::PLACEHOLDER,
        )
        .size()
        .x
        + 14.
}
/// Paints a small rounded label whose left edge is at `left`; returns its width.
fn chip(ui: &egui::Ui, left: f32, center_y: f32, text: &str, color: Color32) -> f32 {
    let galley = ui.painter().layout_no_wrap(
        text.to_owned(),
        egui::FontId::proportional(11.),
        Color32::PLACEHOLDER,
    );
    let width = galley.size().x + 14.;
    let rect = Rect::from_min_max(
        Pos2::new(left, center_y - 9.),
        Pos2::new(left + width, center_y + 9.),
    );
    let p = ui.painter();
    p.rect_filled(rect, 9., color.gamma_multiply(0.16));
    p.rect_stroke(
        rect,
        9.,
        Stroke::new(1_f32, color.gamma_multiply(0.5)),
        egui::StrokeKind::Inside,
    );
    p.galley(
        Pos2::new(rect.min.x + 7., center_y - galley.size().y / 2.),
        galley,
        color,
    );
    width
}
/// Lays out one line of text, shortening it with an ellipsis when it is too wide.
fn clipped(
    ui: &egui::Ui,
    text: &str,
    size: f32,
    max_width: f32,
) -> std::sync::Arc<egui::text::Galley> {
    let font = egui::FontId::proportional(size);
    let painter = ui.painter();
    let galley = painter.layout_no_wrap(text.to_owned(), font.clone(), Color32::PLACEHOLDER);
    if galley.size().x <= max_width {
        return galley;
    }
    let mut chars: Vec<char> = text.chars().collect();
    while !chars.is_empty() {
        chars.pop();
        let mut short: String = chars.iter().collect();
        short.push('…');
        let galley = painter.layout_no_wrap(short, font.clone(), Color32::PLACEHOLDER);
        if galley.size().x <= max_width {
            return galley;
        }
    }
    painter.layout_no_wrap("…".to_owned(), font, Color32::PLACEHOLDER)
}
/// A chip that takes part in the layout, for use inside rows.
fn chip_inline(ui: &mut egui::Ui, text: &str, color: Color32) {
    let width = chip_width(ui, text);
    let (rect, _) = ui.allocate_exact_size(Vec2::new(width, 18.), egui::Sense::hover());
    chip(ui, rect.min.x, rect.center().y, text, color);
}
fn kind_of(v: &VersionEntry) -> (&'static str, Color32) {
    match v.kind.as_str() {
        "release" => ("Release", GOOD),
        "snapshot" => ("Snapshot", WARN),
        "old_alpha" | "old_beta" => ("Alpha / Beta", Color32::from_rgb(143, 160, 219)),
        _ => ("Other", MUTED),
    }
}
/// The newest stable release in the manifest (entries are newest-first).
fn latest_stable(manifest: &Manifest) -> Option<String> {
    manifest
        .versions
        .iter()
        .find(|v| v.kind == "release")
        .map(|v| v.id.clone())
}
/// Versions offered in the instance dialogs: stable releases only, unless
/// the user asked to see snapshots and release candidates too.
fn dialog_versions(manifest: &Manifest, show_prerelease: bool) -> Vec<&VersionEntry> {
    manifest
        .versions
        .iter()
        .filter(|v| show_prerelease || v.kind == "release")
        .collect()
}
fn next_world_name(instances: &[Instance]) -> String {
    let mut n = 1;
    loop {
        let name = format!("World {n}");
        if !instances.iter().any(|i| i.name == name) {
            return name;
        }
        n += 1;
    }
}
fn loader_label(loader: &str) -> &str {
    match loader {
        "vanilla" | "" => "Vanilla",
        other => other,
    }
}
/// The version list shared by the "New instance" and "Change version"
/// dialogs. Returns true when the user asked to retry a failed load.
fn version_picker(
    ui: &mut egui::Ui,
    accent: Color32,
    manifest: &Manifest,
    installed: &HashSet<String>,
    loading: bool,
    version: &mut String,
    show_prerelease: &mut bool,
) -> bool {
    let mut retry = false;
    ui.checkbox(show_prerelease, "Show snapshots & release candidates");
    ui.add_space(4.);
    if manifest.versions.is_empty() {
        if loading {
            ui.label(RichText::new(LOADING_VERSIONS).color(MUTED));
        } else {
            ui.label(
                RichText::new("The version list failed to load. Check your connection.").color(BAD),
            );
            ui.add_space(4.);
            if action(
                ui,
                accent,
                Tone::Plain,
                Some(Icon::Reload),
                "Retry",
                true,
                "",
            )
            .clicked()
            {
                retry = true;
            }
        }
        return retry;
    }
    ui.label(
        RichText::new(format!(
            "Version: {}",
            if version.is_empty() {
                "none chosen"
            } else {
                version.as_str()
            }
        ))
        .color(MUTED),
    );
    ui.add_space(4.);
    egui::ScrollArea::vertical()
        .max_height(180.)
        .show(ui, |ui| {
            for entry in dialog_versions(manifest, *show_prerelease) {
                let selected = entry.id == *version;
                if version_row(
                    ui,
                    accent,
                    entry,
                    selected,
                    installed.contains(&entry.id),
                    true,
                )
                .clicked()
                {
                    *version = entry.id.clone();
                }
            }
        });
    retry
}
fn version_row(
    ui: &mut egui::Ui,
    accent: Color32,
    v: &VersionEntry,
    selected: bool,
    installed: bool,
    enabled: bool,
) -> egui::Response {
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 38.), sense);
    let hovered = enabled && response.hovered();
    let p = ui.painter();
    if selected {
        p.rect_filled(rect, 8., SELECTED);
        p.rect_filled(
            Rect::from_min_size(
                rect.min + Vec2::new(0., 8.),
                Vec2::new(3., rect.height() - 16.),
            ),
            1.5,
            accent,
        );
    } else if hovered {
        p.rect_filled(rect, 8., Color32::from_rgb(30, 36, 37));
    }
    let fg = if enabled { TEXT } else { DIM };
    let galley = clipped(ui, &v.id, 16., rect.width() - 190.);
    p.galley(
        Pos2::new(rect.min.x + 14., rect.center().y - galley.size().y / 2.),
        galley,
        fg,
    );
    let mut right = rect.max.x - 12.;
    if selected {
        icon(
            p,
            Rect::from_min_size(
                Pos2::new(right - 18., rect.center().y - 9.),
                Vec2::splat(18.),
            ),
            Icon::Check,
            accent,
        );
        right -= 26.;
    }
    let (kind, color) = kind_of(v);
    right -= chip(
        ui,
        right - chip_width(ui, kind),
        rect.center().y,
        kind,
        color,
    );
    if installed {
        right -= 6.;
        chip(
            ui,
            right - chip_width(ui, "Installed"),
            rect.center().y,
            "Installed",
            GOOD,
        );
    }
    response
}
/// A full-width card with a title, used for each group of settings.
fn section(ui: &mut egui::Ui, title: &str, add: impl FnOnce(&mut egui::Ui)) {
    ui.add_space(4.);
    egui::Frame::new()
        .fill(PANEL)
        .stroke(Stroke::new(1_f32, LINE))
        .corner_radius(10)
        .inner_margin(16.)
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(RichText::new(title).size(17.).strong());
            ui.add_space(8.);
            add(ui);
        });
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
fn block_color(id: &str) -> Color32 {
    const PALETTE: [Color32; 4] = [
        Color32::from_rgb(109, 139, 94),
        Color32::from_rgb(94, 141, 138),
        Color32::from_rgb(120, 128, 190),
        Color32::from_rgb(186, 126, 150),
    ];
    PALETTE[hash(id) % PALETTE.len()]
}
fn hash(text: &str) -> usize {
    text.bytes()
        .fold(0usize, |a, b| a.wrapping_mul(31).wrapping_add(b as usize))
}
/// A small pixel-art player face, coloured from the account id.
fn avatar(p: &egui::Painter, rect: Rect, uuid: &str) {
    const FACE: [&str; 8] = [
        "HHHHHHHH", "HHHHHHHH", "HSSSSSSH", "SSSSSSSS", "SWBSSBWS", "SSSSSSSS", "SSMMMSSS",
        "SSSSSSSS",
    ];
    const HAIR: [Color32; 4] = [
        Color32::from_rgb(74, 58, 44),
        Color32::from_rgb(52, 66, 84),
        Color32::from_rgb(96, 60, 48),
        Color32::from_rgb(58, 70, 52),
    ];
    let hair = HAIR[hash(uuid) % HAIR.len()];
    let cell = rect.width() / 8.;
    p.rect_filled(rect, 6., Color32::from_rgb(34, 40, 41));
    for (y, row) in FACE.iter().enumerate() {
        for (x, c) in row.bytes().enumerate() {
            let color = match c {
                b'H' => hair,
                b'S' => Color32::from_rgb(198, 152, 116),
                b'W' => Color32::WHITE,
                b'B' => Color32::from_rgb(70, 90, 160),
                _ => Color32::from_rgb(120, 70, 62),
            };
            p.rect_filled(
                Rect::from_min_size(
                    rect.min + Vec2::new(x as f32 * cell, y as f32 * cell),
                    Vec2::splat(cell),
                ),
                CornerRadius::ZERO,
                color,
            );
        }
    }
}
/// The hero picture: a dusk sky, a low sun, layered hills and one lit cabin.
fn landscape(p: &egui::Painter, r: Rect) {
    let p = p.with_clip_rect(r);
    for (n, (red, green, blue)) in [(34, 52, 50), (38, 58, 55), (42, 63, 59), (46, 68, 62)]
        .into_iter()
        .enumerate()
    {
        let top = r.top() + r.height() * n as f32 / 4.;
        p.rect_filled(
            Rect::from_min_max(
                Pos2::new(r.left(), top),
                Pos2::new(r.right(), top + r.height() / 4. + 1.),
            ),
            CornerRadius::ZERO,
            Color32::from_rgb(red, green, blue),
        );
    }
    let sun = Rect::from_min_size(Pos2::new(r.right() - 96., r.top() + 26.), Vec2::splat(30.));
    p.rect_filled(
        sun.expand(6.),
        CornerRadius::ZERO,
        Color32::from_rgba_unmultiplied(211, 179, 119, 36),
    );
    p.rect_filled(sun, CornerRadius::ZERO, Color32::from_rgb(211, 179, 119));
    for n in 0..9 {
        let pos = Pos2::new(
            r.right() - 60. - ((n * 53) % 260) as f32,
            r.top() + 14. + ((n * 29) % 70) as f32,
        );
        p.rect_filled(
            Rect::from_min_size(pos, Vec2::splat(2.)),
            CornerRadius::ZERO,
            Color32::from_rgba_unmultiplied(205, 223, 204, 120),
        );
    }
    let cell = 24.;
    let base = r.right() - 18. * cell;
    for (layer, (red, green, blue)) in [(64, 90, 82), (54, 80, 68), (44, 69, 57), (34, 57, 47)]
        .into_iter()
        .enumerate()
    {
        for x in 0..18 {
            let height = (((x * 7 + layer * 11) % 13) as f32) * 4. + layer as f32 * 20.;
            let left = base + x as f32 * cell;
            p.rect_filled(
                Rect::from_min_max(
                    Pos2::new(left, r.bottom() - height - 26.),
                    Pos2::new(left + cell, r.bottom()),
                ),
                CornerRadius::ZERO,
                Color32::from_rgb(red, green, blue),
            );
        }
    }
    p.rect_filled(
        Rect::from_min_max(
            Pos2::new(r.left(), r.bottom() - 8.),
            Pos2::new(r.right(), r.bottom()),
        ),
        CornerRadius::ZERO,
        Color32::from_rgb(30, 52, 43),
    );
    let cabin = Pos2::new(base + 4. * cell, r.bottom() - 8.);
    for (n, width) in [8., 24., 40., 48.].into_iter().enumerate() {
        p.rect_filled(
            Rect::from_min_size(
                Pos2::new(cabin.x + (48. - width) / 2., cabin.y - 42. + n as f32 * 4.),
                Vec2::new(width, 4.),
            ),
            CornerRadius::ZERO,
            Color32::from_rgb(88, 60, 48),
        );
    }
    p.rect_filled(
        Rect::from_min_size(Pos2::new(cabin.x + 4., cabin.y - 26.), Vec2::new(40., 26.)),
        CornerRadius::ZERO,
        Color32::from_rgb(112, 82, 60),
    );
    p.rect_filled(
        Rect::from_min_size(Pos2::new(cabin.x + 10., cabin.y - 20.), Vec2::splat(10.)),
        CornerRadius::ZERO,
        Color32::from_rgb(237, 190, 110),
    );
    p.rect_filled(
        Rect::from_min_size(Pos2::new(cabin.x + 28., cabin.y - 20.), Vec2::new(10., 20.)),
        CornerRadius::ZERO,
        Color32::from_rgb(74, 52, 42),
    );
    for n in 0..12 {
        let pos = Pos2::new(
            base + ((n * 43) % 430) as f32,
            r.bottom() - ((n * 23) % 90) as f32 - 14.,
        );
        p.rect_filled(
            Rect::from_min_size(pos, Vec2::splat(3.)),
            CornerRadius::ZERO,
            Color32::from_rgb(155, 169, 104),
        );
    }
}
fn finish_pick(
    what: Pick,
    chosen: Option<rfd::FileHandle>,
    tx: &mpsc::Sender<Message>,
    ctx: &egui::Context,
) {
    send(
        tx,
        ctx,
        Message::Picked(what, chosen.map(|file| file.path().to_path_buf())),
    );
}
fn contains_ignore_case(haystack: &str, needle: &str) -> bool {
    let n = needle.as_bytes();
    n.is_empty()
        || (haystack.len() >= n.len()
            && haystack
                .as_bytes()
                .windows(n.len())
                .any(|w| w.eq_ignore_ascii_case(n)))
}
fn installed_versions(root: &Path) -> HashSet<String> {
    std::fs::read_dir(root.join("versions"))
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().join("installed.json").is_file())
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .collect()
}
/// The folder a file picker should open in: the current value, or its parent.
fn start_dir(current: &str) -> Option<PathBuf> {
    let path = Path::new(hearth_auth::paths::clean(current));
    if path.is_dir() {
        Some(path.to_path_buf())
    } else {
        path.parent().filter(|p| p.is_dir()).map(Path::to_path_buf)
    }
}
struct Wake(std::thread::Thread);
impl std::task::Wake for Wake {
    fn wake(self: std::sync::Arc<Self>) {
        self.0.unpark();
    }
}
/// Waits for a future on the current thread. The file picker futures are created
/// and polled on the same worker thread, so they never need to be `Send`.
fn block_on<F: std::future::Future>(future: F) -> F::Output {
    let mut future = Box::pin(future);
    let waker = std::task::Waker::from(std::sync::Arc::new(Wake(std::thread::current())));
    let mut cx = std::task::Context::from_waker(&waker);
    loop {
        match future.as_mut().poll(&mut cx) {
            std::task::Poll::Ready(value) => return value,
            std::task::Poll::Pending => std::thread::park(),
        }
    }
}
fn is_guid(value: &str) -> bool {
    let groups = [8usize, 4, 4, 4, 12];
    let mut parts = value.split('-');
    groups.iter().all(|len| {
        parts
            .next()
            .is_some_and(|part| part.len() == *len && part.bytes().all(|b| b.is_ascii_hexdigit()))
    }) && parts.next().is_none()
}
fn spawn_problem(
    program: &hearth_auth::JavaProgram,
    error: &std::io::Error,
) -> hearth_auth::SetupError {
    match (program, error.kind()) {
        (hearth_auth::JavaProgram::OnPath(name), std::io::ErrorKind::NotFound) => {
            hearth_auth::SetupError::JavaNotOnPath { name: name.clone() }
        }
        (hearth_auth::JavaProgram::File(path), std::io::ErrorKind::NotFound) => {
            hearth_auth::SetupError::JavaMissing { path: path.clone() }
        }
        (hearth_auth::JavaProgram::File(path), std::io::ErrorKind::PermissionDenied) => {
            hearth_auth::SetupError::JavaNotExecutable { path: path.clone() }
        }
        (_, std::io::ErrorKind::PermissionDenied) => hearth_auth::SetupError::Spawn {
            program: program.display(),
            reason: "permission denied",
        },
        _ => hearth_auth::SetupError::Spawn {
            program: program.display(),
            reason: "the system reported an unexpected failure",
        },
    }
}
/// Opens a file with the platform's default application.
fn open_path(path: &Path) {
    #[allow(unused_mut)]
    let mut command = match std::env::consts::OS {
        "windows" => {
            let mut command = std::process::Command::new("cmd");
            command.arg("/C").arg("start").arg("").arg(path);
            command
        }
        "macos" => {
            let mut command = std::process::Command::new("open");
            command.arg(path);
            command
        }
        _ => {
            let mut command = std::process::Command::new("xdg-open");
            command.arg(path);
            command
        }
    };
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    }
    let _ = command.spawn();
}
/// Whether a Minecraft version supports `--quickPlaySingleplayer`
/// (1.20 and newer). Dotted releases compare numerically; week-based
/// snapshots like `24w14a` count as newer than any 1.x release.
fn mc_at_least_1_20(version: &str) -> bool {
    let mut parts = version.split('.');
    let Some(major) = parts
        .next()
        .map(|s| {
            s.chars()
                .take_while(|c| c.is_ascii_digit())
                .collect::<String>()
        })
        .and_then(|s| s.parse::<u32>().ok())
    else {
        return false;
    };
    if major != 1 {
        return major > 1;
    }
    let minor = parts
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    minor >= 20
}
/// "Played 3 h 12 min" for a total play time, or "Never played" at zero.
fn played_label(secs: u64) -> String {
    if secs == 0 {
        "Never played".into()
    } else if secs >= 3600 {
        format!("Played {} h {} min", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("Played {} min", secs / 60)
    } else {
        "Played under a minute".into()
    }
}
/// Card navigation wraps around: next past the last card goes to the
/// first, previous before the first goes to the last.
fn next_card(current: usize, len: usize, forward: bool) -> usize {
    if len == 0 {
        return 0;
    }
    if forward {
        (current + 1) % len
    } else {
        (current + len - 1) % len
    }
}
/// The "Checking files (done/total)" stage label.
fn checking_label(done: usize, total: usize) -> String {
    format!("Checking files ({done}/{total})")
}
/// The Play button label for the current launch stage: the static
/// "Let's play" at rest, the current stage while launching, and
/// "Game running" once the game process is up.
fn play_label(game: bool, busy: bool, stage: &str) -> String {
    if game {
        "Game running".into()
    } else if busy && !stage.is_empty() {
        stage.to_owned()
    } else if busy {
        "Preparing…".into()
    } else {
        "Let's play".into()
    }
}
fn parse_java_version(text: &str) -> Option<(u32, String)> {
    let start = text.find("version \"")? + 9;
    let rest = &text[start..];
    let version = &rest[..rest.find('"')?];
    let mut parts = version.split(['.', '-', '+', '_']);
    let major = match (parts.next()?, parts.next()) {
        ("1", Some(minor)) => minor.parse().ok()?,
        (major, _) => major.parse().ok()?,
    };
    Some((major, version.to_owned()))
}
/// Runs `<java> -version` and reports the major version it prints.
fn java_version(program: &hearth_auth::JavaProgram) -> Result<(u32, String), String> {
    let name = match program {
        hearth_auth::JavaProgram::OnPath(name) => std::ffi::OsStr::new(name),
        hearth_auth::JavaProgram::File(path) => path.as_os_str(),
    };
    let mut command = std::process::Command::new(name);
    command
        .arg("-version")
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped());
    // A windowed launcher must not flash a console window for the check.
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let mut child = command
        .spawn()
        .map_err(|e| spawn_problem(program, &e).to_string())?;
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(40)),
            Ok(None) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!(
                    "{} did not answer \"java -version\" within 10 seconds.",
                    program.display()
                ));
            }
            Err(e) => return Err(spawn_problem(program, &e).to_string()),
        }
    }
    let output = child
        .wait_with_output()
        .map_err(|e| spawn_problem(program, &e).to_string())?;
    let mut text = String::from_utf8_lossy(&output.stderr).into_owned();
    text.push_str(&String::from_utf8_lossy(&output.stdout));
    parse_java_version(&text).ok_or_else(|| {
        format!(
            "{} did not report a Java version. Point this setting at a Java executable.",
            program.display()
        )
    })
}
fn check_sign_in(env: &hearth_auth::SignInEnv) -> Result<String, String> {
    if env.client_id.is_empty() {
        return Err(hearth_auth::CLIENT_ID_MISSING.into());
    }
    if !is_guid(&env.client_id) {
        return Err(format!(
            "\"{}\" is not an Application (client) ID. It is a 36-character GUID such as 00000000-0000-0000-0000-000000000000.",
            env.client_id
        ));
    }
    let command = env.helper.clone().map_err(|e| e.to_string())?;
    command.check().map_err(|e| e.to_string())?;
    let (major, version) = java_version(&command.java)?;
    if major < 17 {
        return Err(format!(
            "The sign-in helper needs Java 17 or newer; {} is Java {version}.",
            command.java.display()
        ));
    }
    let jar = std::fs::File::open(&command.jar)
        .map_err(|_| format!("{} could not be opened.", command.jar.display()))?;
    let len = jar
        .metadata()
        .map_err(|_| format!("{} could not be read.", command.jar.display()))?
        .len();
    let mut reader = std::io::BufReader::new(jar);
    let mut head = [0u8; 4];
    let mut tail = vec![0u8; 256 * 1024];
    let tail_len = len.min(tail.len() as u64) as usize;
    std::io::Read::read_exact(&mut reader, &mut head)
        .map_err(|_| format!("{} is too small to be a jar file.", command.jar.display()))?;
    if len > head.len() as u64 {
        use std::io::{Seek, SeekFrom};
        reader
            .seek(SeekFrom::End(-(tail_len as i64)))
            .and_then(|_| std::io::Read::read_exact(&mut reader, &mut tail[..tail_len]))
            .map_err(|_| format!("{} could not be read.", command.jar.display()))?;
    }
    const HELPER: &[u8] = b"dev/hearth/AuthHelper.class";
    if head != *b"PK\x03\x04" || !tail[..tail_len].windows(HELPER.len()).any(|w| w == HELPER) {
        return Err(format!(
            "{} is not Hearth's sign-in helper. Use the auth-helper.jar that came with Hearth.",
            command.jar.display()
        ));
    }
    Ok(format!(
        "Sign-in is ready: Java {version} at {}, helper at {}.",
        command.java.display(),
        command.jar.display()
    ))
}
fn check_prism(configured: &str, root: &Path) -> Result<String, String> {
    let (file, accounts) = hearth_auth::prism_accounts(configured, root)?;
    if accounts.accounts.is_empty() {
        Ok(format!(
            "{} has no Microsoft account to import.",
            file.display()
        ))
    } else {
        Ok(format!(
            "Found {} Microsoft account(s) in {}.",
            accounts.accounts.len(),
            file.display()
        ))
    }
}
fn check_game_java(configured: &str) -> Result<String, String> {
    let value = hearth_auth::paths::clean(configured);
    if value.is_empty() {
        return Ok("No Java path is set. Hearth downloads the runtime each version needs.".into());
    }
    let path = PathBuf::from(value);
    if !path.is_file() {
        return Err(format!(
            "{} is not a file. Enter the full path of the java executable, or clear the field.",
            path.display()
        ));
    }
    let (major, version) = java_version(&hearth_auth::JavaProgram::File(path.clone()))?;
    Ok(format!(
        "{} is Java {version} (major {major}). Minecraft needs the major version its metadata asks for.",
        path.display()
    ))
}
pub fn run() -> eframe::Result {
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

#[cfg(test)]
mod tests {
    use super::*;
    use hearth_auth::Session;

    fn app(name: &str) -> Hearth {
        let root = std::env::temp_dir().join(format!("hearth-tests-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        Hearth::new_in(egui::Context::default(), root, Instant::now(), false)
    }

    fn session(owned: bool, expires_at: u64, source: &str) -> Session {
        Session {
            name: "Tester".into(),
            uuid: "0123456789abcdef0123456789abcdef".into(),
            access_token: "token".into(),
            expires_at,
            owned,
            source: source.into(),
            raw: serde_json::json!({}),
        }
    }

    fn entry(id: &str, kind: &str) -> VersionEntry {
        VersionEntry {
            id: id.into(),
            kind: kind.into(),
            url: "https://example.invalid/v.json".into(),
            sha1: "0".repeat(40),
        }
    }

    #[test]
    fn empty_search_matches_everything() {
        assert!(contains_ignore_case("1.21.4", ""));
        assert!(contains_ignore_case("1.21.4", "21"));
        assert!(contains_ignore_case("1.21.4", "21.4"));
        assert!(contains_ignore_case("1.21.4", "1.21.4"));
        assert!(contains_ignore_case("25w02a", "25W02A"));
        assert!(!contains_ignore_case("1.21.4", "1.20"));
        assert!(!contains_ignore_case("1.2", "1.21"));
    }

    #[test]
    fn quick_play_needs_1_20() {
        assert!(mc_at_least_1_20("1.20"));
        assert!(mc_at_least_1_20("1.20.1"));
        assert!(mc_at_least_1_20("1.21.4"));
        assert!(mc_at_least_1_20("24w14a"));
        assert!(!mc_at_least_1_20("1.19.4"));
        assert!(!mc_at_least_1_20("1.8.9"));
        assert!(!mc_at_least_1_20(""));
        assert!(!mc_at_least_1_20("snapshot"));
    }
    #[test]
    fn play_time_is_labelled() {
        assert_eq!(played_label(0), "Never played");
        assert_eq!(played_label(30), "Played under a minute");
        assert_eq!(played_label(60), "Played 1 min");
        assert_eq!(played_label(45 * 60), "Played 45 min");
        assert_eq!(played_label(3 * 3600 + 12 * 60), "Played 3 h 12 min");
        assert_eq!(played_label(3600), "Played 1 h 0 min");
    }
    #[test]
    fn card_navigation_wraps_around() {
        assert_eq!(next_card(0, 3, true), 1);
        assert_eq!(next_card(2, 3, true), 0);
        assert_eq!(next_card(0, 3, false), 2);
        assert_eq!(next_card(1, 3, false), 0);
        assert_eq!(next_card(0, 1, true), 0);
        assert_eq!(next_card(0, 0, true), 0);
    }
    #[test]
    fn play_button_shows_the_launch_stage() {
        assert_eq!(play_label(false, false, ""), "Let's play");
        assert_eq!(
            play_label(false, true, "Checking files (3/9)"),
            "Checking files (3/9)"
        );
        assert_eq!(play_label(false, true, ""), "Preparing…");
        assert_eq!(play_label(false, true, "Starting Java"), "Starting Java");
        assert_eq!(play_label(true, false, "Game running"), "Game running");
        assert_eq!(checking_label(3, 9), "Checking files (3/9)");
    }
    #[test]
    fn java_versions_are_parsed() {
        assert_eq!(
            parse_java_version("openjdk version \"17.0.9\" 2023-10-17"),
            Some((17, "17.0.9".into()))
        );
        assert_eq!(
            parse_java_version("java version \"1.8.0_392\""),
            Some((8, "1.8.0_392".into()))
        );
        assert_eq!(
            parse_java_version("openjdk version \"25-ea\" 2025-09-16"),
            Some((25, "25-ea".into()))
        );
        assert_eq!(parse_java_version("openjdk 21.0.1 2023-10-17"), None);
        assert_eq!(parse_java_version("not java"), None);
    }

    #[test]
    fn client_ids_must_be_guids() {
        assert!(is_guid("00000000-0000-0000-0000-000000000000"));
        assert!(is_guid("3f2a9c1d-4e5b-6a70-8192-a3b4c5d6e7f8"));
        assert!(!is_guid("00000000000000000000000000000000"));
        assert!(!is_guid("00000000-0000-0000-0000-00000000000g"));
        assert!(!is_guid("00000000-0000-0000-0000-000000000000-"));
        assert!(!is_guid(""));
    }

    #[test]
    fn launch_is_blocked_until_everything_is_ready() {
        let mut h = app("blocker");
        // A new installation starts with one instance that has no version.
        assert_eq!(h.blocker(), Some(("Choose a version first", VERSIONS)));

        h.settings.instances.clear();
        h.settings.selected.clear();
        assert_eq!(h.blocker(), Some(("Create an instance first", HOME)));

        h.settings.instances.push(Instance {
            id: "a".into(),
            name: "A".into(),
            ..Instance::default()
        });
        h.settings.selected = "a".into();
        assert_eq!(h.blocker(), Some(("Choose a version first", VERSIONS)));

        h.settings.instances[0].version = "1.21.4".into();
        assert_eq!(
            h.blocker(),
            Some(("The version list has not loaded yet", VERSIONS))
        );

        h.manifest.versions = vec![entry("1.20.1", "release")];
        assert_eq!(
            h.blocker(),
            Some(("Choose a version from the official list", VERSIONS))
        );

        h.manifest.versions.push(entry("1.21.4", "release"));
        assert_eq!(h.blocker(), Some(("Connect an account first", ACCOUNTS)));

        let now = hearth_auth::now();
        h.accounts = vec![session(true, now - 10, "hearth")];
        assert_eq!(h.blocker(), Some(("Reconnect your account", ACCOUNTS)));

        h.accounts = vec![session(true, now + 3600, "mock")];
        assert_eq!(
            h.blocker(),
            Some(("Connect a real account that owns Minecraft", ACCOUNTS))
        );

        h.accounts = vec![session(false, now + 3600, "hearth")];
        assert_eq!(h.blocker(), Some(("Reconnect your account", ACCOUNTS)));

        h.accounts = vec![session(true, now + 3600, "hearth")];
        assert_eq!(h.blocker(), None);
    }

    #[test]
    fn only_the_selected_instance_decides() {
        let mut h = app("selection");
        h.settings.instances = vec![
            Instance {
                id: "a".into(),
                name: "A".into(),
                version: "1.21.4".into(),
                ..Instance::default()
            },
            Instance {
                id: "b".into(),
                name: "B".into(),
                ..Instance::default()
            },
        ];
        h.settings.selected = "b".into();
        assert_eq!(h.blocker(), Some(("Choose a version first", VERSIONS)));
        h.settings.selected = "a".into();
        assert_eq!(
            h.blocker(),
            Some(("The version list has not loaded yet", VERSIONS))
        );
    }

    #[test]
    fn installed_versions_need_the_marker_file() {
        let root =
            std::env::temp_dir().join(format!("hearth-tests-{}-versions", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("versions").join("1.21.4")).unwrap();
        std::fs::create_dir_all(root.join("versions").join("1.20.1")).unwrap();
        std::fs::write(
            root.join("versions").join("1.21.4").join("installed.json"),
            "{}",
        )
        .unwrap();
        let found = installed_versions(&root);
        assert!(found.contains("1.21.4"));
        assert!(!found.contains("1.20.1"));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_missing_java_path_is_reported() {
        let error = check_game_java("/definitely/not/java").unwrap_err();
        assert!(error.contains("is not a file"), "{error}");
        assert!(check_game_java("").is_ok());
    }

    #[test]
    fn reduce_motion_is_applied_at_startup() {
        let base = std::env::temp_dir().join(format!("hearth-tests-{}-motion", std::process::id()));
        let off = base.join("off");
        let on = base.join("on");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&off).unwrap();
        std::fs::create_dir_all(&on).unwrap();
        std::fs::write(on.join("settings.json"), r#"{"reduce_motion":true}"#).unwrap();

        let ctx = egui::Context::default();
        let _ = Hearth::new_in(ctx.clone(), off, Instant::now(), false);
        let style = ctx.style();
        assert!(style.animation_time > 0., "{}", style.animation_time);
        assert!(style.scroll_animation.points_per_second.is_finite());

        let ctx = egui::Context::default();
        let _ = Hearth::new_in(ctx.clone(), on, Instant::now(), false);
        let style = ctx.style();
        assert_eq!(style.animation_time, 0.);
        assert!(style.scroll_animation.points_per_second.is_infinite());
        assert_eq!(style.scroll_animation.duration.min, 0.);
        assert_eq!(style.scroll_animation.duration.max, 0.);
    }

    #[test]
    fn latest_stable_is_the_newest_release() {
        let manifest = Manifest {
            versions: vec![
                entry("26w01a", "snapshot"),
                entry("1.21.5-rc1", "snapshot"),
                entry("1.21.4", "release"),
                entry("1.20.1", "release"),
            ],
        };
        assert_eq!(latest_stable(&manifest).as_deref(), Some("1.21.4"));
        assert_eq!(latest_stable(&Manifest::default()), None);
    }

    #[test]
    fn dialog_versions_hide_prereleases_behind_the_toggle() {
        let manifest = Manifest {
            versions: vec![
                entry("26w01a", "snapshot"),
                entry("1.21.5-rc1", "release_candidate"),
                entry("1.21.4", "release"),
                entry("b1.7.3", "old_beta"),
            ],
        };
        let stable: Vec<&str> = dialog_versions(&manifest, false)
            .iter()
            .map(|v| v.id.as_str())
            .collect();
        assert_eq!(stable, ["1.21.4"]);
        let all: Vec<&str> = dialog_versions(&manifest, true)
            .iter()
            .map(|v| v.id.as_str())
            .collect();
        assert_eq!(all, ["26w01a", "1.21.5-rc1", "1.21.4", "b1.7.3"]);
    }

    #[test]
    fn new_instance_form_defaults_and_gates_create() {
        let mut h = app("new-instance-form");
        h.settings.instances = vec![
            Instance {
                id: "a".into(),
                name: "World 1".into(),
                ..Instance::default()
            },
            Instance {
                id: "b".into(),
                name: "World 3".into(),
                ..Instance::default()
            },
        ];
        h.manifest.versions = vec![entry("26w01a", "snapshot"), entry("1.21.4", "release")];
        h.open_new_instance(&egui::Context::default());
        let form = h.new_instance.as_ref().unwrap();
        assert_eq!(form.name, "World 2");
        assert_eq!(form.version, "1.21.4");
        assert_eq!(form.loader, "vanilla");
        assert!(form.can_create());
        // Nothing exists until the dialog is confirmed.
        assert_eq!(h.settings.instances.len(), 2);
        let mut form = h.new_instance.take().unwrap();
        form.version.clear();
        assert!(!form.can_create());
    }

    #[test]
    fn creating_an_instance_uses_the_form() {
        let mut h = app("create-instance");
        h.settings.instances.clear();
        h.settings.selected.clear();
        let form = NewInstanceForm {
            name: "  Cherry grove  ".into(),
            version: "1.21.4".into(),
            ram_mb: 8192,
            loader: "vanilla".into(),
            show_prerelease: false,
        };
        h.create_from_form(&form);
        assert_eq!(h.settings.instances.len(), 1);
        let created = &h.settings.instances[0];
        assert_eq!(created.name, "Cherry grove");
        assert_eq!(created.version, "1.21.4");
        assert_eq!(created.ram_mb, 8192);
        assert_eq!(created.loader, "vanilla");
        assert_eq!(h.settings.selected, created.id);
    }

    #[test]
    fn change_version_fixes_an_instance_without_a_version() {
        let mut h = app("change-version");
        h.settings.instances = vec![Instance {
            id: "world-2".into(),
            name: "World 2".into(),
            ..Instance::default()
        }];
        h.settings.selected = "world-2".into();
        assert!(h.settings.instances[0].version.is_empty());
        h.manifest.versions = vec![entry("1.21.4", "release")];
        h.open_change_version(&egui::Context::default());
        let form = h.change_version.as_ref().unwrap();
        assert_eq!(form.instance_id, "world-2");
        assert_eq!(form.version, "1.21.4");
        assert!(form.can_apply());
        let form = h.change_version.take().unwrap();
        h.apply_change_version(&form);
        assert_eq!(h.settings.instances[0].version, "1.21.4");
    }

    #[test]
    fn loader_labels() {
        assert_eq!(loader_label("vanilla"), "Vanilla");
        assert_eq!(loader_label(""), "Vanilla");
        assert_eq!(next_world_name(&[]), "World 1");
    }

    fn layout_app(name: &str) -> (Hearth, egui::Context) {
        let root = std::env::temp_dir().join(format!("hearth-tests-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let ctx = egui::Context::default();
        let mut h = Hearth::new_in(ctx.clone(), root, Instant::now(), false);
        h.settings.instances = vec![
            Instance {
                id: "a".into(),
                name: "World 1".into(),
                version: "1.21.4".into(),
                ..Instance::default()
            },
            Instance {
                id: "world-2".into(),
                name: "World 2".into(),
                ..Instance::default()
            },
        ];
        h.settings.selected = "a".into();
        h.manifest.versions = vec![entry("1.21.4", "release")];
        (h, ctx)
    }

    /// Runs several frames (so scroll-bar and widget animations settle) and
    /// returns the layout probes recorded on the last frame.
    fn run_ui(
        h: &mut Hearth,
        ctx: &egui::Context,
        width: f32,
        height: f32,
        ppp: f32,
    ) -> Vec<(&'static str, Rect)> {
        let mut last = Vec::new();
        for frame in 0..6 {
            let mut viewports = egui::ViewportIdMap::default();
            let _ = viewports.insert(
                egui::ViewportId::ROOT,
                egui::ViewportInfo {
                    native_pixels_per_point: Some(ppp),
                    ..Default::default()
                },
            );
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, Vec2::new(width, height))),
                viewports,
                time: Some(frame as f64 * 0.1),
                predicted_dt: 0.1,
                ..Default::default()
            };
            let _ = ctx.run(input, |ctx| h.ui(ctx));
            last = take_probe();
        }
        last
    }

    #[test]
    fn home_layout_is_aligned_at_common_sizes() {
        for (width, height, ppp) in [(1100., 760., 1.), (850., 620., 1.), (1100., 760., 2.)] {
            let (mut h, ctx) = layout_app("layout");
            let rects = run_ui(&mut h, &ctx, width, height, ppp);
            let get = |tag: &str| -> Vec<Rect> {
                rects
                    .iter()
                    .filter(|(t, _)| *t == tag)
                    .map(|(_, r)| *r)
                    .collect()
            };
            let cards = get("card");
            assert_eq!(cards.len(), 2, "{width}x{height}@{ppp}: {rects:?}");
            // Cards in a row share the same top edge.
            assert!(
                (cards[0].top() - cards[1].top()).abs() < 0.6,
                "{width}x{height}@{ppp}: card tops {} vs {}",
                cards[0].top(),
                cards[1].top()
            );
            for tag in ["new_instance", "delete"] {
                let found = get(tag);
                assert_eq!(found.len(), 1, "{tag} at {width}x{height}@{ppp}: {rects:?}");
                let r = found[0];
                assert!(
                    r.min.x >= 0. && r.max.x <= width + 0.6,
                    "{tag} {r:?} escapes the {width}x{height}@{ppp} window"
                );
                assert!(
                    r.max.y <= height + 0.6,
                    "{tag} {r:?} escapes the {width}x{height}@{ppp} window"
                );
            }
            let track = get("play_track");
            let play = get("play");
            assert_eq!(track.len(), 1, "{width}x{height}@{ppp}: {rects:?}");
            assert_eq!(play.len(), 1, "{width}x{height}@{ppp}: {rects:?}");
            // Equal left and right padding in the play bar, with the button
            // flush with the track's right edge.
            let left_pad = track[0].min.x;
            let right_pad = width - track[0].max.x;
            assert!(
                (left_pad - right_pad).abs() < 0.6,
                "{width}x{height}@{ppp}: play-bar padding {left_pad} vs {right_pad}"
            );
            assert!(
                (play[0].max.x - track[0].max.x).abs() < 0.6,
                "{width}x{height}@{ppp}: play right edge {} vs track {}",
                play[0].max.x,
                track[0].max.x
            );
        }
    }

    #[test]
    fn sign_in_needs_a_client_id() {
        let root = std::env::temp_dir().join(format!("hearth-tests-{}-signin", std::process::id()));
        let env = hearth_auth::SignInEnv::new("", "", "", &root);
        let error = check_sign_in(&env).unwrap_err();
        assert!(error.contains("MSA Client ID"), "{error}");
        let env = hearth_auth::SignInEnv::new("", "", "not-a-guid", &root);
        assert!(
            check_sign_in(&env)
                .unwrap_err()
                .contains("Application (client) ID")
        );
    }
}
