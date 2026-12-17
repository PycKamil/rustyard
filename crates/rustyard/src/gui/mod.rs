//! The native interface (iced, software-rendered). All work that touches
//! the network or disk runs on a short-lived thread; the UI never blocks.

mod chrome;
mod icons;
mod smooth;
mod style;

use iced::widget::{
    Column, Space, button, checkbox, column, container, image as img, mouse_area, opaque, radio, rich_text, row,
    scrollable, span, stack, text, text_input,
};
use iced::{Alignment, Element, Length, Task, Theme, mouse, theme::Mode};
use rustyard_core::config::{Config, ThemeChoice};
use rustyard_core::install::{self, Action, Host, Plan};
use rustyard_core::manifest::{Kind, Relation};
use rustyard_core::paths::Paths;
use rustyard_core::platform::Os;
use rustyard_core::receipts::{self, Method, Receipt};
use rustyard_core::registry::{self, App, Index};
use rustyard_core::replace::{self, Mode as NameMode};
use rustyard_core::{oxidize, pathenv, search, version};
use std::collections::{BTreeSet, HashMap};
use style::Tone;

const FILL: Length = Length::Fill;
/// Width of the navigation sidebar.
const SIDEBAR: f32 = 232.0;

pub fn run() -> Result<(), String> {
    iced::application(Rustyard::boot, Rustyard::update, Rustyard::view)
        .title(|_: &Rustyard| "Rustyard".to_string())
        .default_font(style::UI)
        .theme(Rustyard::theme)
        .subscription(|_: &Rustyard| {
            iced::Subscription::batch([
                iced::system::theme_changes().map(Message::SystemTheme),
                iced::window::resize_events().map(|(_, size)| Message::Resized(size.width)),
            ])
        })
        .window(chrome::settings())
        .run()
        .map_err(|e| e.to_string())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Page {
    Discover,
    Installed,
    Updates,
    Oxidize,
    Settings,
    /// How to port your own tool to Rust and list it here.
    Port,
}

/// Why software is being installed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Intent {
    /// Next to whatever is already here.
    Copy,
    /// And let it take over the old program's name.
    Replace,
    Update,
}

#[derive(Debug, Clone)]
enum Dialog {
    Install {
        plans: Vec<Plan>,
        update: bool,
        /// Put Rustyard's program folder on PATH after installing.
        add_path: bool,
        /// How the old names change; `None` leaves them alone.
        replace: Option<NameMode>,
        /// What stops replaced names from working in some terminals.
        blocked: Option<String>,
    },
    /// An installed app takes over old names.
    Replace {
        id: String,
        mode: NameMode,
        blocked: Option<String>,
    },
    Uninstall(Receipt),
}

#[derive(Debug, Clone)]
struct Found {
    incumbent: String,
    path: String,
    commands: Vec<String>,
    alternatives: Vec<(String, Relation, Option<String>)>,
}

#[derive(Debug, Clone)]
enum Message {
    More,
    /// The window's new width, for laying out card grids.
    Resized(f32),
    AutoUpdate(String, bool),
    AutoPlans(Vec<Result<Plan, String>>),
    Nav(Page),
    Query(String),
    Open(String),
    Back,
    ToggleTech,
    Planned(String, Result<Plan, String>),
    Install(Vec<String>, Intent),
    PlansReady(Vec<Result<Plan, String>>, Intent, Option<String>),
    ReplaceReady(String, Option<String>),
    SetMode(NameMode),
    /// From the replace dialog: install, but leave the old names alone.
    ConfirmCopy,
    Confirm,
    Cancel,
    /// Installs, the PATH change, and what happened to old names.
    Done(
        Vec<(String, Result<Receipt, String>)>,
        Option<Result<String, String>>,
        Vec<Result<String, String>>,
    ),
    Restore(String),
    Renamed(String, Result<String, String>),
    Copy(String),
    SetAddPath(bool),
    AskUninstall(String),
    Uninstalled(String, Result<String, String>),
    Launch(String),
    Url(String),
    Sync,
    Synced(Result<Option<Index>, String>),
    Scan,
    Scanned(Vec<Found>),
    Pick(String, bool),
    SetTheme(ThemeChoice),
    UsePackageManagers(bool),
    AddPath,
    PathAdded(Result<String, String>),
    SystemTheme(Mode),
    Dismiss,
    Window(chrome::Op),
    Icons(Vec<(String, img::Handle)>),
}

impl From<chrome::Op> for Message {
    fn from(op: chrome::Op) -> Self {
        Message::Window(op)
    }
}

struct Rustyard {
    paths: Paths,
    config: Config,
    host: Host,
    index: Index,
    receipts: Vec<Receipt>,
    page: Page,
    detail: Option<String>,
    query: String,
    system_dark: bool,
    /// Applications with an operation in flight, and what it is.
    busy: HashMap<String, &'static str>,
    plans: HashMap<String, Result<Plan, String>>,
    dialog: Option<Dialog>,
    show_tech: bool,
    notice: Option<(String, bool)>,
    syncing: bool,
    sync_status: String,
    found: Option<Vec<Found>>,
    picked: BTreeSet<String>,
    path_status: Option<String>,
    icons: HashMap<String, img::Handle>,
    /// Updates available for installed apps, recomputed when the index or
    /// receipts change rather than on every frame.
    pending: Vec<install::Update>,
    /// How many Discover results are laid out; the rest wait behind “Show more”.
    shown: usize,
    /// Window width, so card grids drop columns instead of squashing.
    width: f32,
}

/// Discover results laid out at first. Keeps every frame (typing, scrolling,
/// resizing, restoring the window) cheap however large the registry grows.
const PAGE: usize = 20;

/// Run `f` on its own thread and deliver its result as a message.
fn work<T: Send + 'static>(
    f: impl FnOnce() -> T + Send + 'static,
    to: impl Fn(T) -> Message + Send + 'static,
) -> Task<Message> {
    let (tx, rx) = iced::futures::channel::oneshot::channel();
    std::thread::spawn(move || {
        let _ = tx.send(f());
    });
    Task::perform(async move { rx.await.ok() }, move |r| {
        r.map(&to).unwrap_or(Message::Dismiss)
    })
}

/// Open an https link in the default browser. False when the system could
/// not hand it to one (no browser registered for links, for instance).
fn open_url(url: &str) -> bool {
    if !url.starts_with("https://") {
        return false;
    }
    #[cfg(windows)]
    {
        // ShellExecuteW reports a missing or broken association (> 32 is
        // success), which `rundll32 url.dll` silently swallows.
        #[link(name = "shell32")]
        unsafe extern "system" {
            fn ShellExecuteW(
                hwnd: *mut std::ffi::c_void,
                op: *const u16,
                file: *const u16,
                params: *const u16,
                dir: *const u16,
                show: i32,
            ) -> isize;
        }
        let wide = |s: &str| s.encode_utf16().chain(Some(0)).collect::<Vec<u16>>();
        let (op, file) = (wide("open"), wide(url));
        // SAFETY: both strings are NUL-terminated UTF-16 that outlive the call.
        let r = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                op.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                1,
            )
        };
        r > 32
    }
    #[cfg(not(windows))]
    {
        let program = if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        std::process::Command::new(program)
            .arg(url)
            .status()
            .is_ok_and(|s| s.success())
    }
}

/// "up to date" → "Up to date".
fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().chain(c).collect())
        .unwrap_or_default()
}

fn short_number(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

fn muted<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).style(|t: &Theme| text::Style {
        color: Some(style::muted(t)),
    })
}

fn faint<'a>(s: impl text::IntoFragment<'a>) -> text::Text<'a> {
    text(s).style(|t: &Theme| text::Style {
        color: Some(style::faint(t)),
    })
}

/// A status word in its colour, without a pill around it.
fn badge<'a>(label: impl text::IntoFragment<'a>, tone: Tone) -> Element<'a, Message> {
    text(label)
        .size(12)
        .font(style::SEMIBOLD)
        .style(move |t: &Theme| text::Style {
            color: Some(style::tone(t, tone)),
        })
        .into()
}

/// How closely an alternative matches what it replaces: a mark, the name,
/// and what it means. `stacked` puts the meaning on its own line, for cards.
fn relation<'a>(rel: Relation, stacked: bool) -> Element<'a, Message> {
    let direct = rel == Relation::Direct;
    let meaning = if direct {
        "Same job, same way of working"
    } else {
        "Overlaps, but works differently"
    };
    if stacked {
        column![relation_tag(rel), faint(meaning).size(12)].spacing(3).into()
    } else {
        row![relation_tag(rel), faint(meaning).size(12)]
            .spacing(7)
            .align_y(Alignment::Center)
            .into()
    }
}

/// The relation's mark and name alone, for lists where the meaning is
/// explained once above.
fn relation_tag<'a>(rel: Relation) -> Element<'a, Message> {
    let direct = rel == Relation::Direct;
    let name = if direct {
        "Direct replacement"
    } else {
        "Partial alternative"
    };
    row![
        container(Space::new())
            .width(8)
            .height(8)
            .style(style::relation_dot(direct)),
        text(name)
            .size(12)
            .font(style::SEMIBOLD)
            .style(move |t: &Theme| text::Style {
                color: Some(style::relation(t, direct)),
            }),
    ]
    .spacing(7)
    .align_y(Alignment::Center)
    .into()
}

fn monogram<'a>(name: &str, size: f32) -> Element<'a, Message> {
    let letter: String = name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    container(text(letter).size(size * 0.46).font(style::BOLD))
        .width(size)
        .height(size)
        .align_x(Alignment::Center)
        .align_y(Alignment::Center)
        .style(style::tile)
        .into()
}

/// The title of a group on a page, as in "Popular swaps".
fn label<'a>(s: &str) -> text::Text<'a> {
    text(s.to_string()).size(15).font(style::SEMIBOLD)
}

fn decode(png: &[u8]) -> img::Handle {
    let rgba = image::load_from_memory(png).map(|i| i.to_rgba8()).unwrap_or_default();
    let (w, h) = rgba.dimensions();
    img::Handle::from_rgba(w, h, rgba.into_raw())
}

