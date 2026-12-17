//! The optional command-line interface. Same engine as the GUI.

use clap::{Parser, Subcommand};
use rustyard_core::config::Config;
use rustyard_core::install::{self, Host, Progress};
use rustyard_core::manifest::Relation;
use rustyard_core::paths::Paths;
use rustyard_core::platform::Os;
use rustyard_core::receipts::{self, Method};
use rustyard_core::registry::{self, Index};
use rustyard_core::{Result, bail, oxidize, pathenv, replace, search, self_update, version};
use std::io::{IsTerminal, Write};

const VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Parser)]
#[command(name = "rustyard", version, about = "There's a Rust alternative for that.")]
pub struct Cli {
    #[command(subcommand)]
    pub command: Option<Command>,
}

#[derive(Subcommand)]
pub enum Command {
    /// Search applications, or what they replace ("vscode", "grep").
    Search { query: Vec<String> },
    /// Show details about an application.
    Info { app: String },
    /// Install an application next to what you already have.
    Install {
        app: String,
        /// Do not ask for confirmation.
        #[arg(short, long)]
        yes: bool,
    },
    /// Install an application and let it take over the old program's name in
    /// your terminals ("rustyard replace eza" makes `ls` open eza).
    Replace {
        app: String,
        /// Make the old name stop working instead of opening the new app.
        #[arg(long)]
        retire: bool,
        /// Do not ask for confirmation.
        #[arg(short, long)]
        yes: bool,
    },
    /// Undo `replace`: the old name opens the original program again.
    Restore { app: String },
    /// Update installed applications, or Rustyard itself ("rustyard update
    /// rustyard").
    Update {
        app: Option<String>,
        #[arg(long)]
        all: bool,
        #[arg(short, long)]
        yes: bool,
        /// Only apps with auto-update on, and only updates that can run
        /// unattended (verified, portable, no admin rights). For schedulers.
        #[arg(long)]
        auto: bool,
    },
    /// Turn automatic updates on or off for an application, or list them.
    AutoUpdate {
        app: Option<String>,
        /// Turn it off instead.
        #[arg(long)]
        off: bool,
    },
    /// Remove an application Rustyard installed.
    Uninstall {
        app: String,
        #[arg(short, long)]
        yes: bool,
    },
    /// List installed applications.
    List,
    /// Find software on this computer that has a Rust alternative.
    Oxidize,
    /// Download the latest registry.
    Sync,
    /// Show where programs are installed and whether that is on PATH.
    Path {
        /// Add the directory to your PATH.
        #[arg(long)]
        add: bool,
    },
    /// Open the graphical interface (the default with no command).
    Gui,
}

struct Ctx {
    paths: Paths,
    config: Config,
    host: Host,
    index: Index,
}

impl Ctx {
    fn new() -> Result<Ctx> {
        let paths = Paths::detect()?;
        let config = Config::load(&paths);
        let host = Host::detect().ok_or_else(|| rustyard_core::Error::new("unsupported operating system"))?;
        let index = registry::load(&paths);
        Ok(Ctx {
            paths,
            config,
            host,
            index,
        })
    }

    /// Refresh the registry before operations that install software.
    /// Offline is fine: the cached registry is used.
    fn sync(&mut self, quiet: bool) {
        match registry::sync(&self.paths, &self.config.registry_url, &self.index) {
            Ok(registry::SyncOutcome::Updated(i)) => {
                if !quiet {
                    println!("Registry updated ({} applications).", i.apps.len());
                }
                self.index = i;
            }
            Ok(registry::SyncOutcome::Unchanged) => {
                if !quiet {
                    println!("Registry is up to date.");
                }
            }
            Err(e) => eprintln!("note: using the cached registry ({e})"),
        }
    }

    fn app(&self, name: &str) -> Result<&registry::App> {
        resolve(&self.index, name, self.host.platform.os)
    }

    /// The id an installed app's receipt is stored under. Accepts the same
    /// names as `install` (display name, binary), and falls back to the name
    /// as typed for apps no longer in the registry.
    fn installed_id(&self, name: &str) -> String {
        installed_id(&self.index, name, self.host.platform.os)
    }
}

