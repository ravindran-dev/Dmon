"use strict";
// Keeps Firefox's toolbar, tabs, URL bar, menus, and content scheme synced live
// with ~/.config/dmon/theme/tokens.json via the dmon_theme native helper.

let lastKey = "";

async function syncTheme() {
  if (!browser.runtime?.sendNativeMessage || !browser.theme?.update) return;
  try {
    const t = await browser.runtime.sendNativeMessage("dmon_theme", { cmd: "tokens" });
    if (!t || !t.colors) return;
    const c = t.colors;
    const mode = t.mode === "light" ? "light" : "dark";
    const key = `${mode}:${t.name || ""}:${JSON.stringify(c)}`;
    if (key === lastKey) return;
    lastKey = key;

    await browser.theme.update({
      colors: {
        frame: c.bg0,
        frame_inactive: c.bg0,
        tab_background_text: c.fg2 || c.fg,
        tab_selected: c.surface || c.bg1,
        tab_text: c.fg,
        tab_line: c.accent || c.fg,
        tab_loading: c.accent || c.fg,
        toolbar: c.bg1 || c.bg0,
        toolbar_text: c.fg,
        toolbar_field: c.surface || c.bg1,
        toolbar_field_text: c.fg,
        toolbar_field_border: c.border || c.bg1,
        toolbar_field_border_focus: c.accent || c.fg,
        toolbar_field_highlight: c.accent || c.fg,
        toolbar_field_highlight_text: c.on_accent || c.bg0,
        toolbar_top_separator: c.border || c.bg0,
        toolbar_bottom_separator: c.border || c.bg0,
        toolbar_vertical_separator: c.border || c.bg1,
        bookmark_text: c.fg2 || c.fg,
        icons: c.fg2 || c.fg,
        icons_attention: c.accent || c.fg,
        button_background_hover: c.elevated || c.surface,
        button_background_active: c.border || c.elevated,
        popup: c.elevated || c.surface,
        popup_text: c.fg,
        popup_border: c.border || c.surface,
        popup_highlight: c.surface || c.elevated,
        popup_highlight_text: c.fg,
        ntp_background: c.bg0,
        ntp_text: c.fg,
        sidebar: c.bg1 || c.bg0,
        sidebar_text: c.fg,
        sidebar_border: c.border || c.bg1,
        sidebar_highlight: c.surface || c.elevated,
        sidebar_highlight_text: c.fg,
      },
      properties: {
        color_scheme: mode,
        content_color_scheme: mode,
      },
    });
  } catch (_) {
    /* native helper missing or Firefox closing */
  }
}

syncTheme();
setInterval(syncTheme, 1500);
browser.windows?.onFocusChanged?.addListener(() => syncTheme());
browser.tabs?.onActivated?.addListener(() => syncTheme());
browser.tabs?.onCreated?.addListener(() => syncTheme());