/// The Rustyard mark (pixel gear over a container), decoded once.
static LOGO: std::sync::LazyLock<img::Handle> =
    std::sync::LazyLock::new(|| decode(include_bytes!("../../assets/logo-256.png")));

/// The Rust logo from rust-lang/rust-artwork (CC-BY 4.0), filled with the
/// accent colour: its shape and alpha are kept, every pixel takes the tint.
fn rust_logo(tint: iced::Color) -> img::Handle {
    let mut rgba = image::load_from_memory(include_bytes!("../../assets/rust-logo.png"))
        .map(|i| i.to_rgba8())
        .unwrap_or_default();
    let [r, g, b, _] = tint.into_rgba8();
    for px in rgba.pixels_mut() {
        px.0 = [r, g, b, px.0[3]];
    }
    let (w, h) = rgba.dimensions();
    img::Handle::from_rgba(w, h, rgba.into_raw())
}

/// In the logo orange in both themes: it is a mark, not text, and the
/// darker text shade turns it brown on white. The asset is rendered at
/// 96 px from the official SVG, close to its 2x size on screen, so it stays
/// sharp instead of being shrunk from a large image.
static RUST_LOGO: std::sync::LazyLock<img::Handle> = std::sync::LazyLock::new(|| rust_logo(iced::color!(0xfd5501)));

fn logo<'a>(size: f32) -> Element<'a, Message> {
    img::Image::new(LOGO.clone()).width(size).height(size).into()
}

const RUST_ANYTHING: &str = "https://github.com/erkamyaman/rust-anything";
const CONTRIBUTING: &str = "https://github.com/rustyardorg/rustyard/blob/main/CONTRIBUTING.md";

/// Featured swaps on Discover, by incumbent id. Each shows only if the
/// registry still lists an alternative for it.
const FEATURED: [&str; 4] = ["vscode", "grep", "tmux", "bash"];

/// The Discover headline: 36 pt bold. Its capitals are 25.7 px tall and
/// the R inside the Rust logo is 46% of the logo's height, so the logo is
/// 25.7 / 0.461 px for the R to match them.
const HEADLINE_SIZE: f32 = 36.0;
const HEADLINE_LOGO: f32 = 55.7;
/// How far the words move down so their baseline meets the foot of the
/// logo's R (72% down the logo).
const HEADLINE_DROP: f32 = 3.0;

fn headline_word<'a>(s: &'a str, color: Option<iced::Color>) -> Element<'a, Message> {
    let mut t = text(s).size(HEADLINE_SIZE).font(style::BOLD);
    if let Some(c) = color {
        t = t.color(c);
    }
    container(t)
        .padding(iced::Padding {
            top: HEADLINE_DROP,
            ..iced::Padding::ZERO
        })
        .into()
}

/// A filled block around a group of facts or settings.
fn panel<'a>(content: impl Into<Element<'a, Message>>) -> Element<'a, Message> {
    container(content)
        .padding([16, 18])
        .width(FILL)
        .style(style::card)
        .into()
}

/// Rows in one filled block, split by hairlines, as in a settings list.
fn group<'a>(rows: Vec<Element<'a, Message>>) -> Element<'a, Message> {
    let mut col = column![];
    for (i, r) in rows.into_iter().enumerate() {
        if i > 0 {
            col = col.push(container(Space::new()).width(FILL).height(1).style(style::divider));
        }
        col = col.push(container(r).padding([12, 0]).width(FILL));
    }
    container(col).padding([4, 18]).width(FILL).style(style::card).into()
}

fn heading<'a>(title: &'a str, subtitle: &'a str) -> Element<'a, Message> {
    column![text(title).size(28).font(style::BOLD), muted(subtitle).size(14)]
        .spacing(6)
        .into()
}

impl Rustyard {
    fn boot() -> (Self, Task<Message>) {
        let paths = Paths::detect().unwrap_or_else(|_| Paths::under(std::env::temp_dir().join("rustyard")));
        let config = Config::load(&paths);
        let host = Host::detect().unwrap_or(Host {
            platform: rustyard_core::platform::Platform {
                os: Os::Linux,
                arch: rustyard_core::platform::Arch::X86_64,
            },
            managers: Vec::new(),
            dpkg: false,
            rpm: false,
        });
        let index = registry::load(&paths);
        let receipts = receipts::load_all(&paths);
        let pending = install::updates(&index, &receipts);
        let state = Rustyard {
            paths,
            config,
            host,
            index,
            receipts,
            page: Page::Discover,
            detail: None,
            query: String::new(),
            system_dark: true,
            busy: HashMap::new(),
            plans: HashMap::new(),
            dialog: None,
            show_tech: false,
            notice: None,
            syncing: false,
            sync_status: "cached".into(),
            found: None,
            picked: BTreeSet::new(),
            path_status: None,
            icons: HashMap::new(),
            pending,
            shown: PAGE,
            width: 1180.0,
        };
        // One conditional request on start keeps the registry (and so
        // update information) fresh; nothing else touches the network
        // until the user acts.
        let replaced = state.receipts.iter().any(|r| !r.replaces.is_empty());
        let paths = state.paths.clone();
        let tasks = Task::batch([
            // A shell may have been set up, or allowed, since last time.
            if replaced {
                work(move || drop(replace::sync(&paths)), |()| Message::Dismiss)
            } else {
                Task::none()
            },
            iced::system::theme().map(Message::SystemTheme),
            Task::done(Message::Sync),
            Task::done(Message::Scan),
            state.load_icons(),
        ]);
        (state, tasks)
    }

    fn theme(&self) -> Theme {
        let dark = match self.config.theme {
            ThemeChoice::System => self.system_dark,
            ThemeChoice::Dark => true,
            ThemeChoice::Light => false,
        };
        style::theme(dark)
    }

    fn load_icons(&self) -> Task<Message> {
        let (paths, index) = (self.paths.clone(), self.index.clone());
        work(move || icons::load(&paths, &index), Message::Icons)
    }

    /// An application's logo, or its monogram when it has none.
    fn tile<'a>(&self, id: &str, name: &str, size: f32) -> Element<'a, Message> {
        match self.icons.get(id) {
            Some(h) => img(h.clone())
                .width(size)
                .height(size)
                .border_radius(size * 0.18)
                .into(),
            None => monogram(name, size),
        }
    }

    fn receipt(&self, id: &str) -> Option<&Receipt> {
        self.receipts.iter().find(|r| r.id == id)
    }

    fn updates(&self) -> &[install::Update] {
        &self.pending
    }

    fn refresh_updates(&mut self) {
        self.pending = install::updates(&self.index, &self.receipts);
    }

    /// Names of programs on this computer that `id` can take over.
    fn old_names(&self, id: &str) -> Vec<String> {
        let found = self.found.iter().flatten().filter_map(|f| {
            let (_, rel, _) = f.alternatives.iter().find(|(a, ..)| a == id)?;
            Some((*rel, f.commands.as_slice()))
        });
        replace::names(found)
    }

    /// Whether to offer Replace for an app, installed or not.
    fn replaceable(&self, app: &App) -> bool {
        !self.old_names(app.id()).is_empty()
            && self
                .receipt(app.id())
                .is_none_or(|r| r.replaces.is_empty() && replace::possible(r, app))
    }

    /// Install or update approved plans in the background.
    fn run_plans(
        &mut self,
        plans: Vec<Plan>,
        update: bool,
        add_path: bool,
        replace: Option<NameMode>,
    ) -> Task<Message> {
        let label = if update { "Updating…" } else { "Installing…" };
        let jobs: Vec<(Plan, App)> = plans
            .into_iter()
            .filter_map(|p| self.index.app(&p.id).cloned().map(|a| (p, a)))
            .collect();
        let names: Vec<Vec<String>> = jobs.iter().map(|(p, _)| self.old_names(&p.id)).collect();
        for (p, _) in &jobs {
            self.busy.insert(p.id.clone(), label);
        }
        let (host, paths) = (self.host.clone(), self.paths.clone());
        work(
            move || {
                let results: Vec<_> = jobs
                    .iter()
                    .map(|(plan, app)| {
                        let r = install::execute(plan, app, &host, &paths, false, &mut |_| {});
                        (plan.id.clone(), r.map_err(|e| e.to_string()))
                    })
                    .collect();
                let wants_path = add_path
                    && results
                        .iter()
                        .any(|(_, r)| r.as_ref().is_ok_and(|r| !r.executables.is_empty()));
                let path = wants_path.then(|| pathenv::add_bin_to_path(&paths).map_err(|e| e.to_string()));
                let mut renamed = Vec::new();
                if let Some(mode) = replace {
                    for (((plan, app), names), (_, result)) in jobs.iter().zip(&names).zip(&results) {
                        if result.is_ok() && plan.is_automatic() && !names.is_empty() {
                            let r = replace::apply(&paths, app, names, mode).map_err(|e| e.to_string());
                            // Several apps can hit the same obstacle; say it once.
                            if !renamed.contains(&r) {
                                renamed.push(r);
                            }
                        }
                    }
                }
                (results, path, renamed)
            },
            |(results, path, renamed)| Message::Done(results, path, renamed),
        )
    }

    /// Start updates for apps with auto-update on. Plans that cannot run
    /// unattended are left for the user on the Updates page.
    fn auto_update(&mut self) -> Task<Message> {
        let apps: Vec<App> = self
            .pending
            .iter()
            .filter(|u| self.config.auto_update.contains(&u.id) && !self.busy.contains_key(&u.id))
            .filter_map(|u| self.index.app(&u.id).cloned())
            .collect();
        if apps.is_empty() {
            return Task::none();
        }
        for a in &apps {
            self.busy.insert(a.id().to_string(), "Preparing…");
        }
        let (host, config) = (self.host.clone(), self.config.clone());
        work(
            move || {
                apps.iter()
                    .map(|a| install::plan(a, &host, &config).map_err(|e| format!("{}: {e}", a.manifest.name)))
                    .collect()
            },
            Message::AutoPlans,
        )
    }

