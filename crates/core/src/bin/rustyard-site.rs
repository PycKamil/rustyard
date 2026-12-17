//! Writes the website (rustyard.store) from the registry index: a searchable
//! front page, a page per application and a page per program it can replace.
//! The text on them is put together from the registry's facts, so people who
//! search for "Chrome alternative in Rust" get a true answer that stays current.
//! Plain files, so any static host can serve them.
//!
//!   rustyard-site <index.json> <out-dir>

use rustyard_core::assets::{self, Filter, Format, Resolution};
use rustyard_core::manifest::{Kind, Relation, Source};
use rustyard_core::platform::{Arch, Os, Platform};
use rustyard_core::registry::{App, Incumbent, Index, normalize};
use rustyard_core::version;
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::fmt::Write;
use std::path::Path;
use std::process::ExitCode;

const SITE: &str = "https://rustyard.store";
const REPO: &str = "https://github.com/rustyardorg/rustyard";
const SAFETY: &str = "Rustyard checks where software comes from, not what it does. Being open source or written in Rust does not make software safe.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [index, out] = args.as_slice() else {
        eprintln!("usage: rustyard-site <index.json> <out-dir>");
        return ExitCode::FAILURE;
    };
    match build(Path::new(index), Path::new(out)) {
        Ok(n) => {
            println!("wrote {n} pages to {out}");
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn build(index: &Path, out: &Path) -> rustyard_core::Result<usize> {
    let index = Index::parse(&std::fs::read(index)?)?;
    let pages = pages(&index);
    for (path, html) in &pages {
        let dir = out.join(path);
        std::fs::create_dir_all(&dir)?;
        std::fs::write(dir.join("index.html"), html)?;
    }
    let mut map = String::from(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<urlset xmlns=\"http://www.sitemaps.org/schemas/sitemap/0.9\">\n",
    );
    for (path, _) in &pages {
        let _ = writeln!(map, "<url><loc>{SITE}/{path}</loc></url>");
    }
    map.push_str("</urlset>\n");
    let summary = llms(&index);
    let files: [(&str, &[u8]); 9] = [
        ("llms.txt", summary.as_bytes()),
        ("sitemap.xml", map.as_bytes()),
        (
            "robots.txt",
            b"User-agent: *\nAllow: /\nSitemap: https://rustyard.store/sitemap.xml\n",
        ),
        ("404.html", NOT_FOUND.as_bytes()),
        ("style.css", include_bytes!("../../../../site/style.css")),
        ("site.js", include_bytes!("../../../../site/site.js")),
        ("logo.png", include_bytes!("../../../rustyard/assets/logo-256.png")),
        ("favicon.png", include_bytes!("../../../rustyard/assets/logo-64.png")),
        // The "R" of the headline, as the official vector so it stays sharp
        // at any size; the stylesheet fills it with orange.
        (
            "rust-logo.svg",
            include_bytes!("../../../rustyard/assets/rust-logo.svg"),
        ),
    ];
    for (name, bytes) in files {
        std::fs::write(out.join(name), bytes)?;
    }
    Ok(pages.len())
}

const NOT_FOUND: &str = "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>Not found · Rustyard</title>\
<link rel=\"stylesheet\" href=\"/style.css\"><main><h1>Nothing here.</h1><p><a href=\"/\">Search all applications</a></p></main></html>\n";

/// Text for HTML, including attribute values. Descriptions come from other
/// people's repositories.
fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

fn stars(n: u64) -> String {
    if n >= 1000 {
        format!("{:.1}k", n as f64 / 1000.0)
    } else {
        n.to_string()
    }
}

/// Facts for search engines (schema.org). `<` is escaped so that no text can
/// end the script element.
fn json_ld(graph: Vec<Value>) -> String {
    let data = json!({ "@context": "https://schema.org", "@graph": graph });
    format!(
        "<script type=\"application/ld+json\">{}</script>\n",
        data.to_string().replace('<', "\\u003c")
    )
}

fn breadcrumbs(steps: &[(&str, &str)]) -> Value {
    let items: Vec<Value> = steps
        .iter()
        .enumerate()
        .map(|(i, (name, path))| {
            json!({ "@type": "ListItem", "position": i + 1, "name": name, "item": format!("{SITE}/{path}") })
        })
        .collect();
    json!({ "@type": "BreadcrumbList", "itemListElement": items })
}

/// "a", "a and b", "a, b and c".
fn listed<S: AsRef<str>>(words: &[S]) -> String {
    match words {
        [] => String::new(),
        [one] => one.as_ref().to_string(),
        [first @ .., last] => {
            let first: Vec<&str> = first.iter().map(AsRef::as_ref).collect();
            format!("{} and {}", first.join(", "), last.as_ref())
        }
    }
}

/// `2026-04-06T19:24:18Z` as "April 2026".
fn month(date: &str) -> Option<String> {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    let (year, rest) = date.split_once('-')?;
    let n: usize = rest.get(..2)?.parse().ok()?;
    Some(format!("{} {year}", MONTHS.get(n.checked_sub(1)?)?))
}

fn systems(app: &App) -> Vec<&'static str> {
    Os::ALL
        .iter()
        .filter(|o| app.supports(**o))
        .map(|o| if *o == Os::Macos { "Mac" } else { o.label() })
        .collect()
}

/// The license, when GitHub recognises it.
fn license(app: &App) -> Option<&str> {
    app.meta
        .license
        .as_deref()
        .filter(|l| !l.is_empty() && !["NOASSERTION", "Other"].contains(l))
}

/// The project's own words, as one sentence without emoji.
fn plain(text: &str) -> String {
    let kept: String = text
        .chars()
        .filter(|c| c.is_ascii() || c.is_alphanumeric() || "–—’‘“”…".contains(*c))
        .collect();
    let kept = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    let end = if kept.is_empty() || kept.ends_with(['.', '!', '?', '…']) {
        ""
    } else {
        "."
    };
    format!("{kept}{end}")
}

fn kind_name(app: &App) -> &'static str {
    match (app.manifest.kind, app.manifest.gui) {
        (Kind::Application, true) => "app",
        (Kind::Application, false) => "terminal program",
        (Kind::Library, _) => "programming library",
        (Kind::Framework, _) => "programming framework",
    }
}

