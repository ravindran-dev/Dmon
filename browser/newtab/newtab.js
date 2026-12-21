"use strict";
// Dmon New Tab. Colours come from the active Dmon theme via a tiny native helper
// (dmon_theme); without it the page uses the Void defaults.
const $ = (id) => document.getElementById(id);
const root = document.documentElement;
const api = globalThis.browser?.runtime?.id ? globalThis.browser
  : globalThis.chrome?.runtime?.id ? globalThis.chrome : null;
const host = (u) => { try { return new URL(u).hostname.replace(/^www\./, ""); } catch { return u; } };
const get = async (k, d) => {
  if (api) return (await api.storage.local.get(k))[k] ?? d;
  try { return JSON.parse(localStorage.getItem(k)) ?? d; } catch (_) { return d; }
};
const set = async (k, v) => {
  if (api) return api.storage.local.set({ [k]: v });
  try { localStorage.setItem(k, JSON.stringify(v)); } catch (_) { /* local storage blocked */ }
};

// ---------------------------------------------------------------- theme
let lastTheme = "", userName = "";
function applyTheme(t) {
  if (!t || !t.colors) return;
  const map = { bg0: "--bg0", bg1: "--bg1", surface: "--surface", elevated: "--elevated", border: "--border", fg: "--fg", fg2: "--fg2",
    fg3: "--fg3", accent: "--accent", accent_hover: "--accent-hover", on_accent: "--on-accent" };
  for (const [k, v] of Object.entries(map)) if (t.colors[k]) root.style.setProperty(v, t.colors[k]);
  root.dataset.mode = t.mode || "dark";
  $("themename").textContent = t.name || "Dmon";
  if (t.user) { userName = t.user; hello(); }
}
async function loadTheme() {
  if (!api || !api.runtime.sendNativeMessage) return;
  try {
    const r = await api.runtime.sendNativeMessage("dmon_theme", { cmd: "tokens" });
    const key = JSON.stringify(r);
    if (key !== lastTheme) { lastTheme = key; applyTheme(r); }
  } catch (_) { /* helper missing: keep defaults */ }
}

// ---------------------------------------------------------------- clock + greeting
function hello() {
  $("hello").textContent = userName ? `Hello! ${userName}` : "Hello!";
}
function tick() {
  const n = new Date();
  $("hh").textContent = String(n.getHours()).padStart(2, "0");
  $("mm").textContent = String(n.getMinutes()).padStart(2, "0");
  $("cdate").textContent = n.toLocaleDateString("en-GB", { day: "numeric", weekday: "short" });
  $("cap").textContent = n.toLocaleDateString("en-GB", { month: "long" }).toUpperCase();
  const h = n.getHours();
  $("greet").textContent = h < 12 ? "Good Morning" : h < 17 ? "Good Afternoon" : "Good Evening";
}
tick(); hello(); setInterval(tick, 1000);

// ---------------------------------------------------------------- weather (open-meteo, optional)
const WMO = (c) => c === 0 ? ["Clear", "sun"] : c <= 2 ? ["Partly cloudy", "cloud"] : c === 3 ? ["Cloudy", "cloud"]
  : c <= 48 ? ["Mist", "cloud"] : c <= 57 ? ["Drizzle", "rain"] : c <= 67 ? ["Rain", "rain"] : c <= 77 ? ["Snow", "cloud"]
  : c <= 82 ? ["Showers", "rain"] : c <= 86 ? ["Snow showers", "cloud"] : ["Thunderstorm", "rain"];