    fn notify(&mut self, msg: impl Into<String>, error: bool) {
        self.notice = Some((msg.into(), error));
    }

    fn update(&mut self, message: Message) -> Task<Message> {
        match message {
            Message::Nav(p) => {
                self.page = p;
                self.shown = PAGE;
                self.detail = None;
            }
            Message::More => self.shown = usize::MAX,
            Message::Resized(w) => self.width = w,
            Message::AutoUpdate(id, on) => {
                if on {
                    self.config.auto_update.insert(id);
                } else {
                    self.config.auto_update.remove(&id);
                }
                if let Err(e) = self.config.save(&self.paths) {
                    self.notify(format!("Could not save settings: {e}"), true);
                }
                if on {
                    return self.auto_update();
                }
            }
            Message::AutoPlans(plans) => {
                self.busy.retain(|_, s| *s != "Preparing…");
                let (ready, held): (Vec<Plan>, Vec<Plan>) =
                    plans.into_iter().filter_map(Result::ok).partition(install::unattended);
                if !held.is_empty() {
                    let names: Vec<&str> = held.iter().map(|p| p.name.as_str()).collect();
                    self.notify(
                        format!(
                            "{} can’t update on its own (not a verified portable download). Update it from Updates.",
                            names.join(", ")
                        ),
                        false,
                    );
                }
                if !ready.is_empty() {
                    return self.run_plans(ready, true, false, None);
                }
            }
            Message::Query(q) => {
                self.query = q;
                self.shown = PAGE;
                self.detail = None;
                self.page = Page::Discover;
            }
            Message::Open(id) => {
                self.detail = Some(id.clone());
                self.show_tech = false;
                if !self.plans.contains_key(&id)
                    && let Some(app) = self.index.app(&id).cloned()
                {
                    let (host, config) = (self.host.clone(), self.config.clone());
                    return work(
                        move || install::plan(&app, &host, &config).map_err(|e| e.to_string()),
                        move |r| Message::Planned(id.clone(), r),
                    );
                }
            }
            Message::Back => self.detail = None,
            Message::ToggleTech => self.show_tech = !self.show_tech,
            Message::Planned(id, plan) => {
                self.plans.insert(id, plan);
            }
            Message::Install(ids, intent) => {
                if let (Intent::Replace, [id]) = (intent, ids.as_slice())
                    && self.receipt(id).is_some()
                {
                    let id = id.clone();
                    return work(replace::blocked, move |b| Message::ReplaceReady(id.clone(), b));
                }
                let apps: Vec<App> = ids
                    .iter()
                    .filter(|id| !self.busy.contains_key(id.as_str()))
                    .filter_map(|id| self.index.app(id).cloned())
                    .collect();
                if apps.is_empty() {
                    return Task::none();
                }
                for a in &apps {
                    self.busy.insert(a.id().to_string(), "Preparing…");
                }
                let (host, config) = (self.host.clone(), self.config.clone());
                return work(
                    move || {
                        let plans = apps
                            .iter()
                            .map(|a| install::plan(a, &host, &config).map_err(|e| format!("{}: {e}", a.manifest.name)))
                            .collect();
                        let blocked = (intent == Intent::Replace).then(replace::blocked).flatten();
                        (plans, blocked)
                    },
                    move |(plans, blocked)| Message::PlansReady(plans, intent, blocked),
                );
            }
            Message::ReplaceReady(id, blocked) => {
                self.dialog = Some(Dialog::Replace {
                    id,
                    mode: NameMode::default(),
                    blocked,
                });
            }
            Message::SetMode(m) => match &mut self.dialog {
                Some(Dialog::Install { replace, .. }) => *replace = Some(m),
                Some(Dialog::Replace { mode, .. }) => *mode = m,
                _ => {}
            },
            Message::ConfirmCopy => {
                if let Some(Dialog::Install { replace, .. }) = &mut self.dialog {
                    *replace = None;
                }
                return self.update(Message::Confirm);
            }
            Message::Restore(id) => {
                let paths = self.paths.clone();
                self.busy.insert(id.clone(), "Restoring…");
                return work(
                    move || {
                        let r = replace::restore(&paths, &id).map_err(|e| e.to_string());
                        (id, r)
                    },
                    |(id, r)| Message::Renamed(id, r),
                );
            }
            Message::Renamed(id, r) => {
                self.busy.remove(&id);
                self.receipts = receipts::load_all(&self.paths);
                match r {
                    Ok(m) => self.notify(m, false),
                    Err(e) => self.notify(e, true),
                }
            }
            Message::Copy(s) => return iced::clipboard::write(s),
            Message::PlansReady(plans, intent, blocked) => {
                let mut ok = Vec::new();
                let mut errors = Vec::new();
                for p in plans {
                    match p {
                        Ok(p) => ok.push(p),
                        Err(e) => errors.push(e),
                    }
                }
                self.busy.retain(|_, s| *s != "Preparing…");
                if !errors.is_empty() {
                    self.notify(errors.join("\n"), true);
                }
                if !ok.is_empty() {
                    // An app with its own installer finishes outside Rustyard,
                    // so there is nothing yet for the old name to open.
                    let replace = intent == Intent::Replace && ok.iter().any(Plan::is_automatic);
                    self.dialog = Some(Dialog::Install {
                        plans: ok,
                        update: intent == Intent::Update,
                        add_path: !pathenv::bin_on_path(&self.paths),
                        replace: replace.then(NameMode::default),
                        blocked,
                    });
                }
            }
            Message::Cancel => self.dialog = None,
            Message::SetAddPath(on) => {
                if let Some(Dialog::Install { add_path, .. }) = &mut self.dialog {
                    *add_path = on;
                }
            }
            Message::Confirm => match self.dialog.take() {
                Some(Dialog::Install {
                    plans,
                    update,
                    add_path,
                    replace,
                    ..
                }) => {
                    return self.run_plans(plans, update, add_path, replace);
                }
                Some(Dialog::Replace { id, mode, .. }) => {
                    let Some(app) = self.index.app(&id).cloned() else {
                        return Task::none();
                    };
                    self.busy.insert(id.clone(), "Replacing…");
                    let (paths, names) = (self.paths.clone(), self.old_names(&id));
                    return work(
                        move || replace::apply(&paths, &app, &names, mode).map_err(|e| e.to_string()),
                        move |r| Message::Renamed(id.clone(), r),
                    );
                }
                Some(Dialog::Uninstall(r)) => {
                    self.busy.insert(r.id.clone(), "Removing…");
                    let paths = self.paths.clone();
                    let id = r.id.clone();
                    return work(
                        move || {
                            install::uninstall(&r, &paths, false)
                                .map(|out| {
                                    let mut msg = format!("{} was uninstalled.", r.name);
                                    if let Some(m) = out.message {
                                        msg = format!("{msg} {m}");
                                    }
                                    msg
                                })
                                .map_err(|e| e.to_string())
                        },
                        move |res| Message::Uninstalled(id.clone(), res),
                    );
                }
                None => {}
            },
            Message::Done(results, path, renamed) => {
                let mut lines = Vec::new();
                let mut failed = false;
                for (id, r) in results {
                    self.busy.remove(&id);
                    self.plans.remove(&id);
                    match r {
                        Ok(r) => lines.push(match r.method {
                            Method::Assisted { .. } => {
                                format!("{}: finish the installation in the installer window.", r.name)
                            }
                            _ => {
                                let mut line = format!(
                                    "{} {} is installed. {}.",
                                    r.name,
                                    version::display(&r.version),
                                    r.verification.label()
                                );
                                let cmd = r
                                    .executables
                                    .first()
                                    .and_then(|e| e.file_stem())
                                    .map(|s| s.to_string_lossy().into_owned());
                                if let (false, Some(cmd)) = (r.gui, cmd) {
                                    line.push_str(&format!(" Open a new terminal and run `{cmd}`."));
                                }
                                line
                            }
                        }),
                        Err(e) => {
                            failed = true;
                            lines.push(e);
                        }
                    }
                }
                match path {
                    Some(Ok(_)) => lines.push("Terminal programs are now on your PATH.".into()),
                    Some(Err(e)) => {
                        failed = true;
                        lines.push(format!("Could not add Rustyard to your PATH: {e}"));
                    }
                    None => {}
                }
                for r in renamed {
                    failed |= r.is_err();
                    lines.push(r.unwrap_or_else(|e| e));
                }
                self.receipts = receipts::load_all(&self.paths);
                self.refresh_updates();
                self.notify(lines.join("\n"), failed);
            }
            Message::AskUninstall(id) => {
                if let Some(r) = self.receipt(&id).cloned() {
                    self.dialog = Some(Dialog::Uninstall(r));
                }
            }
            Message::Uninstalled(id, res) => {
                self.busy.remove(&id);
                self.receipts = receipts::load_all(&self.paths);
                self.refresh_updates();
                match res {
                    Ok(m) => self.notify(m, false),
                    Err(e) => self.notify(e, true),
                }
            }
            Message::Launch(id) => {
                if let Some(r) = self.receipt(&id)
                    && let Err(e) = install::launch(r, self.index.app(&id))
                {
                    self.notify(e.to_string(), true);
                }
            }
            Message::Url(u) => {
                if !open_url(&u) {
                    self.notify(
                        format!("No browser opened the link, so it was copied instead: {u}. Check your default browser in system settings."),
                        true,
                    );
                    return iced::clipboard::write(u);
                }
            }
            Message::Sync => {
                if self.syncing {
                    return Task::none();
                }
                self.syncing = true;
                self.sync_status = "checking…".into();
                let (paths, url, index) = (self.paths.clone(), self.config.registry_url.clone(), self.index.clone());
                return work(
                    move || match registry::sync(&paths, &url, &index) {
                        Ok(registry::SyncOutcome::Updated(i)) => Ok(Some(i)),
                        Ok(registry::SyncOutcome::Unchanged) => Ok(None),
                        Err(e) => Err(e.to_string()),
                    },
                    Message::Synced,
                );
            }
            Message::Synced(r) => {
                self.syncing = false;
                match r {
                    Ok(Some(i)) => {
                        self.index = i;
                        self.refresh_updates();
                        self.plans.clear();
                        self.sync_status = "updated".into();
                        return Task::batch([self.load_icons(), self.auto_update()]);
                    }
                    Ok(None) => {
                        self.sync_status = "up to date".into();
                        return self.auto_update();
                    }
                    Err(_) => self.sync_status = "offline, using cached".into(),
                }
            }
            Message::Scan => {
                let index = self.index.clone();
                return work(
                    move || {
                        oxidize::scan(&index)
                            .into_iter()
                            .map(|f| Found {
                                incumbent: f.incumbent.name.clone(),
                                path: f.found_at.display().to_string(),
                                commands: f.commands.clone(),
                                alternatives: f
                                    .alternatives
                                    .iter()
                                    .map(|(a, rel, n)| (a.id().to_string(), *rel, n.map(str::to_string)))
                                    .collect(),
                            })
                            .collect()
                    },
                    Message::Scanned,
                );
            }
            Message::Scanned(found) => self.found = Some(found),
            Message::Pick(id, on) => {
                if on {
                    self.picked.insert(id);
                } else {
                    self.picked.remove(&id);
                }
            }
            Message::SetTheme(t) => {
                self.config.theme = t;
                let _ = self.config.save(&self.paths);
            }
            Message::UsePackageManagers(on) => {
                self.config.use_package_managers = on;
                self.plans.clear();
                let _ = self.config.save(&self.paths);
            }
            Message::AddPath => {
                let paths = self.paths.clone();
                return work(
                    move || pathenv::add_bin_to_path(&paths).map_err(|e| e.to_string()),
                    Message::PathAdded,
                );
            }
            Message::PathAdded(r) => {
                self.path_status = Some(match r {
                    Ok(m) | Err(m) => m,
                })
            }
            Message::SystemTheme(mode) => self.system_dark = mode != Mode::Light,
            Message::Dismiss => self.notice = None,
            Message::Window(op) => return chrome::apply(op),
            Message::Icons(list) => self.icons.extend(list),
        }
        Task::none()
    }