/// Questions people type into a search engine, answered from the registry.
/// Answers are plain text.
fn questions(index: &Index, app: &App) -> Vec<(String, String)> {
    let m = &app.manifest;
    let name = &m.name;
    let mut qa = Vec::new();
    let systems = systems(app);
    let mut what = format!("{name} is ");
    let kind = kind_name(app);
    let open = if license(app).is_some() { "open source " } else { "" };
    let article = if open.is_empty() && !kind.starts_with('a') {
        "a"
    } else {
        "an"
    };
    let _ = write!(what, "{article} {open}{kind} written in Rust");
    if m.kind == Kind::Application && !systems.is_empty() {
        let _ = write!(what, " for {}", listed(&systems));
    }
    let _ = write!(
        what,
        ". In short: {} {}% of its code is Rust, and it has {} stars on GitHub.",
        plain(app.description()),
        app.meta.rust_percent,
        stars(app.meta.stars)
    );
    qa.push((format!("What is {name}?"), what));
    for alt in &m.alternatives_to {
        let old = index.incumbent_name(alt.name());
        let mut answer = match alt.relation() {
            Relation::Direct => format!("Yes. {name} does the same job as {old} and works in a similar way."),
            Relation::Partial => format!("Partly. {name} covers some of what {old} does, but not everything."),
        };
        if let Some(n) = alt.notes() {
            let _ = write!(answer, " {}", plain(n));
        }
        qa.push((format!("Can {name} replace {old}?"), answer));
    }
    if let Some(l) = license(app) {
        qa.push((
            format!("Is {name} open source?"),
            format!(
                "Yes. The code is public at {} under the {l} license.",
                m.repository.trim_start_matches("https://")
            ),
        ));
    }
    if m.kind == Kind::Application && !systems.is_empty() {
        let missing: Vec<&str> = ["Windows", "Mac", "Linux"]
            .into_iter()
            .filter(|s| !systems.contains(s))
            .collect();
        let mut answer = format!("{name} works on {}.", listed(&systems));
        if !missing.is_empty() {
            let _ = write!(answer, " We found no version for {}.", listed(&missing));
        }
        qa.push((format!("Does {name} work on Windows, Mac and Linux?"), answer));
        let mut answer = format!(
            "Download it with the button on this page. Or get Rustyard, search for {name} and click Install; Rustyard then tells you when there is a new version."
        );
        if let Some(v) = &app.meta.latest_version {
            let _ = write!(answer, " The latest version is {}", version::display(v));
            if let Some(when) = app.meta.released_at.as_deref().and_then(month) {
                let _ = write!(answer, ", from {when}");
            }
            answer.push('.');
        }
        qa.push((format!("How do I install {name}?"), answer));
    }
    qa
}