const ICONS = {
  sun: '<circle cx="24" cy="16" r="6"/><path d="M24 3v4M24 25v4M11 16H7M41 16h-4M15 7l3 3M30 22l3 3M33 7l-3 3M18 22l-3 3"/>',
  cloud: '<path d="M14 25h21a7 7 0 0 0 .6-14 10 10 0 0 0-19.2 2A6 6 0 0 0 14 25z"/>',
  rain: '<path d="M14 20h21a7 7 0 0 0 .6-14 10 10 0 0 0-19.2 2A6 6 0 0 0 14 20z"/><path d="M17 24l-2 5M25 24l-2 5M33 24l-2 5"/>',
};
async function weather() {
  const city = await get("city", "Chennai");
  $("wcity").textContent = city;
  try {
    let cached = await get("wx", null);
    if (!cached || cached.city !== city || Date.now() - cached.at > 30 * 60 * 1000) {
      const g = await (await fetch("https://geocoding-api.open-meteo.com/v1/search?count=1&name=" + encodeURIComponent(city))).json();
      const p = g.results && g.results[0];
      if (!p) throw new Error("city");
      const w = await (await fetch("https://api.open-meteo.com/v1/forecast?current=temperature_2m,relative_humidity_2m,apparent_temperature,weather_code&latitude="
        + p.latitude + "&longitude=" + p.longitude)).json();
      cached = { city, at: Date.now(), cur: w.current };
      set("wx", cached);
    }
    const c = cached.cur, [text, icon] = WMO(c.weather_code);
    $("wcond").textContent = text;
    $("whum").textContent = "Humidity " + Math.round(c.relative_humidity_2m) + "%";
    $("wfeel").textContent = "Feels " + c.apparent_temperature.toFixed(1) + "°C";
    $("wt").textContent = Math.round(c.temperature_2m);
    $("wicon").innerHTML = ICONS[icon];
  } catch (_) {
    $("wcond").textContent = "Weather unavailable";
    $("whum").textContent = "Humidity --"; $("wfeel").textContent = "Feels --"; $("wt").textContent = "--";
  }
}
$("wcity").addEventListener("click", () => { $("wedit").hidden = !$("wedit").hidden; $("wcityin").focus(); });
$("wedit").addEventListener("submit", async (e) => {
  e.preventDefault();
  const v = $("wcityin").value.trim(); if (!v) return;
  await set("city", v); await set("wx", null); $("wedit").hidden = true; $("wcityin").value = ""; weather();
});