    fn view(&self) -> Element<'_, Message> {
        let content = match &self.detail {
            Some(id) => self.detail_view(id),
            None => match self.page {
                Page::Discover => self.discover(),
                Page::Installed => self.installed(),
                Page::Updates => self.updates_view(),
                Page::Oxidize => self.oxidize_view(),
                Page::Settings => self.settings(),
                Page::Port => self.port_view(),
            },
        };
        let main = smooth::smooth(
            scrollable(
                container(container(content).max_width(1000))
                    .padding(iced::Padding {
                        top: 6.0,
                        right: 44.0,
                        bottom: 36.0,
                        left: 44.0,
                    })
                    .width(FILL),
            )
            .height(FILL),
        );
        let divider = container(Space::new()).width(1).height(FILL).style(style::divider);
        let body = row![self.sidebar(), divider, column![chrome::strip(true), main]];

        let mut layers = stack![body].width(FILL).height(FILL);
        if let Some(bar) = self.oxidize_bar() {
            // Centred over the content column, clear of the sidebar.
            layers = layers.push(row![
                Space::new().width(SIDEBAR + 1.0),
                container(opaque(bar))
                    .width(FILL)
                    .height(FILL)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::End)
                    .padding(20),
            ]);
        }
        if let Some((msg, error)) = &self.notice {
            let toast = container(
                row![
                    text(msg.as_str()).size(13).width(FILL),
                    button(text("Dismiss").size(12))
                        .style(style::link)
                        .on_press(Message::Dismiss)
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            )
            .padding([12, 16])
            .max_width(640)
            .style(style::tint(if *error { Tone::Danger } else { Tone::Patina }));
            let toast = container(container(toast).style(style::panel))
                .width(FILL)
                .height(FILL)
                .align_x(Alignment::Center)
                .align_y(Alignment::End)
                .padding(24);
            layers = layers.push(toast);
        }
        if let Some(d) = &self.dialog {
            let dialog = container(self.dialog_view(d))
                .padding(24)
                .max_width(560)
                .style(style::panel);
            layers = layers.push(opaque(
                container(dialog)
                    .width(FILL)
                    .height(FILL)
                    .align_x(Alignment::Center)
                    .align_y(Alignment::Center)
                    .style(style::backdrop),
            ));
        }
        chrome::frame(layers.into())
    }

    fn sidebar(&self) -> Element<'_, Message> {
        let updates = self.updates().len();
        let nav = |label: &'static str, page: Page, extra: Option<Element<'static, Message>>| {
            let active = self.page == page && self.detail.is_none();
            // A short orange mark beside the current page; a gap of the
            // same width keeps the labels aligned on the others.
            let mark: Element<'static, Message> = if active {
                container(Space::new()).width(3).height(14).style(style::marker).into()
            } else {
                Space::new().width(3).into()
            };
            let mut r = row![
                mark,
                text(label)
                    .size(14)
                    .font(if active { style::SEMIBOLD } else { style::UI })
                    .width(FILL)
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            if let Some(e) = extra {
                r = r.push(e);
            }
            button(r)
                .width(FILL)
                .padding(iced::Padding {
                    top: 8.0,
                    right: 10.0,
                    bottom: 8.0,
                    left: 6.0,
                })
                .style(style::nav(active))
                .on_press(Message::Nav(page))
        };
        let installed = (!self.receipts.is_empty()).then(|| faint(self.receipts.len().to_string()).size(12).into());
        let pending = (updates > 0).then(|| {
            container(text(updates.to_string()).size(11).font(style::SEMIBOLD))
                .padding([1, 7])
                .style(style::count)
                .into()
        });
        let brand = row![logo(32.0), text("rustyard").size(19).font(style::BOLD)]
            .spacing(10)
            .align_y(Alignment::Center);
        let items = container(
            column![
                container(brand).padding([0, 6]),
                Space::new().height(24),
                nav("Discover", Page::Discover, None),
                nav("Installed", Page::Installed, installed),
                nav("Updates", Page::Updates, pending),
                nav("Oxidize", Page::Oxidize, None),
                nav("Settings", Page::Settings, None),
                Space::new().height(FILL),
                // A quiet card: the filled orange is kept for the action on
                // the page itself.
                button(
                    column![
                        text("Oxidize your app").size(13).font(style::SEMIBOLD),
                        muted("Port it to Rust and list it here").size(12),
                    ]
                    .spacing(3)
                )
                .width(FILL)
                .padding([12, 12])
                .style(style::promo(self.page == Page::Port && self.detail.is_none()))
                .on_press(Message::Nav(Page::Port)),
                Space::new().height(14),
                container(faint(format!("{} apps · {}", self.index.apps.len(), self.sync_status)).size(11))
                    .padding([0, 6]),
            ]
            .spacing(2),
        )
        .padding(iced::Padding {
            top: 14.0,
            right: 14.0,
            bottom: 20.0,
            left: 14.0,
        })
        .height(FILL);
        container(column![chrome::strip(false), items])
            .width(SIDEBAR)
            .height(FILL)
            .style(style::sidebar)
            .into()
    }

    /// The single Install / Update / Open control for an application.
    fn action<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let id = app.id().to_string();
        if let Some(state) = self.busy.get(app.id()) {
            return muted(*state).size(13).into();
        }
        if app.manifest.kind != Kind::Application {
            return badge(app.manifest.kind.label(), Tone::Neutral);
        }
        if self.receipt(&id).is_some() {
            if self.updates().iter().any(|u| u.id == id) {
                return button(text("Update").size(13))
                    .padding([6, 14])
                    .style(style::primary)
                    .on_press(Message::Install(vec![id], Intent::Update))
                    .into();
            }
            return button(text("Open").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::Launch(id))
                .into();
        }
        let available = app.supports(self.host.platform.os) || matches!(self.plans.get(&id), Some(Ok(_)));
        if !available {
            return faint(format!("Not for {}", self.host.platform.os.label()))
                .size(12)
                .into();
        }
        button(text("Install").size(13).font(style::SEMIBOLD))
            .padding([6, 16])
            .style(style::secondary)
            .on_press(Message::Install(vec![id], Intent::Copy))
            .into()
    }

    fn platforms<'a>(&'a self, app: &'a App) -> Element<'a, Message> {
        let here = self.host.platform.os;
        let mut r = row![].spacing(8);
        for os in Os::ALL {
            let label = os.label();
            r = r.push(if app.supports(os) {
                if os == here {
                    text(label).size(11).style(|t: &Theme| text::Style {
                        color: Some(style::accent(t)),
                    })
                } else {
                    muted(label).size(11)
                }
            } else {
                faint(label).size(11)
            });
        }
        r.into()
    }

    fn card<'a>(&'a self, app: &'a App, replaces: Option<(String, Relation)>) -> Element<'a, Message> {
        let replaces = replaces.or_else(|| {
            app.manifest
                .alternatives_to
                .first()
                .map(|a| (self.index.incumbent_name(a.name()).to_string(), a.relation()))
        });
        let mut title = row![text(app.manifest.name.clone()).size(15).font(style::BOLD)]
            .spacing(8)
            .align_y(Alignment::Center);
        if let Some((name, rel)) = replaces {
            title = title.push(
                muted(match rel {
                    Relation::Direct => format!("replaces {name}"),
                    Relation::Partial => format!("alternative to {name}"),
                })
                .size(12),
            );
        }
        if app.manifest.kind != Kind::Application {
            title = title.push(badge(app.manifest.kind.label(), Tone::Neutral));
        }
        if self.receipt(app.id()).is_some() {
            title = title.push(badge("Installed", Tone::Patina));
        }
        let mut desc = app.description().to_string();
        if desc.chars().count() > 140 {
            desc = desc.chars().take(139).collect::<String>() + "…";
        }
        // A quiet list row: name, what it replaces, one line of description
        // and the star count. Platforms and versions live on the app's page.
        let info = row![
            self.tile(app.id(), &app.manifest.name, 40.0),
            column![title, muted(desc).size(13)].spacing(3).width(FILL)
        ]
        .spacing(14)
        .align_y(Alignment::Center);
        // The whole row opens the app; the action button inside takes its
        // own clicks first.
        button(
            row![info, self.stars(app.meta.stars), self.action(app)]
                .spacing(20)
                .align_y(Alignment::Center),
        )
        .padding([10, 12])
        .width(FILL)
        .style(style::row)
        .on_press(Message::Open(app.id().to_string()))
        .into()
    }

    fn stars<'a>(&self, n: u64) -> Element<'a, Message> {
        faint(format!("★ {}", short_number(n))).size(12).into()
    }

    /// Software found on this computer that has a Rust alternative, each
    /// with a one-click swap. Nothing is removed: the alternative is
    /// installed next to it.
    fn local_swaps(&self) -> Option<Element<'_, Message>> {
        let os = self.host.platform.os;
        let entries: Vec<(&str, &App, Relation, bool)> = self
            .found
            .as_ref()?
            .iter()
            .filter_map(|f| {
                f.alternatives.iter().find_map(|(id, rel, note)| {
                    let app = self.index.app(id)?;
                    (app.manifest.kind == Kind::Application && app.supports(os)).then_some((
                        f.incumbent.as_str(),
                        app,
                        *rel,
                        note.is_some(),
                    ))
                })
            })
            .collect();
        if entries.is_empty() {
            return None;
        }
        let todo: Vec<String> = entries
            .iter()
            // Partial ones, and those with a caveat, deserve a look one by one.
            .filter(|(_, _, rel, caveat)| *rel == Relation::Direct && !caveat)
            .map(|(_, a, ..)| a.id().to_string())
            .filter(|id| self.receipt(id).is_none() && !self.busy.contains_key(id.as_str()))
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let n = todo.len();
        // Sidebar and page padding take about 320 px; each card wants 240.
        let cols = (((self.width - 320.0).min(1000.0) / 240.0) as usize).clamp(1, 4);
        // Two rows here; the full list is on Oxidize.
        let shown = (cols * 2).min(entries.len());
        let mut head = row![
            column![
                label("On this computer"),
                muted(format!("{} tools you use have a Rust alternative.", entries.len())).size(13)
            ]
            .spacing(4)
            .width(FILL)
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if entries.len() > shown {
            head = head.push(
                button(text(format!("See all {}", entries.len())).size(13))
                    .padding([7, 14])
                    .style(style::secondary)
                    .on_press(Message::Nav(Page::Oxidize)),
            );
        }
        if n > 0 {
            head = head.push(
                button(text(format!("Replace all ({n})")).size(13).font(style::SEMIBOLD))
                    .padding([7, 16])
                    .style(style::primary)
                    .on_press(Message::Install(todo, Intent::Replace)),
            );
        }
        let card = |(inc, app, rel, _): &(&str, &App, Relation, bool)| -> Element<'_, Message> {
            let id = app.id().to_string();
            let control: Element<'_, Message> = if let Some(state) = self.busy.get(app.id()) {
                muted(*state).size(12).into()
            } else if self.receipt(&id).is_some_and(|r| !r.replaces.is_empty()) {
                badge("Replaced", Tone::Patina)
            } else if !self.replaceable(app) {
                badge("Installed", Tone::Patina)
            } else {
                // Soft, not orange: a filled button on every card drowns
                // out "Replace all", the one primary action of this section.
                button(text("Replace").size(12).font(style::SEMIBOLD))
                    .padding([5, 10])
                    .style(style::secondary)
                    .on_press(Message::Install(vec![id.clone()], Intent::Replace))
                    .into()
            };
            // The whole card opens the app; the control sits top-right.
            let head = row![
                self.tile(app.id(), &app.manifest.name, 36.0),
                column![
                    rich_text![span::<(), _>(inc.to_string()).strikethrough(true)]
                        .size(12)
                        .style(|t: &Theme| text::Style {
                            color: Some(style::faint(t)),
                        }),
                    text(app.manifest.name.clone()).size(15).font(style::BOLD),
                ]
                .spacing(2)
                .width(FILL),
                control,
            ]
            .spacing(10)
            .align_y(Alignment::Center);
            // The relation runs under the logo, across the card's full width.
            let body = column![head, relation(*rel, true),].spacing(12);
            button(body)
                .padding(14)
                .width(FILL)
                .style(style::swap)
                .on_press(Message::Open(id))
                .into()
        };
        let mut grid = column![].spacing(10);
        for chunk in entries[..shown].chunks(cols) {
            let mut r = row![].spacing(10);
            for e in chunk {
                r = r.push(card(e));
            }
            for _ in chunk.len()..cols {
                r = r.push(Space::new().width(FILL));
            }
            grid = grid.push(r);
        }
        Some(column![head, grid].spacing(16).into())
    }

    /// Featured swaps: what people replace most, each a shortcut to the
    /// alternative's page.
    fn swaps(&self) -> Element<'_, Message> {
        let mut r = row![].spacing(12);
        for id in FEATURED {
            let Some(inc) = self.index.incumbent(id) else { continue };
            let Some((app, rel, _)) = self.index.alternatives_for(inc).into_iter().next() else {
                continue;
            };
            let card = column![
                rich_text![span::<(), _>(inc.name.clone()).strikethrough(true)]
                    .size(13)
                    .style(|t: &Theme| text::Style {
                        color: Some(style::faint(t)),
                    }),
                text(app.manifest.name.clone()).size(20).font(style::BOLD),
                relation(rel, true),
            ]
            .spacing(6);
            r = r.push(
                button(card)
                    .width(FILL)
                    .padding(18)
                    .style(style::swap)
                    .on_press(Message::Open(app.id().to_string())),
            );
        }
        r.into()
    }

    fn discover(&self) -> Element<'_, Message> {
        let hits = search::search(&self.index, &self.query, Some(self.host.platform.os));
        let search_box = text_input("Search for software you use: VS Code, grep, tmux…", &self.query)
            .on_input(Message::Query)
            .padding([14, 18])
            .size(16)
            .style(style::search);
        let mut col = column![
            Space::new().height(12),
            // "Rust" in the logo orange, its "R" being the Rust logo. The
            // logo is sized so the R inside it (rows 130 to 366 of the
            // 512 px artwork) is as tall as a capital, and every word is
            // pushed down so the R's foot sits on the text baseline.
            row![
                headline_word("There’s a", None),
                row![
                    img::Image::new(RUST_LOGO.clone())
                        .width(HEADLINE_LOGO)
                        .height(HEADLINE_LOGO),
                    headline_word("ust", Some(iced::color!(0xfd5501))),
                ]
                .spacing(0),
                headline_word("alternative for that.", None),
            ]
            .spacing(11)
            .align_y(Alignment::Start)
            .wrap(),
            Space::new().height(10),
            search_box,
        ]
        .spacing(10);
        if self.query.is_empty() {
            col = col.push(Space::new().height(24));
            col = match self.local_swaps() {
                Some(local) => col.push(local),
                None => col.push(label("Popular swaps")).push(self.swaps()),
            };
        }
        let count = hits.len();
        let header = if self.query.is_empty() {
            label(&format!("All applications · {count}"))
        } else if hits.is_empty() {
            muted(format!(
                "Nothing found for “{}”. Try what the software does, like “search” or “terminal”.",
                self.query
            ))
            .size(13)
        } else {
            label(&format!("{count} results for “{}”", self.query))
        };
        col = col.push(Space::new().height(24)).push(header);
        let cards =
            Column::with_children(hits.into_iter().take(self.shown).map(|h| self.card(h.app, h.replaces))).spacing(2);
        col = col.push(cards);
        if count > self.shown {
            col = col.push(
                container(
                    button(text(format!("Show all {count}")).size(13))
                        .padding([7, 16])
                        .style(style::secondary)
                        .on_press(Message::More),
                )
                .center_x(FILL)
                .padding([8, 0]),
            );
        }
        col.into()
    }

    fn detail_view(&self, id: &str) -> Element<'_, Message> {
        let back = button(text("← Back").size(13))
            .style(style::link)
            .padding(0)
            .on_press(Message::Back);
        let Some(app) = self.index.app(id) else {
            return column![back, muted("This application is no longer in the registry.")]
                .spacing(16)
                .into();
        };
        let receipt = self.receipt(id);
        let mut actions = row![].spacing(8).align_y(Alignment::Center);
        let offer = !self.busy.contains_key(id)
            && app.manifest.kind == Kind::Application
            && app.supports(self.host.platform.os)
            && self.replaceable(app);
        if offer {
            actions = actions.push(
                button(
                    text(format!("Replace {}", self.old_names(id).join(", ")))
                        .size(14)
                        .font(style::SEMIBOLD),
                )
                .padding([9, 20])
                .style(style::primary)
                .on_press(Message::Install(vec![id.into()], Intent::Replace)),
            );
        }
        actions = actions.push(if offer && receipt.is_none() {
            button(text("Install copy").size(14).font(style::SEMIBOLD))
                .padding([9, 20])
                .style(style::secondary)
                .on_press(Message::Install(vec![id.into()], Intent::Copy))
                .into()
        } else {
            self.action(app)
        });
        if receipt.is_some() {
            if self.updates().iter().any(|u| u.id == id) {
                actions = actions.push(
                    button(text("Open").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::Launch(id.into())),
                );
            }
            if !self.busy.contains_key(id) {
                actions = actions.push(
                    button(text("Uninstall").size(13))
                        .padding([6, 14])
                        .style(style::danger)
                        .on_press(Message::AskUninstall(id.into())),
                );
            }
        }
        actions = actions.push(
            button(text("Repository").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::Url(app.manifest.repository.clone())),
        );
        if let Some(h) = &app.meta.homepage {
            actions = actions.push(
                button(text("Website").size(13))
                    .padding([6, 14])
                    .style(style::secondary)
                    .on_press(Message::Url(h.clone())),
            );
        }

        let mut kind_row = row![badge(app.manifest.kind.label(), Tone::Neutral)].spacing(6);
        if let Some(c) = &app.manifest.category {
            kind_row = kind_row.push(faint("·").size(12));
            kind_row = kind_row.push(badge(c.clone(), Tone::Neutral));
        }
        if app.meta.archived {
            kind_row = kind_row.push(badge("Archived", Tone::Warn));
        }
        let header = row![
            self.tile(app.id(), &app.manifest.name, 72.0),
            column![
                text(app.manifest.name.clone()).size(28).font(style::BOLD),
                kind_row,
                muted(app.description()).size(14)
            ]
            .spacing(6)
            .width(FILL),
        ]
        .spacing(18)
        .align_y(Alignment::Center);

        let fact = |k: &'static str, v: String| row![faint(k).size(12).width(120), text(v).size(13)].spacing(8);
        let facts = column![
            fact(
                "Latest version",
                app.meta
                    .latest_version
                    .as_deref()
                    .map(version::display)
                    .unwrap_or("–")
                    .to_string()
            ),
            fact(
                "Installed",
                receipt
                    .map(|r| version::display(&r.version).to_string())
                    .unwrap_or_else(|| "No".into())
            ),
            fact("License", app.meta.license.clone().unwrap_or_else(|| "–".into())),
            fact("GitHub stars", short_number(app.meta.stars)),
            fact("Rust share", format!("{}% of the code", app.meta.rust_percent)),
            fact(
                "Last activity",
                app.meta
                    .pushed_at
                    .as_deref()
                    .map(|d| d.get(..10).unwrap_or(d))
                    .unwrap_or("–")
                    .to_string()
            ),
        ]
        .spacing(6);
        let platforms = column![faint("Platforms").size(12), self.platforms(app)].spacing(6);

        let mut replaces = column![label("Replaces")].spacing(10);
        if app.manifest.alternatives_to.is_empty() {
            replaces = replaces.push(muted("No mapping listed.").size(13));
        }
        for alt in &app.manifest.alternatives_to {
            let mut c = column![
                row![
                    text(self.index.incumbent_name(alt.name()).to_string())
                        .size(14)
                        .font(style::SEMIBOLD),
                    relation(alt.relation(), false)
                ]
                .spacing(12)
                .align_y(Alignment::Center)
            ]
            .spacing(3);
            if let Some(n) = alt.notes() {
                c = c.push(muted(n.to_string()).size(13));
            }
            replaces = replaces.push(c);
        }

        let mut col = column![
            back,
            header,
            actions,
            receipt.filter(|r| !r.replaces.is_empty()).map(|r| self.replaced(r)),
            Space::new().height(4),
            panel(row![facts.width(FILL), platforms.width(FILL)].spacing(24)),
            panel(replaces),
        ]
        .spacing(16);

        let tech_toggle = button(
            text(if self.show_tech {
                "Hide technical details"
            } else {
                "Show technical details"
            })
            .size(13),
        )
        .style(style::link)
        .padding(0)
        .on_press(Message::ToggleTech);
        col = col.push(tech_toggle);
        if self.show_tech {
            col = col.push(self.technical(app, receipt));
        }
        col.push(
            faint("Rustyard checks where software comes from, not what it does. Being open source or written in Rust does not make software safe.")
                .size(11),
        )
        .into()
    }

    fn technical<'a>(&'a self, app: &'a App, receipt: Option<&'a Receipt>) -> Element<'a, Message> {
        let mono = |s: String| text(s).size(12).font(style::MONO);
        let mut c = column![].spacing(4);
        match self.plans.get(app.id()) {
            None => c = c.push(muted("Working out how to install on this computer…").size(12)),
            Some(Err(e)) => c = c.push(mono(format!("install: {e}"))),
            Some(Ok(p)) => {
                c = c.push(mono(format!("method:       {}", p.method_label())));
                match &p.action {
                    Action::Download {
                        url, file_name, size, ..
                    } => {
                        c = c.push(mono(format!("asset:        {file_name} ({size} bytes)")));
                        c = c.push(mono(format!("source:       {url}")));
                    }
                    Action::Package { manager, package } => {
                        let cmd = manager
                            .command(true, package)
                            .map(|c| c.display())
                            .unwrap_or_else(|e| e.to_string());
                        c = c.push(mono(format!("command:      {cmd}")));
                    }
                }
                c = c.push(mono(format!("verification: {}", p.verification.label())));
                for n in &p.notes {
                    c = c.push(mono(format!("note:         {n}")));
                }
            }
        }
        c = c.push(mono(format!("platform:     {}", self.host.platform)));
        if let Some(cr) = &app.meta.crate_name {
            c = c.push(mono(format!("crate:        {cr}")));
        }
        if let Some(r) = receipt {
            c = c.push(mono(format!("installed as: {}", r.method.label())));
            c = c.push(mono(format!("verified:     {}", r.verification.label())));
            for f in r.files.iter().chain(&r.executables) {
                c = c.push(mono(format!("owns:         {}", f.display())));
            }
        }
        container(c).padding(14).width(FILL).style(style::code).into()
    }

    fn port_view(&self) -> Element<'_, Message> {
        let code = |lines: &[&str]| -> Element<'_, Message> {
            container(
                Column::with_children(
                    lines
                        .iter()
                        .map(|l| text(l.to_string()).size(12).font(style::MONO).into()),
                )
                .spacing(2),
            )
            .padding(14)
            .width(FILL)
            .style(style::code)
            .into()
        };
        let step = |n: &str, title: &'static str, body: &'static str| {
            row![
                container(text(n.to_string()).size(12).font(style::SEMIBOLD))
                    .padding([2, 8])
                    .style(style::tile),
                column![text(title).size(15).font(style::BOLD), muted(body).size(13)]
                    .spacing(3)
                    .width(FILL),
            ]
            .spacing(12)
        };
        let link = |label: &'static str, url: &'static str| {
            button(text(label).size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::Url(url.into()))
        };
        column![
            heading(
                "Oxidize your app",
                "Rewrite a tool you made in Rust, then put it in front of everyone looking for a faster one."
            ),
            label("1 · Port it to Rust"),
            muted("Rust Anything is a third-party, open-source (MIT) tool. It records how your current program behaves, replays the same inputs against the Rust port and shows where the two differ, so you can rewrite piece by piece. It runs locally with no account. Rustyard does not vouch for it; read what it does before running it.")
                .size(13),
            code(&["cargo install rust-anything", "rust-anything doctor", "rust-anything analyze ."]),
            muted("`analyze` ranks what to port first. Your coding agent writes the Rust; `diff` and `gate` check it against the recording. A pass covers only the inputs that were tested.").size(13),
            row![link("Rust Anything on GitHub", RUST_ANYTHING)].spacing(8),
            Space::new().height(12),
            label("2 · List it on Rustyard"),
            step("1", "Publish releases", "A public GitHub repository, mostly Rust, with prebuilt downloads (zip or tar.gz per platform) on each release. Add a SHA-256 checksum file so installs show as verified."),
            step("2", "Write a manifest", "A few lines of TOML in registry/apps/<id>.toml. No scripts: Rustyard only downloads and unpacks."),
            code(&[
                "name = \"mytool\"",
                "repository = \"https://github.com/you/mytool\"",
                "category = \"terminal\"",
                "alternatives_to = [\"grep\"]",
            ]),
            step("3", "Check it locally", "The registry tool resolves your latest release on all six platforms and tells you what is missing."),
            code(&["rustyard-registry validate registry"]),
            step("4", "Open a pull request", "Once merged, the daily registry build picks it up and every Rustyard sees it on the next sync."),
            row![link("Contribution guide", CONTRIBUTING)].spacing(8),
        ]
        .spacing(12)
        .into()
    }

    /// What an app replaced, and the way back.
    fn replaced<'a>(&self, r: &'a Receipt) -> Element<'a, Message> {
        let names = |mode| {
            let v: Vec<&str> = r
                .replaces
                .iter()
                .filter(|t| t.mode == mode)
                .map(|t| t.command.as_str())
                .collect();
            (!v.is_empty()).then(|| v.join(", "))
        };
        let mut line = row![].spacing(8).align_y(Alignment::Center);
        if let Some(n) = names(NameMode::Redirect) {
            line = line.push(muted(format!("Replaces {n}: the old name opens {}.", r.name)).size(12));
        }
        if let Some(n) = names(NameMode::Retire) {
            line = line.push(muted(format!("Replaces {n}: the old name is retired.")).size(12));
        }
        if !self.busy.contains_key(&r.id) {
            line = line.push(
                button(text("Undo").size(12))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::Restore(r.id.clone())),
            );
        }
        line.into()
    }

    fn installed(&self) -> Element<'_, Message> {
        let mut col = column![heading(
            "Installed",
            "Applications Rustyard installed and keeps track of."
        )]
        .spacing(16);
        if self.receipts.is_empty() {
            return col
                .push(muted("Nothing installed yet. Find something on Discover.").size(14))
                .push(
                    button(text("Go to Discover").size(13))
                        .padding([6, 14])
                        .style(style::primary)
                        .on_press(Message::Nav(Page::Discover)),
                )
                .into();
        }
        let mut list = Vec::new();
        for r in &self.receipts {
            let busy = self.busy.get(&r.id);
            let mut actions = row![].spacing(8).align_y(Alignment::Center);
            match busy {
                Some(s) => actions = actions.push(muted(*s).size(13)),
                None => {
                    if !matches!(r.method, Method::Package { .. }) {
                        let id = r.id.clone();
                        actions = actions.push(
                            checkbox(self.config.auto_update.contains(&r.id))
                                .label("Auto-update")
                                .text_size(12)
                                .on_toggle(move |on| Message::AutoUpdate(id.clone(), on)),
                        );
                    }
                    actions = actions
                        .push(
                            button(text("Open").size(13))
                                .padding([6, 14])
                                .style(style::secondary)
                                .on_press(Message::Launch(r.id.clone())),
                        )
                        .push(
                            button(text("Uninstall").size(13))
                                .padding([6, 10])
                                .style(style::danger)
                                .on_press(Message::AskUninstall(r.id.clone())),
                        );
                }
            }
            let tone = if r.verification.is_verified() {
                Tone::Patina
            } else {
                Tone::Warn
            };
            let info = mouse_area(
                row![
                    self.tile(&r.id, &r.name, 40.0),
                    column![
                        row![
                            text(r.name.clone()).size(15).font(style::BOLD),
                            muted(version::display(&r.version).to_string()).size(13)
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        row![muted(r.method.label()).size(12), badge(r.verification.label(), tone)]
                            .spacing(8)
                            .align_y(Alignment::Center),
                        (!r.replaces.is_empty()).then(|| self.replaced(r)),
                    ]
                    .spacing(4)
                    .width(FILL)
                ]
                .spacing(14)
                .align_y(Alignment::Center),
            )
            .interaction(mouse::Interaction::Pointer)
            .on_press(Message::Open(r.id.clone()));
            list.push(row![info, actions].spacing(12).align_y(Alignment::Center).into());
        }
        col = col.push(group(list));
        if !pathenv::bin_on_path(&self.paths) && self.receipts.iter().any(|r| !r.executables.is_empty()) {
            col = col.push(
                row![
                    muted(format!(
                        "Terminal programs are in {}, which is not on your PATH.",
                        self.paths.bin.display()
                    ))
                    .size(13)
                    .width(FILL),
                    button(text("Add to PATH").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::AddPath)
                ]
                .spacing(12)
                .align_y(Alignment::Center),
            );
            if let Some(s) = &self.path_status {
                col = col.push(muted(s.clone()).size(12));
            }
        }
        col.into()
    }

    fn updates_view(&self) -> Element<'_, Message> {
        let updates = self.updates();
        let check = button(
            text(if self.syncing {
                "Checking…"
            } else {
                "Check for updates"
            })
            .size(13),
        )
        .padding([6, 14])
        .style(style::secondary)
        .on_press_maybe((!self.syncing).then_some(Message::Sync));
        let mut top = row![
            heading("Updates", "New versions of applications Rustyard installed."),
            Space::new().width(FILL),
            check
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if !updates.is_empty() {
            let ids: Vec<String> = updates.iter().map(|u| u.id.clone()).collect();
            top = top.push(
                button(text("Update all").size(13))
                    .padding([6, 14])
                    .style(style::primary)
                    .on_press(Message::Install(ids, Intent::Update)),
            );
        }
        let mut col = column![top, faint(format!("Registry {}.", self.sync_status)).size(12)].spacing(16);
        if updates.is_empty() {
            col = col.push(panel(muted("Everything is up to date.").size(14)));
        }
        let mut rows = Vec::new();
        for u in updates {
            let Some(app) = self.index.app(&u.id) else { continue };
            rows.push(
                row![
                    self.tile(&u.id, &u.name, 40.0),
                    column![
                        text(u.name.clone()).size(15).font(style::BOLD),
                        muted(format!(
                            "{} → {}",
                            version::display(&u.installed),
                            version::display(&u.latest)
                        ))
                        .size(13)
                    ]
                    .spacing(3)
                    .width(FILL),
                    self.action(app),
                ]
                .spacing(14)
                .align_y(Alignment::Center)
                .into(),
            );
        }
        if !rows.is_empty() {
            col = col.push(group(rows));
        }
        col.push(
            faint("Applications installed through a package manager are updated by that package manager.").size(12),
        )
        .into()
    }

    fn oxidize_view(&self) -> Element<'_, Message> {
        let scanned = self.found.is_some();
        let mut top = row![
            heading(
                "Oxidize your stack",
                "Programs on this computer that have a Rust alternative."
            ),
            Space::new().width(FILL),
        ]
        .spacing(8)
        .align_y(Alignment::Center);
        if scanned {
            top = top.push(
                button(text("Scan again").size(13))
                    .padding([7, 14])
                    .style(style::secondary)
                    .on_press(Message::Scan),
            );
        }
        let note = faint(
            "The scan checks programs on your PATH and runs only on this computer. Replacing changes what the \
             old name opens; the old program stays installed.",
        )
        .size(12);
        let legend = row![relation(Relation::Direct, false), relation(Relation::Partial, false)]
            .spacing(24)
            .wrap();
        let mut col = column![top, note, legend].spacing(12);
        let Some(found) = &self.found else {
            return col
                .push(Space::new().height(8))
                .push(panel(
                    row![
                        muted("Find the programs you use that have a Rust alternative.")
                            .size(14)
                            .width(FILL),
                        button(text("Scan this computer").size(13).font(style::SEMIBOLD))
                            .padding([7, 16])
                            .style(style::primary)
                            .on_press(Message::Scan),
                    ]
                    .spacing(12)
                    .align_y(Alignment::Center),
                ))
                .into();
        };
        if found.is_empty() {
            return col
                .push(panel(
                    muted("None of the programs the registry knows about are on this computer.").size(14),
                ))
                .into();
        }
        let os = self.host.platform.os;
        for f in found {
            let mut rows = column![];
            for (i, (id, rel, notes)) in f.alternatives.iter().enumerate() {
                let Some(app) = self.index.app(id) else { continue };
                let installed = self.receipt(id).is_some();
                let available = app.supports(os) && app.manifest.kind == Kind::Application;
                let picked = self.picked.contains(id);
                // Left: the pick. Right: state for what cannot be picked.
                let pick: Element<'_, Message> = if available && !installed {
                    let id2 = id.clone();
                    checkbox(picked)
                        .on_toggle(move |on| Message::Pick(id2.clone(), on))
                        .into()
                } else {
                    Space::new().width(16).into()
                };
                let mut desc = app.description().to_string();
                if desc.chars().count() > 110 {
                    desc = desc.chars().take(109).collect::<String>() + "…";
                }
                let mut info = column![
                    row![
                        text(app.manifest.name.clone()).size(14).font(style::BOLD),
                        relation_tag(*rel),
                        faint(format!("★ {}", short_number(app.meta.stars))).size(12),
                    ]
                    .spacing(10)
                    .align_y(Alignment::Center),
                    muted(desc).size(13),
                ]
                .spacing(3)
                .width(FILL);
                if let Some(n) = notes {
                    info = info.push(faint(n.clone()).size(12));
                }
                let trailing: Element<'_, Message> = if installed {
                    badge("Installed", Tone::Patina)
                } else if !available {
                    faint(format!("Not for {}", os.label())).size(12).into()
                } else {
                    button(text("Details").size(12))
                        .padding([4, 8])
                        .style(style::quiet)
                        .on_press(Message::Open(id.clone()))
                        .into()
                };
                let line = row![pick, self.tile(id, &app.manifest.name, 36.0), info, trailing]
                    .spacing(14)
                    .align_y(Alignment::Center);
                // Clicking a row ticks it; one already installed opens its page.
                let press = if installed || !available {
                    Message::Open(id.clone())
                } else {
                    Message::Pick(id.clone(), !picked)
                };
                if i > 0 {
                    rows = rows.push(
                        container(container(Space::new()).width(FILL).height(1).style(style::divider)).padding([0, 12]),
                    );
                }
                rows = rows.push(
                    button(line)
                        .width(FILL)
                        .padding([12, 12])
                        .style(style::pick_row)
                        .on_press(press),
                );
            }
            col = col.push(Space::new().height(8)).push(
                row![
                    text(f.incumbent.clone()).size(15).font(style::SEMIBOLD),
                    faint(f.path.clone()).size(11).font(style::MONO),
                ]
                .spacing(10)
                .align_y(Alignment::Center),
            );
            col = col.push(container(rows).padding(6).width(FILL).style(style::card));
        }
        // Room under the last card for the floating bar.
        col.push(Space::new().height(72)).into()
    }

    /// Picked alternatives on Oxidize that are not installed yet.
    fn picked_ids(&self) -> Vec<String> {
        self.picked
            .iter()
            .filter(|id| self.receipt(id).is_none())
            .cloned()
            .collect()
    }

    /// The bar pinned to the bottom of Oxidize once something is picked,
    /// so picks can be acted on without scrolling to the end.
    fn oxidize_bar(&self) -> Option<Element<'_, Message>> {
        if self.page != Page::Oxidize || self.detail.is_some() || self.found.as_ref().is_none_or(|f| f.is_empty()) {
            return None;
        }
        let ids = self.picked_ids();
        let n = ids.len();
        if n == 0 {
            return None;
        }
        let choice = |intent| Some(Message::Install(ids.clone(), intent));
        let summary = if n == 1 {
            text("1 alternative picked").size(13).font(style::SEMIBOLD)
        } else {
            text(format!("{n} alternatives picked")).size(13).font(style::SEMIBOLD)
        };
        Some(
            container(
                row![
                    summary.width(FILL),
                    button(text("Install copy").size(13))
                        .padding([7, 14])
                        .style(style::secondary)
                        .on_press_maybe(choice(Intent::Copy)),
                    button(text("Replace").size(13).font(style::SEMIBOLD))
                        .padding([7, 18])
                        .style(style::primary)
                        .on_press_maybe(choice(Intent::Replace)),
                ]
                .spacing(8)
                .align_y(Alignment::Center),
            )
            .padding([10, 12])
            .max_width(640)
            .style(style::bar)
            .into(),
        )
    }

    fn settings(&self) -> Element<'_, Message> {
        // System / Dark / Light as one segmented control.
        let segment = |label: &'static str, c: ThemeChoice| {
            button(text(label).size(13))
                .padding([5, 14])
                .style(style::segment(self.config.theme == c))
                .on_press(Message::SetTheme(c))
        };
        let segments = container(
            row![
                segment("System", ThemeChoice::System),
                segment("Dark", ThemeChoice::Dark),
                segment("Light", ThemeChoice::Light)
            ]
            .spacing(2),
        )
        .padding(3)
        .style(style::segments);
        // One setting: what it is on the left, its control on the right.
        let setting = |title: String, notes: Vec<text::Text<'static>>, control: Option<Element<'static, Message>>| {
            let mut info = column![text(title).size(14)].spacing(3).width(FILL);
            for n in notes {
                info = info.push(n);
            }
            let mut r = row![info].spacing(16).align_y(Alignment::Center);
            if let Some(c) = control {
                r = r.push(c);
            }
            Element::from(r)
        };
        // Homebrew formulae and casks are two managers with one name.
        let mut labels: Vec<&str> = self.host.managers.iter().map(|m| m.label()).collect();
        labels.dedup();
        let managers = if labels.is_empty() {
            "none".to_string()
        } else {
            labels.join(", ")
        };
        let path_control: Element<'static, Message> = if pathenv::bin_on_path(&self.paths) {
            badge("On PATH", Tone::Patina)
        } else {
            button(text("Add to PATH").size(13))
                .padding([6, 14])
                .style(style::secondary)
                .on_press(Message::AddPath)
                .into()
        };
        let mut path_notes = vec![faint(self.paths.bin.display().to_string()).size(12).font(style::MONO)];
        if let Some(s) = &self.path_status {
            path_notes.push(muted(s.clone()).size(12));
        }
        column![
            heading(
                "Settings",
                "Rustyard has no accounts, no telemetry and no background service."
            ),
            Space::new().height(4),
            label("Appearance"),
            group(vec![setting("Theme".into(), vec![], Some(segments.into()))]),
            Space::new().height(4),
            label("Installation"),
            group(vec![
                setting(
                    "Use package managers on this computer".into(),
                    vec![
                        muted(format!(
                            "When no direct download fits. Found: {managers}. Rustyard never installs a package manager."
                        ))
                        .size(12)
                    ],
                    Some(
                        checkbox(self.config.use_package_managers)
                            .on_toggle(Message::UsePackageManagers)
                            .into()
                    ),
                ),
                setting("Install location".into(), path_notes, Some(path_control)),
            ]),
            Space::new().height(4),
            label("Registry"),
            group(vec![setting(
                format!("{} applications", self.index.apps.len()),
                vec![
                    muted(format!(
                        "{}, generated {}",
                        capitalize(&self.sync_status),
                        self.index.generated_at.get(..10).unwrap_or("–")
                    ))
                    .size(12),
                    faint(self.config.registry_url.clone()).size(11).font(style::MONO),
                ],
                Some(
                    button(text(if self.syncing { "Syncing…" } else { "Sync now" }).size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press_maybe((!self.syncing).then_some(Message::Sync))
                        .into()
                ),
            )]),
            Space::new().height(4),
            label("About"),
            group(vec![setting(
                format!("Rustyard {}", env!("CARGO_PKG_VERSION")),
                vec![
                    muted(format!("MIT license · {}", self.host.platform)).size(12),
                    faint(self.paths.data.display().to_string()).size(11).font(style::MONO),
                    // CC-BY asks for credit where the logo is distributed.
                    faint(
                        "Rust logo © Rust Foundation, CC-BY 4.0, from rust-lang/rust-artwork (converted to PNG and recoloured). \
                         Rustyard is not affiliated with or endorsed by the Rust Foundation."
                    )
                    .size(11),
                ],
                None,
            )]),
        ]
        .spacing(12)
        .into()
    }

    /// The two ways to replace, and everything to know before choosing.
    fn mode_choice<'a>(&'a self, ids: Vec<&str>, mode: NameMode, blocked: &Option<String>) -> Element<'a, Message> {
        let (redirect, retire) = match ids.as_slice() {
            [id] => {
                let old = self.old_names(id).join(", ");
                let new = self.index.app(id).map_or(*id, |a| a.manifest.name.as_str());
                (
                    format!("Typing {old} opens {new}"),
                    format!("Retire {old} and use only {new}"),
                )
            }
            _ => (
                "The old names open the new apps".into(),
                "Retire the old names and use only the new ones".into(),
            ),
        };
        let option = |label: String, value| {
            radio(label, value, Some(mode), Message::SetMode)
                .size(16)
                .text_size(13)
                .style(|t: &Theme, status| radio::Style {
                    dot_color: style::accent(t),
                    border_color: style::accent(t),
                    ..radio::default(t, status)
                })
        };
        let mut col = column![
            option(redirect, NameMode::Redirect),
            option(retire, NameMode::Retire),
            muted(
                "For commands you type in a terminal. The old program stays installed, and programs that use it keep \
                 working. The new app may take different options. You can undo this at any time."
            )
            .size(12),
        ]
        .spacing(8);
        let warn = |s: String| {
            text(s).size(12).style(|t: &Theme| text::Style {
                color: Some(t.palette().warning),
            })
        };
        // What an alternative cannot do.
        for id in ids {
            let names = self.old_names(id);
            for f in self.found.iter().flatten() {
                if f.commands.iter().any(|c| names.contains(c))
                    && let Some((_, rel, note)) = f.alternatives.iter().find(|(a, ..)| a == id)
                    && (*rel == Relation::Partial || note.is_some())
                {
                    let why = note
                        .as_deref()
                        .unwrap_or("It covers only part of what the old program does.");
                    col = col.push(warn(format!("{}: {why}", f.incumbent)));
                }
            }
        }
        if let Some(why) = blocked {
            col = col.push(warn(why.clone())).push(
                button(text("Copy the command").size(12))
                    .padding(0)
                    .style(style::link)
                    .on_press(Message::Copy(replace::ALLOW_COMMAND.into())),
            );
        }
        col.into()
    }

    fn dialog_view(&self, d: &Dialog) -> Element<'_, Message> {
        match d {
            Dialog::Install {
                plans,
                update,
                add_path,
                replace,
                blocked,
            } => {
                let verb = match (update, replace) {
                    (true, _) => "Update",
                    (_, Some(_)) => "Replace",
                    _ => "Install",
                };
                let title = if let (Some(_), [p]) = (replace, plans.as_slice()) {
                    format!("Replace {} with {}?", self.old_names(&p.id).join(", "), p.name)
                } else if replace.is_some() {
                    format!("Replace with {} applications?", plans.len())
                } else if plans.len() == 1 {
                    format!("{verb} {} {}?", plans[0].name, version::display(&plans[0].version))
                } else {
                    format!("{verb} {} applications?", plans.len())
                };
                let mut col = column![text(title).size(20).font(style::BOLD)].spacing(14);
                for p in plans {
                    let tone = if p.verification.is_verified() {
                        Tone::Patina
                    } else {
                        Tone::Warn
                    };
                    let mut c = column![
                        row![
                            text(p.name.clone()).size(14).font(style::SEMIBOLD),
                            badge(p.verification.label(), tone)
                        ]
                        .spacing(8)
                        .align_y(Alignment::Center),
                        muted(p.summary()).size(13),
                    ]
                    .spacing(4);
                    if !p.verification.is_verified() {
                        c = c.push(text(p.verification.explain()).size(12).style(|t: &Theme| text::Style {
                            color: Some(t.palette().warning),
                        }));
                    }
                    for n in &p.notes {
                        c = c.push(muted(n.clone()).size(12));
                    }
                    if p.elevated {
                        c = c.push(text("Your system will ask for an administrator password.").size(12));
                    }
                    col = col.push(c);
                }
                if let Some(mode) = replace {
                    let auto = plans.iter().filter(|p| p.is_automatic()).map(|p| p.id.as_str());
                    col = col.push(self.mode_choice(auto.collect(), *mode, blocked));
                    for p in plans.iter().filter(|p| !p.is_automatic()) {
                        col = col.push(
                            muted(format!(
                                "{} has its own installer, so the old name is left alone.",
                                p.name
                            ))
                            .size(12),
                        );
                    }
                }
                if !pathenv::bin_on_path(&self.paths) {
                    col = col.push(
                        checkbox(*add_path)
                            .label(format!(
                                "Let terminals find installed programs (adds {} to your PATH)",
                                self.paths.bin.display()
                            ))
                            .text_size(13)
                            .on_toggle(Message::SetAddPath),
                    );
                }
                col.push(
                    row![
                        Space::new().width(FILL),
                        button(text("Cancel").size(13))
                            .padding([6, 14])
                            .style(style::secondary)
                            .on_press(Message::Cancel),
                        replace.map(|_| {
                            button(text("Install copy").size(13))
                                .padding([6, 14])
                                .style(style::secondary)
                                .on_press(Message::ConfirmCopy)
                        }),
                        button(text(verb).size(13))
                            .padding([6, 18])
                            .style(style::primary)
                            .on_press(Message::Confirm),
                    ]
                    .spacing(8),
                )
                .into()
            }
            Dialog::Replace { id, mode, blocked } => column![
                text(format!(
                    "Replace {} with {}?",
                    self.old_names(id).join(", "),
                    self.receipt(id).map_or(id.as_str(), |r| r.name.as_str())
                ))
                .size(20)
                .font(style::BOLD),
                self.mode_choice(vec![id], *mode, blocked),
                row![
                    Space::new().width(FILL),
                    button(text("Cancel").size(13))
                        .padding([6, 14])
                        .style(style::secondary)
                        .on_press(Message::Cancel),
                    button(text("Replace").size(13))
                        .padding([6, 18])
                        .style(style::primary)
                        .on_press(Message::Confirm),
                ]
                .spacing(8),
            ]
            .spacing(14)
            .into(),
            Dialog::Uninstall(r) => {
                let what = match &r.method {
                    Method::Package { manager, package } => format!("Rustyard will ask {} to remove `{package}`.", manager.label()),
                    Method::Assisted { .. } => {
                        "Rustyard will delete the installer it downloaded. Remove the application itself from your system settings.".into()
                    }
                    Method::Managed { .. } => format!(
                        "Rustyard will delete the {} files and folders it installed. Your settings and data are not touched.",
                        r.files.len() + r.executables.len()
                    ),
                };
                column![
                    text(format!("Uninstall {}?", r.name)).size(20).font(style::BOLD),
                    muted(what).size(13),
                    row![
                        Space::new().width(FILL),
                        button(text("Cancel").size(13))
                            .padding([6, 14])
                            .style(style::secondary)
                            .on_press(Message::Cancel),
                        button(text("Uninstall").size(13))
                            .padding([6, 18])
                            .style(style::danger)
                            .on_press(Message::Confirm),
                    ]
                    .spacing(8),
                ]
                .spacing(14)
                .into()
            }
        }
    }
}