/// A short list of everything here, for tools that read text instead of pages.
fn llms(index: &Index) -> String {
    let mut out = format!(
        "# Rustyard\n\n> A free, open source app store for programs written in Rust. It lists {} of them, says which well-known programs each can replace, and installs and updates them on Windows, Mac and Linux. {SAFETY}\n\n## Applications\n\n",
        index.apps.len()
    );
    for app in &index.apps {
        let old: Vec<String> = app
            .manifest
            .alternatives_to
            .iter()
            .map(|a| {
                let part = if a.relation() == Relation::Partial {
                    " (partly)"
                } else {
                    ""
                };
                format!("{}{part}", index.incumbent_name(a.name()))
            })
            .collect();
        let old = if old.is_empty() {
            String::new()
        } else {
            format!(" Replaces {}.", listed(&old))
        };
        let _ = writeln!(
            out,
            "- [{}]({SITE}/apps/{}/): {}{old}",
            app.manifest.name,
            app.id(),
            plain(app.description())
        );
    }
    out
}

fn layout(title: &str, description: &str, path: &str, body: &str) -> String {
    let (title, description) = (esc(title), esc(description));
    format!(
        r##"<!doctype html>
<html lang="en">
<head>
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<meta http-equiv="Content-Security-Policy" content="default-src 'none'; style-src 'self'; script-src 'self'; img-src 'self' https:; base-uri 'none'; form-action 'self'">
<meta name="referrer" content="no-referrer">
<title>{title}</title>
<meta name="description" content="{description}">
<link rel="canonical" href="{SITE}/{path}">
<meta property="og:title" content="{title}">
<meta property="og:description" content="{description}">
<meta property="og:type" content="website">
<meta property="og:url" content="{SITE}/{path}">
<meta property="og:image" content="{SITE}/logo.png">
<link rel="icon" href="/favicon.png">
<link rel="stylesheet" href="/style.css">
<script src="/site.js" defer></script>
</head>
<body>
<header>
<a class="brand" href="/"><img src="/favicon.png" width="34" height="34" alt=""><span>rustyard</span></a>
<nav><a href="/#apps">Apps</a><a href="/alternatives/">Replace</a><a href="{REPO}">GitHub</a><a class="button" href="/get/">Get Rustyard</a></nav>
</header>
<main>
{body}</main>
<footer>
<p>{SAFETY}</p>
<p>No accounts, cookies or tracking. <a href="{REPO}/blob/main/CONTRIBUTING.md">Add an application</a></p>
<p class="credit">Rust logo © Rust Foundation, <a href="https://creativecommons.org/licenses/by/4.0/">CC-BY 4.0</a>, from <a href="https://github.com/rust-lang/rust-artwork">rust-lang/rust-artwork</a>, recoloured. Rustyard is not affiliated with or endorsed by the Rust Foundation.</p>
</footer>
</body>
</html>
"##
    )
}