/// Find an application by id, display name or binary name.
fn resolve<'a>(index: &'a Index, name: &str, os: Os) -> Result<&'a registry::App> {
    if let Some(a) = index.app(name) {
        return Ok(a);
    }
    let norm = registry::normalize(name);
    if let Some(a) = index
        .apps
        .iter()
        .find(|a| registry::normalize(&a.manifest.name) == norm || a.manifest.binaries.iter().any(|b| b == name))
    {
        return Ok(a);
    }
    match search::search(index, name, Some(os)).first() {
        Some(h) => bail!("no application called `{name}`. Did you mean `{}`?", h.app.id()),
        None => bail!("no application called `{name}`"),
    }
}

fn installed_id(index: &Index, name: &str, os: Os) -> String {
    resolve(index, name, os).map_or_else(|_| name.to_string(), |a| a.id().to_string())
}

fn confirm(question: &str, yes: bool) -> bool {
    if yes {
        return true;
    }
    if !std::io::stdin().is_terminal() {
        eprintln!("{question} Refusing without confirmation; pass --yes.");
        return false;
    }
    print!("{question} [y/N] ");
    let _ = std::io::stdout().flush();
    let mut s = String::new();
    std::io::stdin().read_line(&mut s).is_ok() && matches!(s.trim().to_lowercase().as_str(), "y" | "yes")
}

fn progress(p: Progress) {
    use std::sync::atomic::{AtomicU64, Ordering};
    static LAST: AtomicU64 = AtomicU64::new(0);
    match p {
        Progress::Download { done, total } => {
            // Redraw at most every 512 KiB, and at the end.
            let last = LAST.load(Ordering::Relaxed);
            if done < last {
                LAST.store(0, Ordering::Relaxed);
            } else if done - last < 512 * 1024 && done != total {
                return;
            }
            LAST.store(done, Ordering::Relaxed);
            if total > 0 {
                eprint!(
                    "\r  downloading {:>5.1} / {:.1} MB",
                    done as f64 / 1e6,
                    total as f64 / 1e6
                );
            } else {
                eprint!("\r  downloading {:>5.1} MB", done as f64 / 1e6);
            }
        }
        Progress::Verify => eprintln!("\n  verifying checksum"),
        Progress::Extract => eprintln!("  extracting"),
        Progress::Install => eprintln!("  installing"),
        Progress::Run(cmd) => eprintln!("  running: {cmd}"),
    }
}

/// Update Rustyard itself.
fn update_self(ctx: &Ctx, yes: bool) -> Result<()> {
    let Some(release) = self_update::available(&ctx.index, VERSION) else {
        println!("Rustyard {VERSION} is the newest version.");
        return Ok(());
    };
    let new = version::display(&release.version);
    println!("Rustyard {VERSION} → {new}");
    if !confirm("Update Rustyard?", yes) {
        return Ok(());
    }
    let Some(exe) = self_update::this_program() else {
        bail!("cannot find where Rustyard is installed");
    };
    self_update::update(release, ctx.host.platform, &exe, &ctx.paths, &mut progress)?;
    println!("Rustyard updated to {new}.");
    Ok(())
}

fn install_one(ctx: &Ctx, id: &str, yes: bool, verb: &str) -> Result<bool> {
    let app = ctx.app(id)?;
    let plan = install::plan(app, &ctx.host, &ctx.config)?;
    println!("{} {}", app.manifest.name, version::display(&plan.version));
    println!("  {}", plan.summary());
    println!("  {}", plan.verification.label());
    for n in &plan.notes {
        println!("  note: {n}");
    }
    if plan.elevated {
        println!("  The system will ask for an administrator password.");
    }
    if !confirm(&format!("{verb} {}?", app.manifest.name), yes) {
        return Ok(false);
    }
    let r = install::execute(&plan, app, &ctx.host, &ctx.paths, true, &mut progress)?;
    println!(
        "{} {} {}.",
        r.name,
        version::display(&r.version),
        if verb == "Update" { "updated" } else { "installed" }
    );
    println!("  {}", r.verification.label());
    if !r.verification.is_verified() {
        println!("  {}", r.verification.explain());
    }
    if !r.executables.is_empty() {
        let names: Vec<String> = r
            .executables
            .iter()
            .filter_map(|p| p.file_stem().map(|s| s.to_string_lossy().into_owned()))
            .collect();
        println!("  Run it with: {}", names.join(", "));
        if !pathenv::bin_on_path(&ctx.paths) {
            println!(
                "  {} is not on your PATH yet; run `rustyard path --add`.",
                ctx.paths.bin.display()
            );
        }
    }
    if let Method::Assisted { .. } = r.method {
        println!("  Finish the installation in the installer window that opened.");
    }
    Ok(true)
}

