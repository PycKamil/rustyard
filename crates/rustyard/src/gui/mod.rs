//! The native interface (iced, software-rendered). All work that touches
//! the network or disk runs on a short-lived thread; the UI never blocks.

mod actions;
mod alternatives;
mod apps;
mod chrome;
mod dialog;
mod icons;
mod library;
mod settings;
mod sidebar;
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
use rustyard_core::start_menu::{self, Own};
use rustyard_core::{oxidize, pathenv, search, self_update, version};
use std::collections::{BTreeSet, HashMap};
use std::path::PathBuf;
use style::Tone;

const FILL: Length = Length::Fill;
/// Width of the navigation sidebar.
const SIDEBAR: f32 = 232.0;
const VERSION: &str = env!("CARGO_PKG_VERSION");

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
    Uninstall(Box<Receipt>),
}

/// Where an update of Rustyard itself stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OwnUpdate {
    Idle,
    Running,
    /// The new version is in place and opens at the next start.
    Done,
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
    /// Put Rustyard in the Start menu, or take it out.
    StartMenu(bool),
    /// “Not now” to the offer on Discover.
    SkipStartMenu,
    UpdateSelf,
    SelfUpdated(Result<(), String>),
    Restart,
    StartMenuDone(Result<Own, String>),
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
    /// Rustyard's own Start menu entry; `None` where there is no Start menu.
    start_menu: Option<Own>,
    own_update: OwnUpdate,
    /// This program's file, for updating and restarting it.
    exe: Option<PathBuf>,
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
/// 128 px from the official SVG, close to its 2x size on screen, so it stays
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

/// The Discover headline: 36 pt bold. The R inside the Rust logo runs
/// from 25.5% to 71.7% of the logo's height, so a logo of 18.6 / 0.462 px
/// makes it as tall as the lowercase "ust" beside it (Helvetica Neue's
/// x-height is 18.6 px at 36 pt), which keeps the gear about as tall as the
/// words. The website does the same.
const HEADLINE_SIZE: f32 = 36.0;
const HEADLINE_LOGO: f32 = 40.3;
/// How far the logo moves down so the R's foot (71.7% down it, 28.9 px)
/// meets the words' baseline, 36.9 px below the top of their line.
const HEADLINE_LOGO_TOP: f32 = 8.0;

fn headline_word<'a>(s: &'a str, color: Option<iced::Color>) -> Element<'a, Message> {
    let mut t = text(s).size(HEADLINE_SIZE).font(style::BOLD);
    if let Some(c) = color {
        t = t.color(c);
    }
    t.into()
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
        let own = cfg!(windows).then(|| start_menu::own_state(&paths));
        // The copy it opened is gone, so it can only mean this one now.
        let own = match own {
            Some(Own::Broken) if start_menu::add_own(&paths).is_ok() => Some(Own::Here),
            o => o,
        };
        let exe = self_update::this_program();
        if let Some(exe) = &exe {
            self_update::clean_up(exe);
        }
        let state = Rustyard {
            start_menu: own,
            own_update: OwnUpdate::Idle,
            exe,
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

    /// The newer Rustyard, until it is in place.
    fn own_release(&self) -> Option<&self_update::Release> {
        self_update::available(&self.index, VERSION).filter(|_| self.own_update != OwnUpdate::Done)
    }

    /// Why this copy of Rustyard cannot update itself, if it cannot.
    fn own_managed(&self) -> Option<&'static str> {
        self.exe.as_deref().and_then(self_update::managed_elsewhere)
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
}