fn tile(app: &App) -> String {
    match app.meta.icon.as_deref().filter(|u| u.starts_with("https://")) {
        Some(url) => format!(
            r#"<img class="tile" src="{}" width="44" height="44" alt="" loading="lazy">"#,
            esc(url)
        ),
        None => {
            let letter: String = app
                .manifest
                .name
                .chars()
                .find(|c| c.is_alphanumeric())
                .map(|c| c.to_uppercase().collect())
                .unwrap_or_default();
            format!(r#"<span class="tile" aria-hidden="true">{}</span>"#, esc(&letter))
        }
    }
}

/// What an application replaces, by display name.
fn replaces(index: &Index, app: &App) -> Vec<String> {
    app.manifest
        .alternatives_to
        .iter()
        .map(|a| index.incumbent_name(a.name()).to_string())
        .collect()
}

fn card(index: &Index, app: &App) -> String {
    let old = replaces(index, app);
    // Everything someone might type: the name, and what it replaces.
    let mut words: BTreeSet<String> = BTreeSet::from([normalize(&app.manifest.name), normalize(app.id())]);
    let mut olds: BTreeSet<String> = BTreeSet::new();
    for alt in &app.manifest.alternatives_to {
        olds.insert(normalize(alt.name()));
        if let Some(i) = index.incumbent(alt.name()) {
            olds.insert(normalize(&i.name));
            olds.extend(i.aliases.iter().map(|a| normalize(a)));
        }
    }
    words.extend(app.manifest.binaries.iter().map(|b| normalize(b)));
    let join = |s: BTreeSet<String>| s.into_iter().collect::<Vec<_>>().join(" ");
    format!(
        r#"<a class="card" href="/apps/{id}/" data-names="{names}" data-old="{olds}" data-category="{category}">{tile}<span class="what">{old}<strong>{name}</strong><span class="about">{about}</span></span><span class="stars" title="GitHub stars"><span aria-hidden="true">★</span> {stars}<span class="sr"> GitHub stars</span></span></a>
"#,
        id = esc(app.id()),
        names = esc(&join(words)),
        olds = esc(&join(olds)),
        category = esc(app.manifest.category.as_deref().unwrap_or("")),
        tile = tile(app),
        old = if old.is_empty() {
            String::new()
        } else {
            format!("<s>{}</s>", esc(&old.join(", ")))
        },
        name = esc(&app.manifest.name),
        about = esc(app.description()),
        stars = stars(app.meta.stars),
    )
}

fn home(index: &Index) -> String {
    let mut apps: Vec<&App> = index.apps.iter().collect();
    apps.sort_by_key(|a| std::cmp::Reverse(a.meta.stars));
    let categories: BTreeSet<&str> = apps.iter().filter_map(|a| a.manifest.category.as_deref()).collect();
    let mut body = format!(
        r#"<section class="hero">
<h1>There’s a <span class="rust"><span class="r" aria-hidden="true"></span><span class="sr">R</span>ust</span> alternative for that.</h1>
<form role="search" action="/" method="get">
<label for="q">What do you want to replace?</label>
<input id="q" name="q" type="search" placeholder="VS Code, grep, tmux, Elasticsearch…" autocomplete="off" autofocus>
</form>
</section>
<section id="apps">
<div class="bar"><h2 id="count" aria-live="polite">{n} applications</h2><div class="chips"><button type="button" data-category="" aria-pressed="true">All</button>"#,
        n = apps.len()
    );
    for c in categories {
        let _ = write!(
            body,
            r#"<button type="button" data-category="{0}" aria-pressed="false">{0}</button>"#,
            esc(c)
        );
    }
    body.push_str("</div></div>\n<div class=\"grid\" id=\"grid\">\n");
    for a in apps {
        body.push_str(&card(index, a));
    }
    let _ = write!(
        body,
        r#"</div>
<p id="none" hidden>Nothing found. Try what the software does or <a href="{REPO}/issues/new">suggest an application</a>.</p>
</section>
"#
    );
    layout(
        "Rustyard: there’s a Rust alternative for that",
        "Search for a program you use and find the alternative written in Rust. Free, open source, no accounts.",
        "",
        &body,
    )
}

/// How closely an alternative matches, as in the app: a filled dot for
/// direct, a ring for partial, the name, and what it means.
fn relation_badge(r: Relation) -> String {
    let (class, meaning) = match r {
        Relation::Direct => ("direct", "same job, same way of working."),
        Relation::Partial => ("partial", "overlaps, but works differently."),
    };
    format!(
        r#"<span class="rel {class}"><span class="mark" aria-hidden="true"></span><strong>{}</strong>: {meaning}</span>"#,
        esc(r.label())
    )
}

/// The file to hand someone on `platform`: something that opens with a
/// double click if the project publishes it, else what Rustyard would pick.
fn download(app: &App, platform: Platform) -> Option<String> {
    let files = &app.meta.assets;
    let pick = |filter: Filter<'_>| match assets::resolve(files, platform, filter) {
        Resolution::Selected { asset, .. } => Some(asset.url.clone()),
        _ => None,
    };
    if let Some(o) = app.manifest.install.get(&platform.os) {
        return match o.source().ok()? {
            Source::Release(format) => pick(Filter {
                pattern: o.asset_pattern.as_deref(),
                arches: &o.arches,
                format,
                ..Filter::default()
            }),
            Source::Url(_) => o.url.clone(),
            Source::Package(_) => None,
        };
    }
    let easy: &[Format] = match platform.os {
        Os::Windows => &[Format::Installer, Format::Msi],
        Os::Macos => &[Format::Dmg, Format::Pkg],
        Os::Linux => &[Format::AppImage],
    };
    easy.iter()
        .find_map(|f| {
            pick(Filter {
                format: Some(*f),
                ..Filter::default()
            })
        })
        .or_else(|| pick(Filter::default()))
}

/// What the other computers of a system are called, for the small links.
fn system_name(p: Platform) -> &'static str {
    match (p.os, p.arch) {
        (Os::Windows, Arch::Aarch64) => "Windows on ARM",
        (Os::Windows, _) => "Windows",
        (Os::Macos, Arch::Aarch64) => "Mac",
        (Os::Macos, _) => "older Mac (Intel)",
        (Os::Linux, Arch::Aarch64) => "Linux on ARM",
        (Os::Linux, _) => "Linux",
    }
}

