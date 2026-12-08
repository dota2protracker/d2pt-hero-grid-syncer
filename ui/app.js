(function () {
  const tauri = window.__TAURI__;
  const isTauri = Boolean(tauri && tauri.core && tauri.core.invoke);

  let bootstrap = null;
  let syncing = false;
  let toastTimer = null;

  const $ = (id) => document.getElementById(id);

  function invoke(cmd, args = {}) {
    if (!isTauri) {
      return mockInvoke(cmd, args);
    }
    return tauri.core.invoke(cmd, args);
  }

  function showToast(message, kind = "ok") {
    const el = $("toast-banner");
    el.textContent = message;
    el.className = `toast ${kind}`;
    void el.offsetWidth;
    clearTimeout(toastTimer);
    toastTimer = setTimeout(() => {
      el.classList.add("hidden");
    }, 5500);
  }

  function formatRelative(iso) {
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return "";
    const mins = Math.round((Date.now() - d.getTime()) / 60000);
    if (mins < 1) return "just now";
    if (mins < 60) return `${mins} min ago`;
    const hrs = Math.round(mins / 60);
    if (hrs < 24) return `${hrs} h ago`;
    return d.toLocaleDateString();
  }

  function formatTime(iso) {
    if (!iso) return "Never";
    const d = new Date(iso);
    if (Number.isNaN(d.getTime())) return iso;
    return d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", second: "2-digit" });
  }

  function escapeHtml(str) {
    return String(str ?? "")
      .replaceAll("&", "&amp;")
      .replaceAll("<", "&lt;")
      .replaceAll(">", "&gt;")
      .replaceAll('"', "&quot;");
  }

  async function refreshAll() {
    try {
      bootstrap = await invoke("get_bootstrap_state");
      await applyFirstRunDefaults();
      render();
    } catch (err) {
      showToast(`Failed to load app state: ${err}`, "error");
    }
  }

  // Recommended starting point, applied once per install so a fresh user can
  // just press Sync now: pick the last-used Steam account and add D2PT Classic.
  // Each default is applied only once, so removing it later sticks.
  // Also turns off extra presets if a config has more than one active.
  async function applyFirstRunDefaults() {
    const { config, discovery, presets } = bootstrap;
    const store = window.localStorage;
    const next = structuredClone(config);
    let changed = false;

    const profiles = discovery ? discovery.profiles : [];
    if (!store.getItem("d2pt.default.profile") && profiles.length) {
      if (!(next.selected_profiles || []).length) {
        const pick = profiles.find((p) => p.most_recent) || profiles[0];
        next.selected_profiles = [pick.steam3_id];
        changed = true;
      }
      store.setItem("d2pt.default.profile", "1");
    }

    if (enforceSinglePreset(next, presets || [])) changed = true;

    if (changed) {
      try {
        bootstrap.config = await invoke("save_config", { nextConfig: next });
      } catch (err) {
        showToast(`Could not save settings: ${err}`, "error");
      }
    }

    if (!store.getItem("d2pt.default.source") && (presets || []).length) {
      if (!(bootstrap.config.sources || []).length) {
        const preset = presets[0];
        try {
          bootstrap.config = await invoke("add_source", {
            input: { label: preset.label, url: preset.url, target_profiles: [] },
          });
        } catch (err) {
          showToast(`Could not add ${preset.label}: ${err}`, "error");
          return;
        }
      }
      store.setItem("d2pt.default.source", "1");
    }
  }

  function formatDisplayUrl(rawUrl) {
    try {
      const parsed = new URL(rawUrl);
      const prefix = "/meta-hero-grids/sync/";
      if (parsed.pathname.startsWith(prefix)) {
        const rest = parsed.pathname.slice(prefix.length);
        if (!rest.startsWith("preset/") && rest.endsWith(".json")) {
          const token = rest.slice(0, -".json".length);
          if (token.length >= 12) {
            return `${parsed.origin}${prefix}${token.slice(0, 4)}…${token.slice(-4)}.json`;
          }
        }
      }
    } catch {
      // Keep raw string if URL parsing fails
    }
    return rawUrl;
  }

  function render() {
    if (!bootstrap) return;
    const { config, state, presets, discovery, discovery_error, dota_running, app_version } = bootstrap;

    $("app-version").textContent = `v${app_version}`;
    $("channel-pill").textContent = config.update_channel || "beta";

    const dotaPill = $("dota-status-pill");
    const forceBtn = $("btn-force-sync");
    const deferring = dota_running && config.defer_while_dota_running;
    if (dota_running) {
      dotaPill.querySelector("span").textContent = deferring
        ? "Dota 2 running, writes wait until it closes"
        : "Dota 2 running";
      dotaPill.className = "status status-warn";
    } else {
      dotaPill.querySelector("span").textContent = "Dota 2 closed";
      dotaPill.className = "status status-ok";
    }
    forceBtn.classList.toggle("hidden", !deferring);

    renderSyncSummary(config, state);
    renderSyncReadiness(discovery ? discovery.profiles : [], config, state);

    // Steam root & profiles
    const rootEl = $("steam-root-path");
    const errEl = $("steam-error");
    if (discovery) {
      rootEl.textContent = discovery.steam_root;
      rootEl.title = discovery.steam_root;
      errEl.classList.add("hidden");
    } else {
      rootEl.textContent = "Not detected";
      errEl.textContent = discovery_error || "Couldn't find Steam. Open Advanced options › Steam folder and choose your Steam install folder.";
      errEl.classList.remove("hidden");
    }

    const focusId = document.activeElement && document.activeElement.id;
    renderProfiles(discovery ? discovery.profiles : [], config, state);
    renderBackups(discovery ? discovery.profiles : []);
    renderPresets(presets || [], config);
    renderSources(config, state, presets || []);
    // Menus are re-rendered after every change; keep keyboard focus in place.
    if (focusId && !document.activeElement?.id) document.getElementById(focusId)?.focus();
    renderSettings(config);
    renderActivity(state.history || []);
  }

  function renderSyncSummary(config, state) {
    const times = Object.values(state.profiles || {})
      .map((p) => p.last_synced_at)
      .filter(Boolean)
      .sort();
    const last = times[times.length - 1];
    const interval = Number(config.sync_interval_minutes ?? 30);
    const auto = interval > 0
      ? `checks every ${interval >= 60 ? `${interval / 60} h` : `${interval} min`}`
      : "manual sync only";
    const el = $("sync-summary");
    el.textContent = last ? `Last synced ${formatRelative(last)}, ${auto}` : `Not synced yet, ${auto}`;
    el.title = last ? new Date(last).toLocaleString() : "";
  }

  function renderSyncReadiness(profiles, config, state) {
    const selected = new Set(config.selected_profiles || []);
    const hasProfile = profiles.some((p) => selected.has(p.steam3_id));
    const active = (config.sources || []).filter((s) => s.enabled);

    const summary = $("grids-summary");
    if (!active.length) {
      summary.innerHTML = `<span class="muted">None selected</span>`;
      summary.title = "";
    } else {
      const names = active.map((s) => s.label).join(", ");
      const rts = active.map((s) => (state.sources || {})[s.id] || {});
      const patch = rts.find((rt) => rt.last_patch)?.last_patch;
      const failed = rts.filter((rt) => rt.last_error);
      summary.innerHTML =
        escapeHtml(names) +
        (patch ? `<span class="chip chip-meta">${escapeHtml(patch)}</span>` : "") +
        (failed.length ? `<span class="chip chip-error">Fetch failed</span>` : "");
      summary.title = failed.length ? failed.map((rt) => rt.last_error).join("\n") : names;
    }

    const btn = $("btn-sync-now");
    if (!syncing) {
      btn.disabled = !hasProfile || !active.length;
      $("sync-btn-label").textContent = !hasProfile
        ? "Pick an account first"
        : !active.length
          ? "Add a grid first"
          : "Sync now";
    }
  }

  function presetSource(config, preset) {
    return (config.sources || []).find((s) => s.url === preset.url);
  }

  // Only one D2PT preset may be active at a time. Turning a preset off (rather than
  // removing it) keeps its cache; the next sync drops its tabs from Dota.
  function enforceSinglePreset(cfg, presets, keepId) {
    const presetUrls = new Set(presets.map((p) => p.url));
    const active = (cfg.sources || []).filter((s) => s.enabled && presetUrls.has(s.url));
    const keep = keepId || active[0]?.id;
    let changed = false;
    for (const s of active) {
      if (s.id !== keep) {
        s.enabled = false;
        changed = true;
      }
    }
    return changed;
  }

  // Grids menu, part 1: D2PT presets as a single-choice list. "None" appears only
  // when there is a pasted grid to sync instead.
  function renderPresets(presets, config) {
    const container = $("presets-list");
    const hasCustom = (config.sources || []).some((s) => !presets.some((p) => p.url === s.url));
    const anyOn = presets.some((p) => presetSource(config, p)?.enabled);

    const rows = presets.map((preset) => {
      const src = presetSource(config, preset);
      const id = `preset-${preset.slug}`;
      return `
        <label class="menu-item" for="${escapeHtml(id)}">
          <input id="${escapeHtml(id)}" type="radio" name="preset" data-action="pick-preset" data-slug="${escapeHtml(preset.slug)}" ${src?.enabled ? "checked" : ""} />
          <span class="menu-text">
            <strong>${escapeHtml(preset.label)}</strong>
            ${preset.description ? `<small>${escapeHtml(preset.description)}</small>` : ""}
          </span>
        </label>
      `;
    });
    if (hasCustom) {
      rows.push(`
        <label class="menu-item" for="preset-none">
          <input id="preset-none" type="radio" name="preset" data-action="pick-preset" data-slug="" ${anyOn ? "" : "checked"} />
          <span class="menu-text"><strong>No preset</strong><small>Sync only your own grids.</small></span>
        </label>
      `);
    }
    container.innerHTML = rows.join("");
  }

  // Step 1: summary + account menu.
  function renderProfiles(profiles, config, state) {
    const container = $("profiles-list");
    const selectedSet = new Set(config.selected_profiles || []);
    const nameOf = (p) => p.persona_name || p.account_name || `Steam account ${p.steam3_id}`;
    const chosen = profiles.filter((p) => selectedSet.has(p.steam3_id));

    const summary = $("profiles-summary");
    if (!profiles.length) {
      summary.innerHTML = `<span class="muted">No Steam accounts found</span>`;
    } else if (!chosen.length) {
      summary.innerHTML = `<span class="muted">No account selected</span>`;
    } else {
      const more = chosen.length > 1 ? ` <span class="muted">+ ${chosen.length - 1} more</span>` : "";
      summary.innerHTML = escapeHtml(nameOf(chosen[0])) + more;
    }
    summary.title = chosen.map(nameOf).join(", ");
    $("btn-choose-profiles").disabled = !profiles.length;

    if (!profiles.length) {
      container.innerHTML = `<div class="menu-empty">No Steam accounts found. Log in to Dota 2 once on this PC, then rescan under Advanced options.</div>`;
      return;
    }

    container.innerHTML = profiles
      .map((p) => {
        const checked = selectedSet.has(p.steam3_id);
        const rt = (state.profiles || {})[p.steam3_id] || {};
        const displayName = nameOf(p);
        const sub = [];
        if (p.account_name && p.account_name !== displayName) sub.push(p.account_name);
        sub.push(rt.last_synced_at ? `synced ${formatRelative(rt.last_synced_at)}` : "never synced");
        const chips = [];
        if (p.most_recent) chips.push(`<span class="chip chip-teal">Last used</span>`);
        if (rt.pending_while_dota_running) chips.push(`<span class="chip chip-warn">Waiting</span>`);
        if (rt.last_error) chips.push(`<span class="chip chip-error" title="${escapeHtml(rt.last_error)}">Failed</span>`);
        const inputId = `profile-${p.steam3_id}`;

        return `
          <label class="menu-item" for="${escapeHtml(inputId)}">
            <input id="${escapeHtml(inputId)}" type="checkbox" data-action="toggle-profile" data-profile="${escapeHtml(p.steam3_id)}" ${checked ? "checked" : ""} />
            <span class="menu-text">
              <strong>${escapeHtml(displayName)}</strong>
              <small>${escapeHtml(sub.join(", "))}</small>
            </span>
            <span class="menu-side">${chips.join("")}</span>
          </label>
        `;
      })
      .join("");
  }

  // Advanced > Steam & backups
  function renderBackups(profiles) {
    const container = $("backups-list");
    const withBackups = profiles.filter((p) => p.backup_count > 0);
    if (!withBackups.length) {
      container.innerHTML = `<div class="menu-empty">No backups yet. One is made the first time grids are written.</div>`;
      return;
    }
    container.innerHTML = withBackups
      .map((p) => {
        const name = p.persona_name || p.account_name || `Steam account ${p.steam3_id}`;
        return `
          <div class="backup-row">
            <span>${escapeHtml(name)}<small>${p.backup_count} ${p.backup_count === 1 ? "backup" : "backups"}</small></span>
            <button class="btn btn-sm" data-action="restore-backup" data-confirm="Restore latest?" data-profile="${escapeHtml(p.steam3_id)}" title="Put back the grid file from before the last sync">Restore latest</button>
          </div>
        `;
      })
      .join("");
  }

  // Grids menu, part 2: Sync URLs the user pasted (anything that isn't a preset).
  function renderSources(config, state, presets) {
    const presetUrls = new Set(presets.map((p) => p.url));
    const custom = (config.sources || []).filter((s) => !presetUrls.has(s.url));
    $("custom-sources-block").classList.toggle("hidden", !custom.length);

    $("sources-list").innerHTML = custom
      .map((s) => {
        const rt = (state.sources || {})[s.id] || {};
        const inputId = `source-${s.id}`;
        const errLine = rt.last_error ? `<div class="inline-alert alert-error">${escapeHtml(rt.last_error)}</div>` : "";
        return `
          <label class="menu-item" for="${escapeHtml(inputId)}">
            <input id="${escapeHtml(inputId)}" type="checkbox" data-action="toggle-source" data-source="${escapeHtml(s.id)}" ${s.enabled ? "checked" : ""} />
            <span class="menu-text">
              <strong>${escapeHtml(s.label)}</strong>
              <small class="mono" title="${escapeHtml(formatDisplayUrl(s.url))}">${escapeHtml(formatDisplayUrl(s.url))}</small>
            </span>
            <span class="menu-side">
              <button type="button" class="btn btn-sm btn-quiet danger" data-action="remove-source" data-confirm="Remove?" data-source="${escapeHtml(s.id)}" aria-label="Remove ${escapeHtml(s.label)}">Remove</button>
            </span>
          </label>
          ${errLine}
        `;
      })
      .join("");
  }

  function renderSettings(config) {
    $("select-sync-mode").value = config.sync_mode || "managed_merge";
    $("select-interval").value = String(config.sync_interval_minutes ?? 30);
    $("select-channel").value = config.update_channel || "beta";
    $("toggle-defer-dota").checked = Boolean(config.defer_while_dota_running);
    $("toggle-autostart").checked = Boolean(config.launch_on_startup);
    $("toggle-custom-hosts").checked = Boolean(config.allow_custom_hosts);
  }

  function renderActivity(history) {
    $("log-count").textContent = String(history.length);
    const container = $("activity-list");
    if (!history.length) {
      container.innerHTML = `<div class="empty-state">Nothing here yet. Syncs, skips and errors show up here.</div>`;
      return;
    }
    container.innerHTML = history
      .map(
        (entry) => `
        <div class="log-row ${escapeHtml(entry.level)}">
          <span class="log-time">${formatTime(entry.timestamp)}</span>
          <span>${escapeHtml(entry.message)}</span>
        </div>
      `
      )
      .join("");
  }

  async function persistConfig(mutator) {
    if (!bootstrap) return;
    const next = structuredClone(bootstrap.config);
    mutator(next);
    try {
      bootstrap.config = await invoke("save_config", { nextConfig: next });
      render();
    } catch (err) {
      showToast(`Could not save settings: ${err}`, "error");
      await refreshAll();
    }
  }

  async function triggerSync(force = false) {
    if (syncing) return;
    syncing = true;
    $("btn-sync-now").disabled = true;
    $("btn-force-sync").disabled = true;
    $("btn-sync-now").classList.add("is-syncing");
    $("sync-btn-label").textContent = "Syncing…";

    try {
      const report = await invoke("run_sync_now", { force, bypassEtag: false });
      const written = report.profiles.filter((p) => p.status === "written").length;
      const deferred = report.profiles.filter((p) => p.status === "deferred_dota_running").length;
      const errors =
        report.sources.filter((s) => s.status === "error").length +
        report.profiles.filter((p) => p.status === "error").length;

      if (errors > 0) {
        showToast(`Sync finished with ${errors} ${errors === 1 ? "error" : "errors"}. See the Activity tab.`, "error");
      } else if (deferred > 0) {
        showToast(`Dota 2 is running. ${deferred} ${deferred === 1 ? "profile" : "profiles"} will be written when it closes.`, "warn");
      } else if (written > 0) {
        showToast(`Synced ${written} Steam ${written === 1 ? "profile" : "profiles"}.`, "ok");
      } else {
        showToast("Already up to date.", "ok");
      }
      await refreshAll();
    } catch (err) {
      showToast(`Sync failed: ${err}`, "error");
    } finally {
      syncing = false;
      $("btn-force-sync").disabled = false;
      $("btn-sync-now").classList.remove("is-syncing");
      render();
    }
  }

  // Event bindings
  $("btn-sync-now").addEventListener("click", () => triggerSync(false));
  $("btn-force-sync").addEventListener("click", () => triggerSync(true));

  $("btn-rescan-steam").addEventListener("click", async () => {
    try {
      await invoke("discover_steam", {
        steamRootOverride: bootstrap?.config?.steam_root_override || null,
      });
      await refreshAll();
      showToast("Rescanned Steam profiles.", "ok");
    } catch (err) {
      showToast(`Steam scan failed: ${err}`, "error");
    }
  });

  $("btn-browse-steam").addEventListener("click", async () => {
    if (!isTauri || !tauri.dialog) {
      showToast("Folder picker is available inside the desktop app.", "warn");
      return;
    }
    try {
      const selected = await tauri.dialog.open({
        directory: true,
        multiple: false,
        title: "Select your Steam installation folder",
      });
      if (!selected) return;
      await invoke("discover_steam", { steamRootOverride: selected });
      await refreshAll();
      showToast("Updated Steam folder.", "ok");
    } catch (err) {
      showToast(`Invalid Steam folder: ${err}`, "error");
    }
  });

  $("add-source-form").addEventListener("submit", async (e) => {
    e.preventDefault();
    const urlInput = $("input-source-url");
    const url = urlInput.value.trim();
    if (!url) return;

    try {
      bootstrap.config = await invoke("add_source", {
        input: { label: "", url, target_profiles: [] },
      });
      urlInput.value = "";
      render();
      showToast("Grid added. Press Sync now to fetch it.", "ok");
    } catch (err) {
      showToast(`${err}`, "error");
    }
  });

  async function pickPreset(slug) {
    if (!bootstrap) return;
    const presets = bootstrap.presets || [];
    const preset = presets.find((p) => p.slug === slug);
    try {
      let keepId = null;
      if (preset) {
        let src = presetSource(bootstrap.config, preset);
        if (!src) {
          bootstrap.config = await invoke("add_source", {
            input: { label: preset.label, url: preset.url, target_profiles: [] },
          });
          src = presetSource(bootstrap.config, preset);
        }
        keepId = src?.id;
      }
      const next = structuredClone(bootstrap.config);
      const target = next.sources.find((s) => s.id === keepId);
      if (target) target.enabled = true;
      const presetUrls = new Set(presets.map((p) => p.url));
      for (const s of next.sources) {
        if (presetUrls.has(s.url) && s.id !== keepId) s.enabled = false;
      }
      bootstrap.config = await invoke("save_config", { nextConfig: next });
    } catch (err) {
      showToast(`${err}`, "error");
    }
    render();
    document.getElementById(`preset-${slug || "none"}`)?.focus();
  }

  // Delegated list events  // Delegated list events
  document.addEventListener("change", (e) => {
    const el = e.target;
    if (!(el instanceof HTMLInputElement)) return;
    const action = el.dataset.action;

    if (action === "toggle-profile") {
      const id = el.dataset.profile;
      persistConfig((cfg) => {
        const set = new Set(cfg.selected_profiles || []);
        if (el.checked) set.add(id);
        else set.delete(id);
        cfg.selected_profiles = [...set];
      });
    } else if (action === "pick-preset") {
      pickPreset(el.dataset.slug);
    } else if (action === "toggle-source") {
      const id = el.dataset.source;
      persistConfig((cfg) => {
        const src = (cfg.sources || []).find((s) => s.id === id);
        if (src) src.enabled = el.checked;
      });
    }
  });

  document.addEventListener("click", async (e) => {
    const btn = e.target.closest("button[data-action]");
    if (!btn) return;
    const action = btn.dataset.action;

    // Two-step confirm for destructive actions: first click arms, second click runs.
    // Buttons inside a <label> menu row must not also toggle the row's checkbox.
    e.preventDefault();

    if (btn.dataset.confirm && !btn.classList.contains("confirming")) {
      btn.dataset.label = btn.textContent;
      btn.textContent = btn.dataset.confirm;
      btn.classList.add("confirming");
      setTimeout(() => {
        if (!btn.isConnected) return;
        btn.classList.remove("confirming");
        btn.textContent = btn.dataset.label;
      }, 3000);
      return;
    }

    if (action === "remove-source") {
      const sourceId = btn.dataset.source;
      try {
        bootstrap.config = await invoke("remove_source", { sourceId });
        render();
        showToast("Grid removed.", "ok");
      } catch (err) {
        showToast(`Failed to remove source: ${err}`, "error");
      }
    } else if (action === "restore-backup") {
      const profileId = btn.dataset.profile;
      try {
        const restored = await invoke("restore_profile_backup", {
          steam3Id: profileId,
          filename: null,
        });
        await refreshAll();
        showToast(`Restored ${restored.filename}.`, "ok");
      } catch (err) {
        showToast(`Restore failed: ${err}`, "error");
      }
    }
  });

  // Settings listeners
  $("select-sync-mode").addEventListener("change", (e) =>
    persistConfig((cfg) => (cfg.sync_mode = e.target.value))
  );
  $("select-interval").addEventListener("change", (e) =>
    persistConfig((cfg) => (cfg.sync_interval_minutes = Number(e.target.value)))
  );
  $("select-channel").addEventListener("change", (e) =>
    persistConfig((cfg) => (cfg.update_channel = e.target.value))
  );
  $("toggle-defer-dota").addEventListener("change", (e) =>
    persistConfig((cfg) => (cfg.defer_while_dota_running = e.target.checked))
  );
  $("toggle-autostart").addEventListener("change", (e) =>
    persistConfig((cfg) => (cfg.launch_on_startup = e.target.checked))
  );
  $("toggle-custom-hosts").addEventListener("change", (e) =>
    persistConfig((cfg) => (cfg.allow_custom_hosts = e.target.checked))
  );

  // Updates
  $("btn-check-updates").addEventListener("click", async () => {
    const statusEl = $("update-status-text");
    const installBtn = $("btn-install-update");
    statusEl.textContent = "Checking…";
    installBtn.classList.add("hidden");
    try {
      const res = await invoke("check_for_updates");
      statusEl.textContent = res.message;
      if (res.available) {
        installBtn.classList.remove("hidden");
      }
    } catch (err) {
      statusEl.textContent = `Update check failed: ${err}`;
    }
  });

  $("btn-install-update").addEventListener("click", async () => {
    try {
      showToast("Downloading the update…", "ok");
      await invoke("install_update");
    } catch (err) {
      showToast(`Update install failed: ${err}`, "error");
    }
  });

  // Advanced tabs
  function showTab(name) {
    document.querySelectorAll(".tab-btn").forEach((b) => {
      const on = b.dataset.tab === name;
      b.classList.toggle("active", on);
      b.setAttribute("aria-selected", String(on));
    });
    document.querySelectorAll(".tab-pane").forEach((p) => p.classList.toggle("active", p.id === `tab-${name}`));
  }

  document.querySelectorAll(".tab-btn").forEach((tabBtn) => {
    tabBtn.addEventListener("click", () => showTab(tabBtn.dataset.tab));
  });

  // Dropdown menus for step 1 (accounts) and step 2 (grids)
  function setMenu(picker, open) {
    const toggle = picker.querySelector(".picker-toggle");
    const menu = picker.querySelector(".menu");
    toggle.setAttribute("aria-expanded", String(open));
    menu.classList.toggle("hidden", !open);
  }

  function closeMenus(except) {
    document.querySelectorAll(".picker").forEach((p) => {
      if (p !== except) setMenu(p, false);
    });
  }

  document.querySelectorAll(".picker").forEach((picker) => {
    const toggle = picker.querySelector(".picker-toggle");
    toggle.addEventListener("click", () => {
      const open = toggle.getAttribute("aria-expanded") !== "true";
      closeMenus(picker);
      setMenu(picker, open);
      if (open) picker.querySelector(".menu input")?.focus();
    });
  });

  document.addEventListener("pointerdown", (e) => {
    if (!e.target.closest(".picker")) closeMenus();
  });

  document.addEventListener("keydown", (e) => {
    if (e.key !== "Escape") return;
    const open = document.querySelector('.picker-toggle[aria-expanded="true"]');
    if (!open) return;
    closeMenus();
    open.focus();
  });

  // Live Tauri events from background scheduler / tray
  if (isTauri && tauri.event && tauri.event.listen) {
    tauri.event.listen("sync-completed", () => refreshAll());
    tauri.event.listen("sync-error", (ev) => {
      showToast(`Background sync error: ${ev.payload}`, "error");
      refreshAll();
    });
  }

  // Fallback mock mode when viewing ui/index.html directly in a browser.
  // Starts like a fresh install so first-run defaults can be previewed.
  const mock = (() => {
    const ago = (m) => new Date(Date.now() - m * 60000).toISOString();
    return {
      app_version: "0.1.0-beta.1",
      dota_running: false,
      updater_configured: false,
      presets: [
        {
          slug: "d2pt-classic",
          label: "D2PT Classic",
          description: "Default Dota2ProTracker meta hero grid grouped by role.",
          url: "https://dota2protracker.com/meta-hero-grids/sync/preset/d2pt-classic.json",
        },
        {
          slug: "role-tier-list",
          label: "Role Tier List",
          description: "Heroes organized by role and current D2PT tier.",
          url: "https://dota2protracker.com/meta-hero-grids/sync/preset/role-tier-list.json",
        },
        {
          slug: "pro-meta",
          label: "Pro Meta",
          description: "Top contested heroes from recent professional matches.",
          url: "https://dota2protracker.com/meta-hero-grids/sync/preset/pro-meta.json",
        },
      ],
      discovery: {
        steam_root: "C:\\Program Files (x86)\\Steam (browser preview)",
        detected_automatically: true,
        profiles: [
          {
            steam3_id: "42881877",
            persona_name: "Demo Player",
            account_name: "demo_acc",
            most_recent: true,
            existing_config_names: ["D2PT Classic"],
            backup_count: 1,
          },
          {
            steam3_id: "11930475",
            persona_name: "Smurf Account With A Fairly Long Name",
            account_name: "smurf_acc",
            most_recent: false,
            existing_config_names: [],
            backup_count: 0,
          },
        ],
      },
      config: {
        selected_profiles: [],
        sources: [],
        sync_mode: "managed_merge",
        sync_interval_minutes: 30,
        defer_while_dota_running: true,
        launch_on_startup: false,
        allow_custom_hosts: false,
        update_channel: "beta",
      },
      state: {
        sources: {},
        profiles: {},
        history: [
          { timestamp: ago(64), level: "info", message: "App started." },
        ],
      },
    };
  })();

  function mockInvoke(cmd, args) {
    const clone = (v) => structuredClone(v);
    switch (cmd) {
      case "get_bootstrap_state":
        return Promise.resolve(clone(mock));
      case "save_config":
        mock.config = clone(args.nextConfig);
        return Promise.resolve(clone(mock.config));
      case "add_source": {
        const { label, url } = args.input;
        mock.config.sources.push({
          id: `mock-${Date.now()}`,
          label: label || "My grid",
          url,
          enabled: true,
          target_profiles: [],
        });
        return Promise.resolve(clone(mock.config));
      }
      case "remove_source":
        mock.config.sources = mock.config.sources.filter((s) => s.id !== args.sourceId);
        return Promise.resolve(clone(mock.config));
      case "run_sync_now":
        return new Promise((resolve) =>
          setTimeout(() => {
            const now = new Date().toISOString();
            for (const id of mock.config.selected_profiles) mock.state.profiles[id] = { last_synced_at: now };
            for (const s of mock.config.sources.filter((x) => x.enabled)) {
              mock.state.sources[s.id] = { last_checked_at: now, last_updated_at: now, last_patch: "7.42a", cached_configs: [1, 2, 3, 4, 5] };
            }
            mock.state.history.unshift({ timestamp: now, level: "success", message: "Wrote 5 grids (preview)." });
            resolve({
              sources: [],
              profiles: mock.config.selected_profiles.map(() => ({ status: "written" })),
            });
          }, 1200)
        );
      default:
        return Promise.reject("Run inside Tauri desktop app to execute commands.");
    }
  }

  refreshAll();
})();