pub fn run(cmd: Command) -> Result<()> {
    let mut ctx = Ctx::new()?;
    match cmd {
        Command::Gui => unreachable!(),
        Command::Search { query } => {
            let q = query.join(" ");
            let installed = receipts::load_all(&ctx.paths);
            let hits = search::search(&ctx.index, &q, Some(ctx.host.platform.os));
            if hits.is_empty() {
                println!("Nothing found for \"{q}\".");
            }
            for h in hits.iter().take(20) {
                let a = h.app;
                let mut tags = Vec::new();
                if let Some((name, rel)) = &h.replaces {
                    tags.push(format!("{} for {name}", rel.label().to_lowercase()));
                }
                if !a.supports(ctx.host.platform.os) && a.manifest.kind == rustyard_core::manifest::Kind::Application {
                    tags.push(format!("not available for {}", ctx.host.platform.os.label()));
                }
                if a.manifest.kind != rustyard_core::manifest::Kind::Application {
                    tags.push(a.manifest.kind.label().to_lowercase());
                }
                if installed.iter().any(|r| r.id == a.id()) {
                    tags.push("installed".into());
                }
                println!(
                    "{:<14} {:<55} {:>7}★  {}",
                    a.id(),
                    truncate(a.description(), 55),
                    a.meta.stars,
                    tags.join(", ")
                );
            }
        }
        Command::Info { app } => {
            let a = ctx.app(&app)?;
            println!("{} ({})", a.manifest.name, a.manifest.kind.label());
            println!("  {}", a.description());
            println!("  Repository: {}", a.manifest.repository);
            if let Some(v) = &a.meta.latest_version {
                println!("  Latest:     {}", version::display(v));
            }
            if let Some(l) = &a.meta.license {
                println!("  License:    {l}");
            }
            println!(
                "  Stars:      {}   Rust: {}% of code",
                a.meta.stars, a.meta.rust_percent
            );
            let p: Vec<_> = a.meta.platforms.iter().map(|o| o.label()).collect();
            println!("  Platforms:  {}", if p.is_empty() { "–".into() } else { p.join(", ") });
            for alt in &a.manifest.alternatives_to {
                println!(
                    "  Replaces:   {} ({}){}",
                    ctx.index.incumbent_name(alt.name()),
                    alt.relation().label().to_lowercase(),
                    alt.notes().map(|n| format!(" – {n}")).unwrap_or_default()
                );
            }
            match install::plan(a, &ctx.host, &ctx.config) {
                Ok(p) => println!("  Install:    {} ({})", p.summary(), p.verification.label()),
                Err(e) => println!("  Install:    {e}"),
            }
        }
        Command::Install { app, yes } => {
            ctx.sync(true);
            let id = ctx.app(&app)?.id().to_string();
            if let Some(r) = receipts::load(&ctx.paths, &id) {
                println!(
                    "{} {} is already installed. Use `rustyard update {id}`.",
                    r.name,
                    version::display(&r.version)
                );
                return Ok(());
            }
            install_one(&ctx, &id, yes, "Install")?;
        }
        Command::Replace { app, retire, yes } => {
            ctx.sync(true);
            let app = ctx.app(&app)?;
            let found = oxidize::scan(&ctx.index);
            let matches: Vec<_> = found
                .iter()
                .filter_map(|f| {
                    let (_, rel, note) = f.alternatives.iter().find(|(a, ..)| a.id() == app.id())?;
                    Some((f, *rel, *note))
                })
                .collect();
            let names = replace::names(matches.iter().map(|(f, rel, _)| (*rel, f.commands.as_slice())));
            if names.is_empty() {
                bail!(
                    "nothing {} replaces was found on this computer. Use `rustyard install {}`.",
                    app.manifest.name,
                    app.id()
                );
            }
            let old = names.join(", ");
            if receipts::load(&ctx.paths, app.id()).is_none() && !install_one(&ctx, app.id(), yes, "Install")? {
                return Ok(());
            }
            for (f, rel, note) in &matches {
                if f.commands.iter().any(|c| names.contains(c)) && (*rel == Relation::Partial || note.is_some()) {
                    println!(
                        "  {}: {}",
                        f.incumbent.name,
                        note.unwrap_or("it covers only part of what the old program does.")
                    );
                }
            }
            let (mode, question) = if retire {
                (
                    replace::Mode::Retire,
                    format!("Make {old} stop working in your terminals?"),
                )
            } else {
                (
                    replace::Mode::Redirect,
                    format!("Make {old} open {} in your terminals?", app.manifest.name),
                )
            };
            println!(
                "  The old program stays installed. Undo with `rustyard restore {}`.",
                app.id()
            );
            if confirm(&question, yes) {
                println!("{}", replace::apply(&ctx.paths, app, &names, mode)?);
            }
        }
        Command::Restore { app } => {
            println!("{}", replace::restore(&ctx.paths, &ctx.installed_id(&app))?);
        }
        Command::AutoUpdate { app: None, .. } => {
            if ctx.config.auto_update.is_empty() {
                println!("Auto-update is off for every application. Turn it on with `rustyard auto-update <app>`.");
            }
            for id in &ctx.config.auto_update {
                println!("{id}");
            }
        }
        Command::AutoUpdate { app: Some(a), off } => {
            let id = if a == self_update::ID {
                a
            } else {
                ctx.app(&a)?.id().to_string()
            };
            let mut config = ctx.config.clone();
            if off {
                config.auto_update.remove(&id);
            } else {
                config.auto_update.insert(id.clone());
            }
            config.save(&ctx.paths)?;
            println!(
                "Auto-update is {} for {id}.{}",
                if off { "off" } else { "on" },
                if off {
                    ""
                } else {
                    " Verified portable updates install on their own; others still ask."
                }
            );
        }
        Command::Update { auto: true, .. } => {
            ctx.sync(true);
            let installed = receipts::load_all(&ctx.paths);
            for u in install::updates(&ctx.index, &installed) {
                if !ctx.config.auto_update.contains(&u.id) {
                    continue;
                }
                let Some(app) = ctx.index.app(&u.id) else { continue };
                match install::plan(app, &ctx.host, &ctx.config) {
                    Ok(plan) if install::unattended(&plan) => {
                        match install::execute(&plan, app, &ctx.host, &ctx.paths, false, &mut |_| {}) {
                            Ok(r) => println!("{} updated to {}.", r.name, version::display(&r.version)),
                            Err(e) => eprintln!("{}: {e}", u.name),
                        }
                    }
                    Ok(_) => println!(
                        "{} {} needs your approval: run `rustyard update {}`.",
                        u.name,
                        version::display(&u.latest),
                        u.id
                    ),
                    Err(e) => eprintln!("{}: {e}", u.name),
                }
            }
            if ctx.config.auto_update.contains(self_update::ID) && self_update::available(&ctx.index, VERSION).is_some()
            {
                update_self(&ctx, true)?;
            }
        }
        Command::Update { app, all, yes, .. } => {
            ctx.sync(true);
            if app.as_deref() == Some(self_update::ID) {
                return update_self(&ctx, yes);
            }
            let own = self_update::available(&ctx.index, VERSION).map(|r| version::display(&r.version));
            let installed = receipts::load_all(&ctx.paths);
            let updates = install::updates(&ctx.index, &installed);
            let selected: Vec<_> = match (&app, all) {
                (Some(a), _) => {
                    let id = ctx.app(a)?.id().to_string();
                    updates.into_iter().filter(|u| u.id == id).collect()
                }
                (None, true) => updates,
                (None, false) => {
                    if let Some(new) = own {
                        println!("Rustyard {VERSION} → {new}. Run `rustyard update rustyard`.");
                    }
                    if updates.is_empty() && own.is_none() {
                        println!("Everything is up to date.");
                    }
                    for u in &updates {
                        println!(
                            "{:<14} {} → {}",
                            u.id,
                            version::display(&u.installed),
                            version::display(&u.latest)
                        );
                    }
                    if !updates.is_empty() {
                        println!("Run `rustyard update --all` or `rustyard update <app>`.");
                    }
                    return Ok(());
                }
            };
            if selected.is_empty() {
                println!("Nothing to update.");
            }
            for u in selected {
                if let Err(e) = install_one(&ctx, &u.id, yes, "Update") {
                    eprintln!("{}: {e}", u.name);
                }
            }
        }
        Command::Uninstall { app, yes } => {
            let id = ctx.installed_id(&app);
            let Some(r) = receipts::load(&ctx.paths, &id) else {
                bail!("`{id}` was not installed by Rustyard, so Rustyard will not remove it.");
            };
            if !confirm(&format!("Uninstall {} {}?", r.name, version::display(&r.version)), yes) {
                return Ok(());
            }
            let out = install::uninstall(&r, &ctx.paths, true)?;
            println!("{} uninstalled ({} items removed).", r.name, out.removed.len());
            for k in out.kept {
                println!("  left in place, because it is not Rustyard's: {}", k.display());
            }
            if let Some(m) = out.message {
                println!("  {m}");
            }
        }
        Command::List => {
            let installed = receipts::load_all(&ctx.paths);
            if installed.is_empty() {
                println!("Nothing installed yet. Try `rustyard search grep`.");
            }
            let updates = install::updates(&ctx.index, &installed);
            for r in installed {
                let up = updates
                    .iter()
                    .find(|u| u.id == r.id)
                    .map(|u| format!("  (update: {})", version::display(&u.latest)))
                    .unwrap_or_default();
                println!(
                    "{:<14} {:<12} {}{up}",
                    r.id,
                    version::display(&r.version),
                    r.method.label()
                );
            }
        }
        Command::Oxidize => {
            let found = oxidize::scan(&ctx.index);
            if found.is_empty() {
                println!("No software with a listed Rust alternative was found.");
            }
            let installed = receipts::load_all(&ctx.paths);
            for f in found {
                println!("{} ({})", f.incumbent.name, f.found_at.display());
                for (app, rel, notes) in f.alternatives {
                    let state = if installed.iter().any(|r| r.id == app.id()) {
                        "installed"
                    } else if app.supports(ctx.host.platform.os) {
                        "available"
                    } else {
                        "not available here"
                    };
                    println!("  → {:<12} {:<22} {state}", app.id(), rel.label());
                    if let Some(n) = notes {
                        println!("      {n}");
                    }
                }
            }
            println!(
                "\n`rustyard replace <app>` makes the old name open the new app; `rustyard install <app>` installs a copy next to it.\nThe old program is never removed."
            );
        }
        Command::Sync => ctx.sync(false),
        Command::Path { add } => {
            println!("Programs are installed to {}", ctx.paths.bin.display());
            if pathenv::bin_on_path(&ctx.paths) {
                println!("It is on your PATH.");
            } else if add {
                println!("{}", pathenv::add_bin_to_path(&ctx.paths)?);
            } else {
                println!("It is not on your PATH. Run `rustyard path --add` to add it.");
            }
        }
    }
    Ok(())
}

fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let mut t: String = s.chars().take(n - 1).collect();
        t.push('…');
        t
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyard_core::registry::BUNDLED;

    #[test]
    fn installed_id_accepts_what_install_accepts() {
        let index = Index::parse(BUNDLED.as_bytes()).unwrap();
        // `rustyard install rg` installs ripgrep, so `uninstall rg` must find it.
        assert_eq!(installed_id(&index, "rg", Os::Linux), "ripgrep");
        assert_eq!(installed_id(&index, "ripgrep", Os::Linux), "ripgrep");
        // Apps that left the registry keep the name as typed.
        assert_eq!(
            installed_id(&index, "gone-from-registry", Os::Linux),
            "gone-from-registry"
        );
    }
}