// ---------------------------------------------------------------- search + engine menu
let engines = [], engine = null;
const WEB_ENGINES = [
  { name: "Google", url: "https://www.google.com/search?q=" },
  { name: "DuckDuckGo", url: "https://duckduckgo.com/?q=" },
  { name: "Bing", url: "https://www.bing.com/search?q=" },
];
function mark(el, e) {
  el.replaceChildren();
  if (e && e.favIconUrl) {
    const img = document.createElement("img"); img.alt = ""; img.src = e.favIconUrl;
    img.addEventListener("error", () => { el.textContent = (e.name || "?").charAt(0).toUpperCase(); });
    el.append(img);
  } else el.textContent = e ? e.name.charAt(0).toUpperCase() : "G";
}
async function loadEngines() {
  engines = api?.search?.query ? [{ name: "Browser default", isDefault: true }, ...WEB_ENGINES] : WEB_ENGINES;
  if (api?.search?.get) {
    try { engines = (await api.search.get()).map((item) => ({ ...item, native: true })); } catch (_) { /* keep web engines */ }
  }
  const saved = await get("engine", "");
  engine = engines.find((e) => e.name === saved) || engines.find((e) => e.isDefault) || engines[0] || null;
  mark($("engmark"), engine);
  const ul = $("engmenu"); ul.replaceChildren();
  for (const e of engines) {
    const li = document.createElement("li"); li.role = "option";
    if (engine && e.name === engine.name) li.setAttribute("aria-selected", "true");
    const m = document.createElement("span"); m.className = "m"; mark(m, e);
    li.append(m, document.createTextNode(e.name));
    li.addEventListener("click", async () => { engine = e; await set("engine", e.name); mark($("engmark"), e); ul.hidden = true; loadEngines(); $("q").focus(); });
    ul.append(li);
  }
}
$("eng").addEventListener("click", (e) => { e.stopPropagation(); $("engmenu").hidden = !$("engmenu").hidden; });
document.addEventListener("click", () => { $("engmenu").hidden = true; });
function looksLikeUrl(s) {
  if (/^[a-z][a-z0-9+.-]*:\/\//i.test(s)) return s;
  if (/^(localhost|(\d{1,3}\.){3}\d{1,3})(:\d+)?(\/.*)?$/i.test(s)) return "http://" + s;
  if (/^[^\s/]+\.[a-z]{2,}(:\d+)?([/?#].*)?$/i.test(s)) return "https://" + s;
  return null;
}
$("search").addEventListener("submit", (e) => {
  e.preventDefault();
  const q = $("q").value.trim(); if (!q) return;
  const url = looksLikeUrl(q);
  if (url) location.href = url;
  else if (engine?.native) api.search.search({ query: q, engine: engine.name, disposition: "CURRENT_TAB" });
  else if (engine?.url) location.href = engine.url + encodeURIComponent(q);
  else if (api?.search?.query) api.search.query({ text: q, disposition: "CURRENT_TAB" });
  else location.href = WEB_ENGINES[0].url + encodeURIComponent(q);
});

// ---------------------------------------------------------------- dock (pinned + most visited)
const DEFAULT_PINS = [
  { title: "ChatGPT", url: "https://chatgpt.com" }, { title: "Gemini", url: "https://gemini.google.com" },
  { title: "Claude", url: "https://claude.ai" }, { title: "Perplexity", url: "https://www.perplexity.ai" },
  { title: "GitHub", url: "https://github.com" },
];
function cleanTitle(t, url) {
  let s = (t || "").replace(/^\(\d+\+?\)\s*/, "").trim();
  s = s.split(/\s+[-–—|·]\s+/)[0].trim();
  return s && s.length <= 18 ? s : (host(url).split(".")[0] || s.slice(0, 18));
}
function pill(item, i, pinnedIndex, icons) {
  const a = document.createElement("a");
  a.className = "pill" + (pinnedIndex !== undefined ? " pinned" : ""); a.href = item.url; a.style.setProperty("--i", i);
  const mk = document.createElement("span"); mk.className = "mark";
  const name = cleanTitle(item.title, item.url);
  const letter = () => { mk.classList.remove("has-icon"); mk.replaceChildren(document.createTextNode((name || "•").charAt(0).toUpperCase())); };
  const icon = item.favicon || icons[host(item.url)];
  if (icon) { const img = document.createElement("img"); img.alt = ""; img.draggable = false; img.src = icon; img.addEventListener("error", letter); mk.classList.add("has-icon"); mk.append(img); }
  else letter();
  a.append(mk, document.createTextNode(name));
  if (pinnedIndex !== undefined) {
    const x = document.createElement("button"); x.className = "x"; x.type = "button"; x.title = "Unpin"; x.textContent = "×";
    x.addEventListener("click", async (e) => { e.preventDefault(); e.stopPropagation(); const l = await get("pinned", DEFAULT_PINS); l.splice(pinnedIndex, 1); await set("pinned", l); dock(); });
    a.append(x);
  }
  return a;
}
async function dock() {
  const box = $("dock"); box.replaceChildren();
  const pinned = await get("pinned", DEFAULT_PINS);
  let top = [];
  try {
    if (api?.topSites) top = api.search?.get
      ? await api.topSites.get({ limit: 12, includeFavicon: true, onePerDomain: true })
      : await api.topSites.get();
  } catch (_) {}
  const icons = await get("icons", {});
  let changed = false;
  for (const t of top) { const h = host(t.url); if (t.favicon && icons[h] !== t.favicon) { icons[h] = t.favicon; changed = true; } }
  if (changed) set("icons", icons);
  const seen = new Set(pinned.map((p) => host(p.url)));
  const items = [...pinned.map((p, i) => ({ ...p, _p: i })), ...top.filter((t) => !seen.has(host(t.url))).slice(0, 4)].slice(0, 12);
  items.forEach((it, i) => box.append(pill(it, i, it._p, icons)));
  const add = document.createElement("button"); add.type = "button"; add.className = "pill add"; add.textContent = "+ Pin";
  add.addEventListener("click", () => { $("adder").hidden = !$("adder").hidden; $("a-name").focus(); });
  box.append(add);
}
$("adder").addEventListener("submit", async (e) => {
  e.preventDefault();
  let url = $("a-url").value.trim(); if (!url) return;
  if (!/^[a-z][a-z0-9+.-]*:/i.test(url)) url = "https://" + url;
  const l = await get("pinned", DEFAULT_PINS); l.push({ title: $("a-name").value.trim() || host(url), url });
  $("a-name").value = ""; $("a-url").value = ""; $("adder").hidden = true; await set("pinned", l); dock(); $("q").focus();
});
$("a-cancel").addEventListener("click", () => { $("adder").hidden = true; $("q").focus(); });

// ---------------------------------------------------------------- recent history
const historyApi = api?.history;
const RECENT_LIMIT = 10;
let historyRequest = 0;

async function recentPages() {
  // History returns one entry per URL, newest first. Search farther back if
  // non-web entries take up space in the first batch.
  let maxResults = RECENT_LIMIT * 2;
  while (true) {
    const items = await historyApi.search({ text: "", startTime: 0, maxResults });
    const pages = items.filter((item) => /^https?:\/\//i.test(item.url));
    if (pages.length >= RECENT_LIMIT || items.length < maxResults) {
      return pages.slice(0, RECENT_LIMIT);
    }
    maxResults *= 2;
  }
}

function recentFavicon(icon, sources) {
  const fallbacks = [...new Set(sources.filter((url) => typeof url === "string" && /^(https?:\/\/|data:image\/)/i.test(url)))];
  const img = document.createElement("img");
  img.alt = "";
  img.draggable = false;
  img.referrerPolicy = "no-referrer";
  function tryNext() {
    const url = fallbacks.shift();
    if (url) img.src = url;
  }
  img.addEventListener("load", () => {
    icon.classList.add("has-icon");
    icon.replaceChildren(img);
  }, { once: true });
  img.addEventListener("error", tryNext);
  tryNext();
}

function recentLink(page, tabs, icons) {
  const domain = host(page.url);
  const title = page.title?.trim() || domain;
  const link = document.createElement("a");
  link.href = page.url;
  link.title = title === domain ? page.url : title;

  const icon = document.createElement("span");
  icon.className = "recent-icon";
  icon.setAttribute("aria-hidden", "true");
  icon.textContent = domain.charAt(0).toUpperCase();
  const { origin } = new URL(link.href);
  const openPage = tabs.find((tab) => tab.url === link.href);
  const openSite = tabs.find((tab) => tab.url?.startsWith(`${origin}/`));
  recentFavicon(icon, [openPage?.favIconUrl, openSite?.favIconUrl, icons[domain], `${origin}/favicon.ico`]);

  const label = document.createElement("span");
  label.className = "recent-label";
  const name = document.createElement("span");
  name.className = "recent-title";
  name.textContent = title;
  label.append(name);
  if (title !== domain) {
    const site = document.createElement("span");
    site.className = "recent-domain";
    site.textContent = domain;
    label.append(site);
  }

  const item = document.createElement("li");
  link.append(icon, label);
  item.append(link);
  return item;
}

function showRecentPages(pages, message, tabs = [], icons = {}) {
  const list = $("recent-list");
  const focusedUrl = list.contains(document.activeElement) ? document.activeElement.href : null;
  list.replaceChildren(...pages.map((page) => recentLink(page, tabs, icons)));
  list.hidden = pages.length === 0;
  $("recent-status").textContent = message;
  $("recent-status").hidden = !message;
  if (focusedUrl) {
    const link = Array.from(list.querySelectorAll("a")).find((item) => item.href === focusedUrl);
    (link || $("q")).focus();
  }
}

async function loadHistory() {
  if (api?.extension?.inIncognitoContext) {
    showRecentPages([], "History is hidden in private windows.");
    return;
  }
  if (!historyApi) {
    showRecentPages([], "Browsing history is unavailable.");
    return;
  }
  const request = ++historyRequest;
  try {
    const [pages, tabs, icons] = await Promise.all([
      recentPages(),
      api.tabs.query({}).then((tabs) => tabs.filter((tab) => !tab.incognito && tab.favIconUrl)).catch(() => []),
      get("icons", {}).catch(() => ({})),
    ]);
    if (request === historyRequest) showRecentPages(pages, pages.length ? "" : "No pages visited yet.", tabs, icons);
  } catch (_) {
    if (request === historyRequest) showRecentPages([], "Browsing history is unavailable.");
  }
}

function refreshHistory() {
  if (!document.hidden) loadHistory();
}
if (!api?.extension?.inIncognitoContext) {
  historyApi?.onVisited.addListener(refreshHistory);
  historyApi?.onTitleChanged?.addListener(refreshHistory);
  historyApi?.onVisitRemoved.addListener(refreshHistory);
  api?.tabs.onUpdated.addListener((_id, change, tab) => {
    if (!tab.incognito && change.favIconUrl !== undefined) refreshHistory();
  });
}

// ---------------------------------------------------------------- start
applyTheme(globalThis.dmonLocalTheme);
loadTheme(); weather(); loadEngines(); dock(); loadHistory();
document.addEventListener("visibilitychange", () => {
  if (!document.hidden) { loadTheme(); loadHistory(); $("q").focus(); }
});
window.addEventListener("focus", loadTheme);
