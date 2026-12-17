// Search and category filter on the front page, and the one Download button.
// Nothing typed here leaves the browser.
"use strict";

const normalize = (s) => s.toLowerCase().replace(/[^\p{L}\p{N}]/gu, "");
const input = document.getElementById("q");

if (input) {
  const grid = document.getElementById("grid");
  const count = document.getElementById("count");
  const none = document.getElementById("none");
  const chips = [...document.querySelectorAll(".chips button")];
  const cards = [...grid.children].map((el, i) => ({
    el,
    i,
    names: el.dataset.names.split(" "),
    old: el.dataset.old.split(" "),
    category: el.dataset.category,
    about: el.querySelector(".about").textContent.toLowerCase(),
  }));
  let category = "";

  // Lower is better; -1 does not match.
  const rank = (c, q, words) => {
    if (!q) return 0;
    if (c.old.includes(q) || c.names.includes(q)) return 1;
    if (c.old.some((w) => w.startsWith(q)) || c.names.some((w) => w.startsWith(q))) return 2;
    if (q.length > 2 && (c.old.some((w) => w.includes(q)) || c.names.some((w) => w.includes(q)))) return 3;
    return words.every((w) => c.about.includes(w)) && q.length > 2 ? 4 : -1;
  };

  const show = () => {
    const q = normalize(input.value);
    const words = input.value.toLowerCase().split(/\s+/).filter(Boolean);
    const hits = cards
      .filter((c) => !category || c.category === category)
      .map((c) => ({ c, r: rank(c, q, words) }))
      .filter((h) => h.r >= 0)
      .sort((a, b) => a.r - b.r || a.c.i - b.c.i);
    grid.replaceChildren(...hits.map((h) => h.c.el));
    count.textContent = hits.length === 1 ? "1 application" : `${hits.length} applications`;
    none.hidden = hits.length > 0;
  };

  input.addEventListener("input", () => {
    const url = new URL(location.href);
    if (input.value) url.searchParams.set("q", input.value);
    else url.searchParams.delete("q");
    history.replaceState(null, "", url);
    show();
  });
  input.form.addEventListener("submit", (e) => e.preventDefault());
  for (const chip of chips) {
    chip.addEventListener("click", () => {
      category = chip.dataset.category;
      for (const c of chips) c.setAttribute("aria-pressed", String(c === chip));
      show();
    });
  }
  input.value = new URL(location.href).searchParams.get("q") ?? "";
  if (input.value) show();
}

// One big button for this computer; the other systems become small links.
const pickDownload = async () => {
  const box = document.querySelector(".downloads");
  const all = [...document.querySelectorAll(".downloads [data-os]")];
  if (!all.length) return;
  const ua = navigator.userAgent;
  const system = /Android|iPhone|iPad/.test(ua) ? "" : /Windows/.test(ua) ? "windows" : /Mac/.test(ua) ? "macos" : "linux";
  // Macs do not say which kind they are, and most sold since 2020 are ARM.
  let arch = system === "macos" ? "arm" : "x86";
  try {
    const info = await navigator.userAgentData.getHighEntropyValues(["architecture"]);
    if (info.architecture) arch = info.architecture;
  } catch {
    // Not offered by this browser: keep the usual one.
  }
  const here = all.filter((a) => a.dataset.os === system);
  const mine = here.find((a) => a.dataset.arch === arch) ?? here[0];
  const others = document.createElement("p");
  others.className = "others";
  others.append(mine ? "Other computers: " : "Download for: ");
  for (const a of all) {
    if (a === mine) continue;
    a.className = "";
    a.textContent = a.textContent.replace("Download for ", "");
    others.append(a, " ");
  }
  if (mine) {
    mine.classList.add("big");
    box.replaceChildren(mine);
  } else {
    box.replaceChildren();
    const missing = document.getElementById("unavailable");
    if (missing) {
      missing.hidden = false;
      if (!system) missing.textContent = "Open this page on your computer to download.";
    }
  }
  if (others.querySelector("a")) box.after(others);
  const steps = [...document.querySelectorAll(".steps [data-os]")];
  if (steps.some((s) => s.dataset.os === system)) {
    for (const s of steps) s.hidden = s.dataset.os !== system;
  }
};
pickDownload();
