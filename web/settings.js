// The Settings map and its one renderer (docs/dev/settings-design.md). Every
// pane is sections of typed rows; iOS draws the same map (SettingsKit.swift,
// SettingsView.swift). A row's id is its binding: index.js wires each control
// by id, so the stored keys live there, not here.
const SettingsMap = (() => {
  const nav = (label, to, o = {}) => ({ kind: "nav", label, to, ...o });
  const link = (label, href, o = {}) => ({ kind: "nav", label, href, ...o });
  const toggle = (label, id, o = {}) => ({ kind: "toggle", label, id, ...o });
  // options: [value, label, spoken?] (spoken: the accessible name of a terse label)
  const seg = (label, id, options, o = {}) => ({ kind: "segmented", label, id, options, ...o });
  const menu = (label, id, options, o = {}) => ({ kind: "menu", label, id, options, ...o });
  const check = (label, value, o = {}) => ({ kind: "check", label, value, ...o });
  const file = (label, slot) => ({ kind: "file", label, slot });
  const button = (label, id, o = {}) => ({ kind: "button", label, id, ...o });
  const info = (label, value, o = {}) => ({ kind: "info", label, value, ...o });
  const key = (label, value, o = {}) => info(label, value, { keycap: true, ...o });

  const GLYPHS = {
    brush: "M15 4l5 5-8 8-5-5z M7 13c-2 0-3 1.5-3 3.5S3 19 2 20c3 1 6 .5 7-1.5",
    pad: "M6 8h12a4 4 0 0 1 3.6 5.7l-1.4 3A2.5 2.5 0 0 1 16 17l-1.5-2h-5L8 17a2.5 2.5 0 0 1-4.2-.3l-1.4-3A4 4 0 0 1 6 8z M8 11v3 M6.5 12.5h3 M16 12h.01 M18 13.5h.01",
    sound: "M4 9h4l5-4v14l-5-4H4z M16 9a4 4 0 0 1 0 6 M18.5 6.5a7.5 7.5 0 0 1 0 11",
    play: "M3 12a9 9 0 1 0 3-6.7 M3 4v5h5 M10 9l5 3-5 3z",
    gb: "M7 2h10a2 2 0 0 1 2 2v16a2 2 0 0 1-2 2H7a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2z M8 5h8v6H8z M8 16h3 M9.5 14.5v3 M15.5 16h.01",
    gba: "M3 7h18a2 2 0 0 1 2 2v6a2 2 0 0 1-2 2H3a2 2 0 0 1-2-2V9a2 2 0 0 1 2-2z M8 9h8v6H8z M3.5 12h3 M5 10.5v3 M19 12h.01",
    ds: "M6 2h12a1 1 0 0 1 1 1v8H5V3a1 1 0 0 1 1-1z M5 13h14v8a1 1 0 0 1-1 1H6a1 1 0 0 1-1-1z M8 5h8v3H8z M8 15.5h8v3H8z",
    cloud: "M7 18h10a4 4 0 0 0 .5-8 6 6 0 0 0-11.4 1.5A3.5 3.5 0 0 0 7 18z",
    gear: "M12 9a3 3 0 1 0 0 6 3 3 0 0 0 0-6z M12 2v3 M12 19v3 M4.9 4.9l2.1 2.1 M17 17l2.1 2.1 M2 12h3 M19 12h3 M4.9 19.1L7 17 M17 7l2.1-2.1",
  };

  // [id, label, background, accent]: the gallery's miniatures. The four
  // shades each one shows are index.js's (GB_THEME_PALETTES).
  const THEMES = [
    ["night", "Night", "#0e0a16", "#b79cff"],
    ["amber", "Amber", "#0c0e16", "#ffb04d"],
    ["black", "Pure Black", "#000000", "#b79cff"],
    ["light", "Light", "#e2e4ea", "#9c5400"],
    ["dmg", "DMG", "#c2bcb9", "#9cc954"],
    ["kiwi", "Kiwi", "#6ee126", "#2d7a1f"],
    ["atomic-purple", "Atomic Purple", "#9769a9", "#c36ee7"],
    ["indigo", "Indigo", "#675ba0", "#cdc7f0"],
    ["fuchsia", "Fuchsia", "#af748c", "#f0ccd8"],
    ["glacier", "Glacier", "#999db6", "#ccd9f0"],
    ["daiei", "Daiei", "#c76637", "#f2d2b0"],
    ["famicom", "Famicom", "#b99c68", "#b44148"],
  ];

  // The firmware's user settings (index.js "Console settings"): read-only
  // rows, a form behind Edit.
  const NDS_USER = `
<div id="nds-user-view">
  <div class="s-row s-info"><span class="s-label">Name</span><span class="s-value" id="nds-user-name">&ndash;</span></div>
  <div class="s-row s-info"><span class="s-label">Birthday</span><span class="s-value" id="nds-user-birthday">&ndash;</span></div>
  <div class="s-row s-info"><span class="s-label">Language</span><span class="s-value" id="nds-user-lang">&ndash;</span></div>
  <div class="s-row s-info"><span class="s-label">Color</span><span class="s-value" id="nds-user-colour">&ndash;</span></div>
</div>
<form id="nds-user-form" hidden>
  <label class="s-row s-field"><span class="s-label">Name</span><input type="text" id="nds-user-name-in" class="s-input" maxlength="10" autocomplete="off" autocorrect="off" spellcheck="false" /></label>
  <div class="s-row s-menu"><label class="s-label" for="nds-user-month">Birthday</label><select id="nds-user-month" class="s-select" aria-label="Birthday month"></select><select id="nds-user-day" class="s-select" aria-label="Birthday day"></select></div>
  <label class="s-row s-menu"><span class="s-label">Language</span><select id="nds-user-lang-in" class="s-select"></select></label>
  <div class="s-row s-actions">
    <button type="submit" class="s-btn s-btn-primary" id="nds-user-save">Save</button>
    <button type="button" class="s-btn" id="nds-user-cancel">Cancel</button>
  </div>
</form>
<div class="s-row s-file" id="nds-user-foot">
  <span class="s-value s-value-lead" id="nds-user-source">Built-in firmware</span>
  <button type="button" class="s-btn" id="nds-user-edit">Edit</button>
  <button type="button" class="s-btn" id="nds-user-reset" hidden>Reset</button>
</div>`;

  // when: "touch" a touch screen, "keys" a keyboard, "ds" DS beta on,
  // "phone" a phone held upright, "rewind" rewind on, "rust" a build that
  // carries the Rust core.
  const PANES = [
    { id: "appearance", title: "Display & Appearance", tile: ["#7a4fc4", "brush"],
      valueId: "settings-value-appearance", sections: [
      { header: "Theme", rows: [{ kind: "themeGallery", id: "theme-picker" }] },
      { header: "Game screen", rows: [
        toggle("Color correction", "color-correct-toggle", { checked: true }),
        menu("Filter", "upscale-filter-select", [["none", "None"], ["grid", "LCD grid"],
          ["rgb", "RGB subpixels"], ["hq4x", "hq4x"], ["xbr", "xBR"]]),
        toggle("Integer scaling", "integer-scale-toggle", { rowId: "integer-scale-row" }),
        toggle("Reproduce motion blur", "lcd-response-toggle"),
        toggle("Ambient glow", "ambient-glow-toggle"),
      ] },
    ] },
    { id: "controls", title: "Controls", tile: ["#636079", "pad"], sections: [
      { header: "Touch", when: "touch", rows: [
        toggle("Large controls", "large-controls-toggle"),
        seg("Direction", "control-style-picker", [["dpad", "D-pad"], ["joystick", "Joystick"]], { value: "dpad" }),
        seg("Joystick", "joystick-mode-picker", [["fixed", "Fixed"], ["floating", "Floating"]],
          { value: "fixed", rowId: "joystick-mode-row", hidden: true }),
        seg("Buttons in landscape", "landscape-buttons-picker",
          [["outline", "Outline"], ["bold", "Bold"], ["solid", "Solid"]],
          { value: "bold", rowId: "landscape-buttons-row" }),
        toggle("Hide with a controller", "hide-touch-on-gamepad-toggle", { checked: true }),
      ] },
      { header: "Feedback", rows: [
        toggle("Rumble", "gb-rumble-toggle", { checked: true }),
        toggle("Show inputs on screen", "input-display-toggle"),
      ] },
      { header: "Controller and keyboard", rows: [
        nav("Controller buttons", "controller"),
        nav("Keyboard", "keyboard", { valueId: "settings-value-keyboard", when: "keys" }),
      ] },
    ] },
    { id: "controller", title: "Controller", parent: "controls", sections: [
      { header: "Game buttons", rows: [
        key("A", "A or Y"), key("B", "B or X"), key("Select / Start", "Back / Start"),
        key("X / Y (DS games)", "X / Y", { when: "ds" }),
        key("L / R", "LB / RB"), key("D-pad", "D-pad or left stick"),
      ] },
      { header: "While playing", rows: [
        key("Fast-forward (hold)", "RT"), key("Rewind (hold)", "LT", { when: "rewind" }),
        key("Menu", "R3, Guide or Select+Start"),
      ] },
      { header: "In menus", rows: [
        key("Move / press", "D-pad / A"), key("Back", "B"), key("Game options", "Y"),
        key("Resume the game", "Start"), key("Filter / sort", "LB RB / LT RT"),
      ] },
    ] },
    { id: "keyboard", title: "Keyboard", parent: "controls", sections: [
      { rows: [seg("Preset", "kb-preset-picker",
        [["default", "Default"], ["homerow", "Home-row"], ["custom", "Custom"]], { value: "default" })] },
      { header: "Game keys", slot: "kb-bindings", rows: [] },
      { header: "Shortcuts", rows: [
        key("Pause / Resume", "Space"), key("Fast-forward (hold)", "Tab"), key("2× speed", "Shift+Tab"),
        key("Slow motion", "Shift+`"), key("Rewind (hold)", "`", { when: "rewind" }),
        key("Step one frame", "."), key("Fullscreen", "F"), key("Zoom the screen", "Ctrl+Scroll"),
        key("Mute", "M"), key("Show inputs on screen", "I"), key("Save state", "F5"),
        key("Load state", "F8"), key("Screenshot", "F9"),
        key("DS: next screen layout", "V", { when: "ds" }), key("DS: swap the screens", "B", { when: "ds" }),
        key("DS: turn the screens", "O", { when: "ds" }), key("DS: close / open the lid", "N", { when: "ds" }),
        key("DS: blow (hold)", "H", { when: "ds" }),
      ] },
    ] },
    { id: "audio", title: "Audio", tile: ["#e0466b", "sound"], sections: [
      { header: "Playback", rows: [
        toggle("Pitch-correct fast-forward", "pitch-correct-ff-toggle", { checked: true }),
        toggle("Play in Silent Mode", "play-in-silent-toggle",
          { checked: true, rowId: "play-in-silent-row", hidden: true }),
      ] },
      { header: "Game Boy Advance sound", rows: [
        toggle("Interpolation", "fifo-interp-toggle", { checked: true }),
        toggle("Analog filter", "audio-lowpass-toggle", { checked: true }),
        toggle("Enhanced music synthesis", "mp2k-hle-toggle"),
      ] },
      { rows: [nav("Channels", "channels", { valueId: "settings-value-channels" })] },
    ] },
    { id: "channels", title: "Channels", parent: "audio", sections: [
      { header: "Tone", rows: [
        toggle("Square 1", "channel-toggle-0", { checked: true }),
        toggle("Square 2", "channel-toggle-1", { checked: true }),
        toggle("Wave", "channel-toggle-2", { checked: true }),
        toggle("Noise", "channel-toggle-3", { checked: true }),
      ] },
      { header: "GBA samples", rows: [
        toggle("Sample A", "channel-toggle-4", { checked: true }),
        toggle("Sample B", "channel-toggle-5", { checked: true }),
      ] },
      { rows: [button("Turn All Channels On", "channels-reset", { disabled: true })] },
    ] },
    { id: "play", title: "Play", tile: ["#2fa85a", "play"], sections: [
      { header: "Opening a game", choice: "library-open-picker", rows: [
        check("Where you left off", "resume", { checked: true }),
        check("From the game’s save", "save"),
      ] },
      { rows: [
        toggle("Rewind", "rewind-toggle", { checked: true }),
        seg("Run-ahead", "runahead-picker",
          [["0", "Off"], ["1", "1", "1 frame"], ["2", "2", "2 frames"], ["3", "3", "3 frames"]], { value: "0" }),
      ] },
    ] },
    { id: "gb", title: "Game Boy", tile: ["#2b8f8a", "gb"], valueId: "settings-value-gb", sections: [
      { header: "Palette", choice: "gb-palette-picker", rows: [
        check("Default", "default", { checked: true, swatch: "gb-swatch-default" }),
        check("App theme", "theme", { swatch: "gb-swatch-theme" }),
        check("Custom", "custom", { swatch: "gb-swatch-custom" }),
        { kind: "colorWells", id: "gb-palette-custom-row" },
      ] },
      { header: "Super Game Boy", rows: [
        toggle("Super Game Boy mode", "sgb-toggle"),
        toggle("Show border", "sgb-border-toggle", { checked: true, rowId: "sgb-border-row" }),
      ] },
      { header: "Boot ROM", rows: [file("GBC boot ROM", "gbc-bootrom")] },
    ] },
    { id: "gba", title: "Game Boy Advance", tile: ["#4d5bd6", "gba"], valueId: "settings-value-gba", sections: [
      { header: "BIOS", rows: [
        file("GBA BIOS", "gba-bios"),
        toggle("Play BIOS intro", "gba-run-bios-toggle", { checked: true, rowId: "gba-run-bios-row" }),
      ] },
      { header: "BIOS calls", choice: "gba-bios-mode-group", name: "gba-bios-mode", rows: [
        check("Built-in", "0", { checked: true }),
        check("Your BIOS", "1"),
        check("Your BIOS for startup only", "2"),
      ] },
    ] },
    { id: "ds", title: "Nintendo DS", tile: ["#d9822b", "ds"], when: "ds", badge: "Experimental",
      badgeShort: "Exp.", sections: [
      { header: "Screens", rows: [
        menu("Layout", "nds-layout-select", [["auto", "Automatic"], ["stack", "Stacked"],
          ["side", "Side by side"], ["focus", "Focus"], ["single", "One screen"]],
          { attrs: { "data-nds-select": "layout" } }),
        toggle("Bottom screen first", "nds-swap-toggle", { attrs: { "data-nds-toggle": "swap" } }),
        menu("Gap", "nds-gap-select", [["none", "None"], ["hinge", "Hinge"], ["console", "Like the console"]],
          { value: "hinge", attrs: { "data-nds-select": "gap" } }),
        menu("Turn", "nds-rot-select", [["0", "Upright"], ["3", "Book, left"], ["1", "Book, right"]],
          { attrs: { "data-nds-select": "rot" } }),
        toggle("Hide the top bar while playing", "nds-bar-hide-toggle",
          { attrs: { "data-nds-toggle": "barHide" }, when: "phone" }),
      ] },
      { header: "3D graphics", footerId: "nds-gpu-status", rows: [
        seg("Resolution", "nds-hd-picker", [["1", "Native"], ["2", "2×"], ["3", "3×"], ["4", "4×"]],
          { value: "1", attrs: { "data-nds-chips": "hd" } }),
        menu("Drawn by", "nds-gpu-select", [["auto", "Automatic"], ["gpu", "Graphics card"], ["cpu", "Processor"]],
          { attrs: { "data-nds-select": "gpu" } }),
      ] },
      { header: "BIOS and firmware", rows: [
        file("ARM9 BIOS", "nds-bios9"), file("ARM7 BIOS", "nds-bios7"), file("Firmware", "nds-firmware"),
      ] },
      { header: "Console", slot: "nds-user", html: NDS_USER, rows: [] },
    ] },
    // Its rows depend on the account: index.js draws them (renderGdriveSection).
    { id: "drive", title: "Google Drive", tile: ["#2f7fe0", "cloud"], valueId: "settings-value-drive",
      slot: "gdrive-body", sections: [] },
    { id: "general", title: "General", tile: ["#636079", "gear"], sections: [
      { header: "Advanced", rows: [
        nav("Save webhook", "webhook", { valueId: "settings-value-webhook" }),
        toggle("DS beta", "ds-beta-toggle", { badge: "Highly experimental" }),
        toggle("Rust core", "rust-core-toggle", { when: "rust" }),
        button("Force Update", "force-update"),
        button("Show Diagnostic Log", "show-log"),
      ] },
      { header: "About", rows: [
        button("Version", "settings-version-row", { valueId: "settings-version-value", plain: true }),
        nav("Privacy", "privacy"),
        link("Acknowledgements", "notices.txt"),
        link("Source", "https://github.com/mattrbeck/dingbat"),
      ] },
      { rows: [button("Reset All Settings", "reset-settings", { danger: true })] },
    ] },
    { id: "webhook", title: "Save Webhook", parent: "general", sections: [
      { footerId: "save-hook-status", rows: [
        { kind: "field", label: "Address", id: "save-hook-url", type: "url", placeholder: "https://example.com/saves" },
      ] },
    ] },
    // The policy, drawn from privacy.md when first shown (index.js).
    { id: "privacy", title: "Privacy", parent: "general", slot: "privacy-text", sections: [] },
  ];

  // The root list (the sidebar from 760 px), in its groups.
  const TOP = [["appearance", "controls", "audio"], ["play", "gb", "gba", "ds"], ["drive", "general"]];
  const TOP_IDS = TOP.flat();
  // Section names from before the panes, as stored and linked.
  const ALIASES = { video: "appearance" };

  const pane = (id) => PANES.find((p) => p.id === id) || null;
  const paneOf = (name) => pane(ALIASES[name] || name);
  const parent = (id) => pane(id)?.parent || null;
  // The root-list pane a pane sits under (itself, for a top pane).
  const top = (id) => parent(id) || id;

  const url = (id) => (id ? "#settings/" + id : "#settings");
  // "#settings" -> { pane: null }; "#settings/audio" -> { pane: "audio" };
  // anything else is not Settings' (null).
  const route = (hash) => {
    const m = /^#settings(?:\/([a-z-]+))?$/.exec(String(hash || ""));
    if (!m) return null;
    return { pane: m[1] ? paneOf(m[1])?.id || null : null };
  };

  // --- The renderer ---------------------------------------------------------

  const WHEN = { touch: "s-when-touch", keys: "s-when-keys", ds: "ds-beta-only",
                 phone: "nds-phone-only", rewind: "s-when-rewind", rust: "rust-core-only" };

  const svg = (cls, w, h, box, d, fill) =>
    `<svg class="${cls}" width="${w}" height="${h}" viewBox="${box}" fill="${fill || "none"}" aria-hidden="true"><path d="${d}"/></svg>`;
  const CHEVRON = svg("s-chevron", 8, 13, "0 0 8 13", "M1.5 1.5l5 5-5 5");
  const BACK = svg("s-back-glyph", 8, 13, "0 0 8 13", "M6.5 1.5l-5 5 5 5");
  const TICK = svg("s-tick", 16, 13, "0 0 16 13", "M1.5 7l4.5 4.5L14.5 1.5");
  // A row that leaves the app (opens a tab), not one that opens a pane.
  const OUT = svg("s-chevron", 12, 12, "0 0 12 12", "M4.5 1.5h6v6M10.5 1.5l-9 9");

  const el = (doc, tag, cls, text) => {
    const e = doc.createElement(tag);
    if (cls) e.className = cls;
    if (text != null) e.textContent = text;
    return e;
  };
  const withHtml = (e, html) => { e.innerHTML = html; return e; };

  const dress = (e, r) => {
    if (r.rowId) e.id = r.rowId;
    if (r.when) e.classList.add(WHEN[r.when]);
    if (r.hidden) e.hidden = true;
    return e;
  };
  const control = (e, r) => {
    for (const [k, v] of Object.entries(r.attrs || {})) e.setAttribute(k, v);
    return e;
  };
  const labelOf = (doc, r) => {
    const l = el(doc, "span", "s-label", r.label);
    if (r.badge) {
      const b = el(doc, "span", "s-badge", r.badge);
      // The sidebar has room for the short form only (styles.css).
      if (r.badgeShort) b.dataset.short = r.badgeShort;
      l.append(b);
    }
    return l;
  };
  const tileOf = (doc, [color, glyph]) => {
    const t = withHtml(el(doc, "span", "s-tile"), svg("", 15, 15, "0 0 24 24", GLYPHS[glyph]));
    t.style.setProperty("background", color);
    t.setAttribute("aria-hidden", "true");
    return t;
  };

  const ROWS = {
    nav(doc, r) {
      const a = el(doc, "a", "s-row s-nav");
      if (r.to) { a.href = url(r.to); a.dataset.pane = r.to; }
      else { a.href = r.href; a.target = "_blank"; a.rel = "noopener"; }
      if (r.tile) a.append(tileOf(doc, r.tile));
      a.append(labelOf(doc, r));
      if (r.valueId) { const v = el(doc, "span", "s-value"); v.id = r.valueId; a.append(v); }
      a.append(withHtml(el(doc, "span", "s-trail"), r.to ? CHEVRON : OUT));
      return a;
    },
    toggle(doc, r) {
      const row = el(doc, "label", "s-row s-toggle");
      const input = control(el(doc, "input", "s-switch"), r);
      input.type = "checkbox";
      input.id = r.id;
      input.setAttribute("role", "switch");
      input.checked = !!r.checked;
      row.append(labelOf(doc, r), input);
      return row;
    },
    segmented(doc, r) {
      const row = el(doc, "div", "s-row s-seg");
      const label = labelOf(doc, r);
      label.id = r.id + "-label";
      const group = control(el(doc, "div", "s-segs"), r);
      group.id = r.id;
      group.setAttribute("role", "radiogroup");
      group.setAttribute("aria-labelledby", label.id);
      for (const [value, text, spoken] of r.options) {
        const opt = el(doc, "label", "s-seg-opt");
        const input = el(doc, "input", "choice-chip");
        input.type = "radio";
        input.name = r.id;
        input.value = value;
        input.dataset.value = value;
        input.checked = value === r.value;
        if (spoken) input.setAttribute("aria-label", spoken);
        opt.append(input, el(doc, "span", "", text));
        group.append(opt);
      }
      row.append(label, group);
      return row;
    },
    menu(doc, r) {
      const row = el(doc, "label", "s-row s-menu");
      const select = control(el(doc, "select", "s-select"), r);
      select.id = r.id;
      for (const [value, text] of r.options) {
        const o = el(doc, "option", "", text);
        o.value = value;
        select.append(o);
      }
      select.value = r.value ?? r.options[0][0];
      row.append(labelOf(doc, r), select);
      return row;
    },
    check(doc, r, s) {
      const row = el(doc, "label", "s-row s-check");
      const input = el(doc, "input", "choice-chip");
      input.type = "radio";
      input.name = s.name || s.choice;
      input.value = r.value;
      input.dataset.value = r.value;
      input.checked = !!r.checked;
      row.append(input, labelOf(doc, r));
      if (r.swatch) {
        const sw = el(doc, "span", "s-swatch");
        sw.id = r.swatch;
        sw.setAttribute("aria-hidden", "true");
        row.append(sw);
      }
      // The trailing slot is always there, so swatches line up down the list.
      row.append(withHtml(el(doc, "span", "s-trail s-slot"), TICK));
      return row;
    },
    file(doc, r) {
      const row = el(doc, "div", "s-row s-file");
      const value = el(doc, "span", "s-value", "None");
      value.id = r.slot + "-status";
      const pick = el(doc, "button", "s-btn", "Choose File…");
      pick.type = "button";
      pick.id = "pick-" + r.slot;
      pick.setAttribute("aria-label", r.label + ": choose a file");
      const remove = el(doc, "button", "s-btn", "Remove");
      remove.type = "button";
      remove.id = "remove-" + r.slot;
      remove.disabled = true;
      remove.setAttribute("aria-label", "Remove the " + r.label);
      row.append(labelOf(doc, r), value, pick, remove);
      return row;
    },
    button(doc, r) {
      const b = el(doc, "button", "s-row s-button" + (r.danger ? " s-danger" : "") + (r.plain ? " s-plain" : ""));
      b.type = "button";
      if (r.id) b.id = r.id;
      b.disabled = !!r.disabled;
      b.append(labelOf(doc, r));
      if (r.valueId) { const v = el(doc, "span", "s-value"); v.id = r.valueId; b.append(v); }
      if (r.on) b.addEventListener("click", r.on);
      return b;
    },
    info(doc, r) {
      const row = el(doc, "div", "s-row s-info");
      const value = el(doc, r.keycap ? "kbd" : "span", r.keycap ? "s-key" : "s-value", r.value);
      if (r.valueId) value.id = r.valueId;
      row.append(labelOf(doc, r), value);
      return row;
    },
    field(doc, r) {
      // A label: a press anywhere in the row is a press on the field.
      const row = el(doc, "label", "s-row s-field");
      const input = el(doc, "input", "s-input");
      input.type = r.type || "text";
      input.id = r.id;
      input.placeholder = r.placeholder || "";
      input.setAttribute("aria-label", r.label);
      for (const a of ["autocomplete", "autocorrect", "autocapitalize"]) input.setAttribute(a, "off");
      input.setAttribute("spellcheck", "false");
      if (r.type === "url") input.setAttribute("inputmode", "url");
      row.append(input);
      return row;
    },
    account(doc, r) {
      const row = el(doc, "div", "s-row s-account");
      const text = el(doc, "span", "s-account-text");
      text.append(el(doc, "span", "s-account-name", r.label), el(doc, "span", "s-account-sub", r.sub));
      row.append(withHtml(el(doc, "span", "s-account-icon"), svg("", 22, 22, "0 0 24 24", GLYPHS.cloud)), text);
      return row;
    },
    themeGallery(doc, r) {
      const row = el(doc, "div", "s-row s-gallery");
      row.id = r.id;
      row.setAttribute("role", "radiogroup");
      row.setAttribute("aria-label", "Theme");
      for (const [name, label, bg, accent] of THEMES) {
        const b = el(doc, "button", "theme-chip");
        b.type = "button";
        b.dataset.themeName = name;
        b.setAttribute("role", "radio");
        b.setAttribute("aria-checked", "false");
        const mini = el(doc, "span", "theme-mini");
        mini.style.setProperty("--mini-bg", bg);
        mini.style.setProperty("--mini-accent", accent);
        mini.setAttribute("aria-hidden", "true");
        const shades = el(doc, "span", "theme-mini-screen");
        for (let i = 0; i < 4; i++) shades.append(el(doc, "span", ""));
        mini.append(el(doc, "span", "theme-mini-bar"), shades, el(doc, "span", "theme-mini-pad"),
          el(doc, "span", "theme-mini-ab"), withHtml(el(doc, "span", "theme-mini-on"), TICK));
        b.append(mini, el(doc, "span", "theme-chip-name", label));
        row.append(b);
      }
      return row;
    },
    colorWells(doc, r) {
      const row = el(doc, "div", "s-row s-wells");
      row.id = r.id;
      row.hidden = true;
      for (let i = 0; i < 4; i++) {
        const input = el(doc, "input", "gb-shade-input");
        input.type = "color";
        input.id = "gb-palette-shade-" + i;
        input.setAttribute("aria-label",
          i === 0 ? "Shade 1 (lightest)" : i === 3 ? "Shade 4 (darkest)" : "Shade " + (i + 1));
        row.append(input);
      }
      const reset = el(doc, "button", "s-btn s-btn-text", "Reset");
      reset.type = "button";
      reset.id = "gb-palette-reset";
      reset.disabled = true;
      reset.setAttribute("aria-label", "Reset the Game Boy palette");
      row.append(el(doc, "span", "s-spacer"), reset);
      return row;
    },
  };

  const row = (doc, r, s = {}) => dress(ROWS[r.kind](doc, r, s), r);

  const section = (doc, s) => {
    const box = el(doc, "div", "s-section");
    if (s.when) box.classList.add(WHEN[s.when]);
    const group = el(doc, "div", "s-group");
    if (s.header) {
      const h = el(doc, "h4", "s-header", s.header);
      if (s.choice || s.slot) h.id = (s.choice || s.slot) + "-header";
      box.append(h);
    }
    if (s.choice) {
      group.id = s.choice;
      group.setAttribute("role", "radiogroup");
      if (s.header) group.setAttribute("aria-labelledby", s.choice + "-header");
    }
    if (s.slot) {
      group.id = s.slot;
      if (s.html) group.innerHTML = s.html;
    }
    for (const r of s.rows || []) group.append(row(doc, r, s));
    box.append(group);
    if (s.footer || s.footerId) {
      const f = el(doc, "p", "s-footer", s.footer || "");
      if (s.footerId) { f.id = s.footerId; f.setAttribute("role", "status"); f.hidden = !s.footer; }
      box.append(f);
    }
    return box;
  };

  const sections = (doc, list) => list.map((s) => section(doc, s));

  // Markdown as sections of reading: "## " a section, "- " lists, paragraphs;
  // **strong**, `code` and [links](https:…) within them.
  const inline = (doc, e, text) => {
    for (const part of text.split(/(\*\*.+?\*\*|`.+?`|\[.+?\]\(https:[^)]+\))/)) {
      const link = /^\[(.+)\]\((.+)\)$/.exec(part);
      if (link) {
        const a = el(doc, "a", "", link[1]);
        a.href = link[2];
        a.target = "_blank";
        a.rel = "noopener";
        e.append(a);
      } else if (part.startsWith("**")) e.append(el(doc, "strong", "", part.slice(2, -2)));
      else if (part.startsWith("`")) e.append(el(doc, "code", "", part.slice(1, -1)));
      else if (part) e.append(part);
    }
    return e;
  };
  const prose = (doc, md) => md.replace(/^# .*\n/, "").trim().split(/\n(?=## )/).map((part) => {
    const box = el(doc, "div", "s-section");
    const group = el(doc, "div", "s-group s-prose");
    for (const block of part.split(/\n{2,}/)) {
      if (block.startsWith("## ")) box.append(el(doc, "h4", "s-header", block.slice(3)));
      else if (block.startsWith("- ")) {
        const list = el(doc, "ul");
        for (const line of block.split("\n")) list.append(inline(doc, el(doc, "li"), line.slice(2)));
        group.append(list);
      } else group.append(inline(doc, el(doc, "p"), block));
    }
    box.append(group);
    return box;
  });

  // One pane: its way up (a sub-pane's, beside the sidebar), its title, its sections.
  const paneEl = (doc, p) => {
    const box = el(doc, "section", "settings-pane");
    box.id = "settings-pane-" + p.id;
    box.dataset.pane = p.id;
    box.hidden = true;
    box.setAttribute("aria-labelledby", "settings-title-" + p.id);
    if (p.parent) {
      const up = withHtml(el(doc, "a", "s-up"), BACK);
      up.href = url(p.parent);
      up.dataset.pane = p.parent;
      up.append(el(doc, "span", "", pane(p.parent).title));
      box.append(up);
    }
    const h = el(doc, "h3", "s-title", p.title);
    h.id = "settings-title-" + p.id;
    box.append(h);
    if (p.slot) {
      const slot = el(doc, "div", "s-mount");
      slot.id = p.slot;
      box.append(slot);
    }
    box.append(...sections(doc, p.sections));
    return box;
  };

  // The root list: nav rows to the top panes, in their groups.
  const rootRow = (p) => nav(p.title, p.id, { tile: p.tile, when: p.when, badge: p.badge,
                                              badgeShort: p.badgeShort, valueId: p.valueId });
  const rootSections = () => TOP.map((ids) => ({ rows: ids.map((id) => rootRow(pane(id))) }));

  // Fills the two mounts: `navEl` with the root list, `panesEl` with every pane.
  const render = (doc, navEl, panesEl) => {
    navEl.append(...sections(doc, rootSections()));
    panesEl.append(...PANES.map((p) => paneEl(doc, p)));
  };

  return { PANES, TOP, TOP_IDS, THEMES, pane, paneOf, parent, top, url, route,
           row, section, sections, prose, rootSections, render };
})();

if (typeof document !== "undefined") {
  const nav = document.getElementById("settings-tabs");
  const panes = document.getElementById("settings-scroll");
  if (nav && panes) SettingsMap.render(document, nav, panes);
}