/// Download buttons. site.js keeps the visitor's own as the one big button
/// and makes the rest small links; without it they are all buttons.
fn download_buttons(found: &[(Platform, String)]) -> String {
    let mut out = String::from("<div class=\"downloads\">\n");
    for (p, url) in found {
        let _ = writeln!(
            out,
            r#"<a class="button" data-os="{}" data-arch="{}" href="{}">Download for {}</a>"#,
            p.os.key(),
            if p.arch == Arch::Aarch64 { "arm" } else { "x86" },
            esc(url),
            system_name(*p)
        );
    }
    out.push_str("</div>\n");
    out
}

fn buttons(app: &App) -> String {
    let m = &app.manifest;
    let home = app
        .meta
        .homepage
        .as_deref()
        .filter(|h| h.starts_with("https://"))
        .unwrap_or(&m.repository);
    let visit = format!(r#"<a class="button" href="{}">Go to website</a>"#, esc(home));
    if m.kind != Kind::Application {
        return format!(
            "<div class=\"downloads\">{visit}</div>\n<p class=\"hint\">This is for programmers building their own apps.</p>\n"
        );
    }
    let found: Vec<(Platform, String)> = Platform::TARGETS
        .into_iter()
        .filter_map(|p| Some((p, download(app, p).filter(|u| u.starts_with("https://"))?)))
        .collect();
    if found.is_empty() {
        return format!("<div class=\"downloads\">{visit}</div>\n");
    }
    let mut out = download_buttons(&found);
    let _ = writeln!(
        out,
        r#"<p class="hint" id="unavailable" hidden>{} has no download for your computer.</p>"#,
        esc(&m.name)
    );
    if !m.gui {
        out.push_str("<p class=\"hint\">This one has no window. You use it by typing in a terminal.</p>\n");
    }
    out
}

fn app_page(index: &Index, app: &App) -> String {
    let m = &app.manifest;
    let name = esc(&m.name);
    let mut body = format!(
        r#"<p class="back"><a href="/">All applications</a></p>
<div class="title">{}<div><h1>{name}</h1><p>{}</p></div></div>
"#,
        tile(app),
        esc(app.description())
    );
    body.push_str(&buttons(app));
    body.push_str("<dl>");
    let mut fact = |k: &str, v: String| {
        let _ = write!(body, "<div><dt>{k}</dt><dd>{v}</dd></div>");
    };
    let link = |u: &str| {
        format!(
            r#"<a href="{0}" rel="noopener">{1}</a>"#,
            esc(u),
            esc(u.trim_start_matches("https://"))
        )
    };
    fact("Source code", link(&m.repository));
    if let Some(h) = app.meta.homepage.as_deref().filter(|h| h.starts_with("https://")) {
        fact("Website", link(h));
    }
    if let Some(v) = &app.meta.latest_version {
        fact("Latest version", esc(version::display(v)));
    }
    if let Some(l) = &app.meta.license {
        fact("License", esc(l));
    }
    fact("GitHub stars", stars(app.meta.stars));
    fact("Rust", format!("{}% of the code", app.meta.rust_percent));
    if m.kind == Kind::Application {
        let systems: Vec<&str> = Os::ALL
            .iter()
            .filter(|o| app.supports(**o))
            .map(|o| o.label())
            .collect();
        fact("Works on", systems.join(", "));
    }
    body.push_str("</dl>\n");
    if app.meta.archived {
        body.push_str("<p class=\"warn\">This project is archived: its makers no longer work on it.</p>\n");
    }
    if !m.alternatives_to.is_empty() {
        body.push_str("<h2>Replaces</h2>\n<ul class=\"replaces\">\n");
        for alt in &m.alternatives_to {
            let shown = esc(index.incumbent_name(alt.name()));
            let shown = match index.incumbent(alt.name()) {
                Some(i) => format!(r#"<a href="/alternatives/{}/">{shown}</a>"#, esc(&i.id)),
                None => shown,
            };
            let note = alt.notes().map(|n| format!("<p>{}</p>", esc(n))).unwrap_or_default();
            let _ = writeln!(
                body,
                "<li><strong>{shown}</strong> {}{note}</li>",
                relation_badge(alt.relation())
            );
        }
        body.push_str("</ul>\n");
    }
    let qa = questions(index, app);
    body.push_str("<section class=\"qa\">\n");
    for (q, a) in &qa {
        let _ = writeln!(body, "<h2>{}</h2>\n<p>{}</p>", esc(q), esc(a));
    }
    body.push_str("</section>\n");

    // Other answers to the same need, so nobody ends up on a dead end.
    let mut seen = BTreeSet::from([app.id()]);
    let mut similar = String::new();
    for alt in &m.alternatives_to {
        let Some(inc) = index.incumbent(alt.name()) else {
            continue;
        };
        for (other, ..) in index.alternatives_for(inc) {
            if seen.insert(other.id()) {
                similar.push_str(&card(index, other));
            }
        }
    }
    if !similar.is_empty() {
        let _ = write!(body, "<h2>Similar apps</h2>\n<div class=\"list\">\n{similar}</div>\n");
    }

    let path = format!("apps/{}/", app.id());
    let mut facts = json!({
        "@type": if m.kind == Kind::Application { "SoftwareApplication" } else { "SoftwareSourceCode" },
        "name": m.name,
        "description": plain(app.description()),
        "url": format!("{SITE}/{path}"),
        "sameAs": [m.repository],
    });
    if m.kind == Kind::Application {
        facts["operatingSystem"] = json!(systems(app).join(", "));
        facts["applicationCategory"] = json!(m.category);
        if let Some(v) = &app.meta.latest_version {
            facts["softwareVersion"] = json!(version::display(v));
        }
    } else {
        facts["programmingLanguage"] = json!("Rust");
        facts["codeRepository"] = json!(m.repository);
    }
    if let Some(l) = license(app) {
        facts["license"] = json!(l);
    }
    let faq: Vec<Value> = qa
        .iter()
        .map(|(q, a)| json!({ "@type": "Question", "name": q, "acceptedAnswer": { "@type": "Answer", "text": a } }))
        .collect();
    body.push_str(&json_ld(vec![
        facts,
        json!({ "@type": "FAQPage", "mainEntity": faq }),
        breadcrumbs(&[("Rustyard", ""), (&m.name, &path)]),
    ]));

    // The closest match names the page: "Zed: VS Code alternative written in Rust".
    let best = m
        .alternatives_to
        .iter()
        .find(|a| a.relation() == Relation::Direct)
        .or(m.alternatives_to.first())
        .map(|a| index.incumbent_name(a.name()));
    let title = match best {
        Some(old) => format!("{}: {old} alternative written in Rust", m.name),
        None => format!("{}: written in Rust · Rustyard", m.name),
    };
    let on = systems(app);
    let mut about = plain(app.description());
    if m.kind == Kind::Application && !on.is_empty() {
        let _ = write!(about, " Download {} for {}.", m.name, listed(&on));
    }
    layout(&title, &about, &path, &body)
}

fn alternatives_page(index: &Index, inc: &Incumbent, found: &[(&App, Relation, Option<&str>)]) -> String {
    let old = &inc.name;
    let name = esc(old);
    let names: Vec<&str> = found.iter().map(|(a, ..)| a.manifest.name.as_str()).collect();
    let direct: Vec<&str> = found
        .iter()
        .filter(|(_, r, _)| *r == Relation::Direct)
        .map(|(a, ..)| a.manifest.name.as_str())
        .collect();
    // Answer first: people and search engines read the top.
    let mut intro = match direct.as_slice() {
        [] if names.len() == 1 => format!(
            "{} is an alternative to {old} written in Rust, but it does not do everything {old} does.",
            names[0]
        ),
        [] => format!(
            "{} are alternatives to {old} written in Rust. None of them does everything {old} does.",
            listed(&names)
        ),
        [one] => format!("{one} is an alternative to {old} written in Rust. It does the same job in a similar way."),
        many => format!(
            "{} are alternatives to {old} written in Rust. They do the same job in a similar way.",
            listed(many)
        ),
    };
    if !direct.is_empty() && direct.len() < names.len() {
        let partly: Vec<&str> = names.iter().copied().filter(|n| !direct.contains(n)).collect();
        let _ = write!(
            intro,
            " {} {} part of it.",
            listed(&partly),
            if partly.len() == 1 { "covers" } else { "cover" }
        );
    }
    if let Some((top, ..)) = found
        .iter()
        .max_by_key(|(a, ..)| a.meta.stars)
        .filter(|_| found.len() > 1)
    {
        let _ = write!(
            intro,
            " The most popular is {}, with {} stars on GitHub.",
            top.manifest.name,
            stars(top.meta.stars)
        );
    }
    let mut body = format!(
        "<p class=\"back\"><a href=\"/alternatives/\">All programs you can replace</a></p>\n<h1>{name} alternatives written in Rust</h1>\n<p class=\"intro\">{}</p>\n<div class=\"list\">\n",
        esc(&intro)
    );
    for (app, relation, note) in found {
        body.push_str(&card(index, app));
        let on = systems(app);
        let mut line = note.map(|n| format!(" {}", plain(n))).unwrap_or_default();
        if app.manifest.kind == Kind::Application && !on.is_empty() {
            let _ = write!(line, " For {}.", listed(&on));
        }
        if app.manifest.kind == Kind::Application && !app.manifest.gui {
            line.push_str(" Used in a terminal.");
        }
        let _ = writeln!(
            body,
            "<p class=\"note\">{}{}</p>",
            relation_badge(*relation),
            esc(&line)
        );
    }
    body.push_str("</div>\n");
    if !inc.aliases.is_empty() {
        let _ = writeln!(
            body,
            "<p class=\"hint\">Also worth a look if you searched for: {}.</p>",
            esc(&inc.aliases.join(", "))
        );
    }
    let path = format!("alternatives/{}/", inc.id);
    let items: Vec<Value> = found
        .iter()
        .enumerate()
        .map(|(i, (a, ..))| {
            json!({ "@type": "ListItem", "position": i + 1, "name": a.manifest.name, "url": format!("{SITE}/apps/{}/", a.id()) })
        })
        .collect();
    body.push_str(&json_ld(vec![
        json!({ "@type": "ItemList", "name": format!("{old} alternatives written in Rust"), "itemListElement": items }),
        breadcrumbs(&[("Rustyard", ""), ("Alternatives", "alternatives/"), (old, &path)]),
    ]));
    let title = if found.len() == 1 {
        format!("{old} alternative written in Rust: {}", names[0])
    } else {
        format!("{} {old} alternatives written in Rust", found.len())
    };
    layout(&title, &intro, &path, &body)
}

/// Every program with a Rust alternative, so each of those pages is one
/// click from anywhere.
fn alternatives_index(index: &Index) -> String {
    let mut rows: Vec<(&Incumbent, Vec<&str>)> = index
        .incumbents
        .iter()
        .map(|i| {
            let found = index.alternatives_for(i);
            (i, found.iter().map(|(a, ..)| a.manifest.name.as_str()).collect())
        })
        .filter(|(_, names): &(_, Vec<&str>)| !names.is_empty())
        .collect();
    rows.sort_by_key(|(i, _)| i.name.to_lowercase());
    let mut body = format!(
        "<p class=\"back\"><a href=\"/\">All applications</a></p>\n<h1>Programs with a Rust alternative</h1>\n<p class=\"intro\">Find the program you use today. We list alternatives written in Rust for {} of them.</p>\n<ul class=\"replaces\">\n",
        rows.len()
    );
    for (inc, names) in &rows {
        let _ = writeln!(
            body,
            "<li><a href=\"/alternatives/{}/\">{}</a>: {}</li>",
            esc(&inc.id),
            esc(&inc.name),
            esc(&names.join(", "))
        );
    }
    body.push_str("</ul>\n");
    layout(
        "Programs with an alternative written in Rust",
        "A list of well-known programs and the alternatives to them written in Rust, for Windows, Mac and Linux.",
        "alternatives/",
        &body,
    )
}

fn get_page(index: &Index) -> String {
    let releases = format!("{REPO}/releases/latest");
    let assets = index.rustyard.as_ref().map(|r| r.assets.as_slice()).unwrap_or_default();
    let found: Vec<(Platform, String)> = Platform::TARGETS
        .into_iter()
        // One Mac app fits both kinds.
        .filter(|p| p.os != Os::Macos || p.arch == Arch::Aarch64)
        .map(|p| {
            let part = match (p.os, p.arch) {
                (Os::Macos, _) => "macos-universal",
                (Os::Windows, Arch::Aarch64) => "aarch64-pc-windows",
                (Os::Windows, _) => "x86_64-pc-windows",
                (Os::Linux, Arch::Aarch64) => "aarch64-unknown-linux",
                (Os::Linux, _) => "x86_64-unknown-linux",
            };
            let url = assets
                .iter()
                .find(|a| a.name.contains(part) && !a.name.ends_with(".sha256") && a.url.starts_with(REPO))
                .map_or(releases.clone(), |a| a.url.clone());
            (p, url)
        })
        .collect();
    let body = format!(
        r#"<h1>Get Rustyard</h1>
<p>Finds, installs and updates all of these apps for you. Free.</p>
{}<ul class="steps">
<li data-os="windows"><strong>Windows:</strong> open the downloaded file, then open <b>rustyard</b> inside it. If Windows warns you, that is because we haven’t paid for a certificate yet.</li>
<li data-os="macos"><strong>Mac:</strong> open the downloaded file, then open <b>Rustyard</b>. If it is blocked, go to System Settings, Privacy &amp; Security and choose Open Anyway.</li>
<li data-os="linux"><strong>Linux:</strong> unpack the downloaded file and open <b>rustyard</b> inside it.</li>
</ul>
<p class="hint"><a href="{}">All files and checksums</a></p>
"#,
        download_buttons(&found),
        esc(&releases),
    );
    layout(
        "Get Rustyard for Windows, Mac and Linux",
        "Download Rustyard, the free and open source app store for programs written in Rust.",
        "get/",
        &body,
    )
}

/// Every page as (path, HTML). Paths end in `/` and are empty for the front page.
fn pages(index: &Index) -> Vec<(String, String)> {
    let mut out = vec![
        (String::new(), home(index)),
        ("get/".into(), get_page(index)),
        ("alternatives/".into(), alternatives_index(index)),
    ];
    for app in &index.apps {
        out.push((format!("apps/{}/", app.id()), app_page(index, app)));
    }
    for inc in &index.incumbents {
        let found = index.alternatives_for(inc);
        if !found.is_empty() {
            out.push((
                format!("alternatives/{}/", inc.id),
                alternatives_page(index, inc, &found),
            ));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustyard_core::registry::BUNDLED;

    #[test]
    fn every_internal_link_has_a_page() {
        let index = Index::parse(BUNDLED.as_bytes()).unwrap();
        let pages = pages(&index);
        let paths: BTreeSet<&str> = pages.iter().map(|(p, _)| p.as_str()).collect();
        assert_eq!(paths.len(), pages.len(), "two pages share a path");
        for (path, html) in &pages {
            for link in html.split("href=\"/").skip(1) {
                let link = link.split('"').next().unwrap().split('#').next().unwrap();
                let known = paths.contains(link) || ["style.css", "favicon.png"].contains(&link);
                assert!(known, "{path} links to /{link}");
            }
        }
    }

    #[test]
    fn apps_have_a_download_and_no_commands() {
        let index = Index::parse(BUNDLED.as_bytes()).unwrap();
        let app = index.app("rustdesk").unwrap();
        for p in Platform::TARGETS {
            assert!(download(app, p).is_some(), "RustDesk for {p}");
        }
        for (path, html) in pages(&index) {
            assert!(
                !html.contains("rustyard install") && !html.contains("brew install"),
                "{path}"
            );
            assert!(
                !path.starts_with("apps/") || html.contains("class=\"downloads\""),
                "{path}"
            );
        }
    }

    #[test]
    fn pages_answer_what_people_search_for() {
        let mut index = Index::parse(BUNDLED.as_bytes()).unwrap();
        let app = index.apps.iter_mut().find(|a| a.id() == "rustdesk").unwrap();
        app.manifest.description = Some("🖥 Remote </script> desktop".into());
        let pages = pages(&index);
        let page = |p: &str| &pages.iter().find(|(path, _)| path == p).unwrap().1;
        let rustdesk = page("apps/rustdesk/");
        assert!(rustdesk.contains("alternative written in Rust</title>"));
        assert!(rustdesk.contains("<h2>Can RustDesk replace TeamViewer?</h2>"));
        assert!(page("alternatives/teamviewer/").contains("<h1>TeamViewer alternatives written in Rust</h1>"));

        let mut titles = BTreeSet::new();
        for (path, html) in &pages {
            let title = html.split("<title>").nth(1).unwrap().split("</title>").next().unwrap();
            assert!(titles.insert(title), "{path} shares its title: {title}");
            if let Some(data) = html.split("application/ld+json\">").nth(1) {
                let data = data.split("</script>").next().unwrap();
                serde_json::from_str::<Value>(data).unwrap_or_else(|e| panic!("{path}: {e}"));
            }
        }
    }

    #[test]
    fn words() {
        assert_eq!(listed(&["a", "b", "c"]), "a, b and c");
        assert_eq!(listed(&["a"]), "a");
        assert_eq!(month("2026-04-06T19:24:18Z").as_deref(), Some("April 2026"));
        assert_eq!(month("soon"), None);
        assert_eq!(plain("✨ Fast  thing 🦀"), "Fast thing.");
    }

    #[test]
    fn text_from_repositories_cannot_become_markup() {
        let mut index = Index::parse(BUNDLED.as_bytes()).unwrap();
        index.apps[0].manifest.description = Some("<script>alert(1)</script> \"x' & y".into());
        index.apps[0].meta.homepage = Some("javascript:alert(1)".into());
        for (path, html) in pages(&index) {
            assert!(
                !html.contains("<script>alert") && !html.contains("javascript:"),
                "{path}"
            );
        }
        assert_eq!(esc("<a b=\"c'&\">"), "&lt;a b=&quot;c&#39;&amp;&quot;&gt;");
    }
}
