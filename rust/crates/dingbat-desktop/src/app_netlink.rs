//! dingbat.nim lines 1926-2125: Network link. The Link Cable window's
//! same-machine and Host/Join tabs, and the per-iteration servicing of a
//! pairing or a link that is up (frontend/link_cable.nim does the sockets).
//!
//! PORT: a pairing or a link owns the app's GBA core (rust/DESKTOP_SPLIT.md
//! rules 3-4): the link_cable procs that start or end one take the slot
//! `&mut app.gba_emu`, and reads go through `gba_emu!(app)`.
use super::*;

/// How long a linked frame may wait on the peer per loop iteration (half a
/// 60 Hz frame).
pub const LINK_FRAME_BUDGET_MS: isize = 8;

pub fn link_ready(app: &mut App) -> bool {
    app.emu_kind == ekGBA && gba_emu!(app).is_some()
}

/// Drop the link: BYE to the peer, close the socket, swap back the no-cable
/// SIO driver so the game sees a clean unplug. `why` (empty for the user's
/// Disconnect) is shown as "Link ended: ...". A core left mid-frame finishes
/// that frame single-player: states assume a frame boundary and
/// link_mid_frame no longer holds them back. (Nim default: why = "".)
pub fn teardown_netlink(app: &mut App, why: &str) {
    let torn = app.netlink.is_some() && gba::mid_frame_net_link(app.netlink.as_ref().unwrap());
    teardown(&mut app.link, &mut app.gba_emu, &mut app.netlink, why);
    if torn {
        if let Some(g) = gba_emu!(app) {
            gba::run_until_frame(g);
            note_gba_frame(app);
        }
    }
}

/// Bind a new link to the app; drops rewind history, which would desync.
pub fn linked_now(app: &mut App, nl: Option<NetLink>) -> bool {
    if nl.is_none() {
        return false;
    }
    app.netlink = nl;
    app.rewind.clear();
    app.rewinding = false;
    true
}

/// `--listen PORT` hosts (unit 0), `--connect HOST:PORT` joins (unit 1), as
/// the Link Cable window's Advanced does, with the window open. The loop
/// services the wait (service_link_setup); the game runs single-player
/// until a peer pairs.
pub fn establish_netlink(app: &mut App, listen_port: isize, connect_to: &str, delay_ms: isize) {
    app.link.delay_ms = delay_ms;
    let ready = link_ready(app);
    if start_cli(&mut app.link, listen_port, connect_to, ready) {
        app.link_window = true;
        app.link_tab = ltNetwork;
        app.link_tab_pick = true;
    }
}

pub fn link_cancel_setup(app: &mut App) {
    cancel_setup(&mut app.link, &mut app.gba_emu);
}

pub fn link_auto_stop(app: &mut App) {
    auto_stop(&mut app.link, &mut app.gba_emu);
}

/// Per iteration: poll the pending accept/connect so the UI never blocks
/// while waiting for a peer; a paired socket becomes app.netlink.
pub fn service_link_setup(app: &mut App) {
    if app.netlink.is_some() {
        return;
    }
    let ready = link_ready(app);
    let rom_path = current_rom_path(app);
    let gba = if ready { Some(&mut app.gba_emu) } else { None };
    let nl = service_setup(&mut app.link, gba, &rom_path, link_now_ms());
    let _ = linked_now(app, nl);
}

/// Linked and paused: keep reading the socket so the peer's BYE or loss is
/// seen, and send our pause (CLOCK's paused bit: its stall clock stops, the
/// link stays up).
pub fn service_netlink(app: &mut App) {
    if app.netlink.is_none() {
        return;
    }
    let paused = app.paused;
    let r = (|| -> Result<(), NetLinkError> {
        let nl = app.netlink.as_mut().unwrap();
        gba::set_paused_net_link(nl, paused)?;
        if paused {
            gba::idle_net_link(nl)?;
        }
        Ok(())
    })();
    if let Err(e) = r {
        println!("NETLINK: link lost: {} — continuing single-player", e.msg);
        teardown_netlink(app, &e.msg);
        return;
    }
    if gba::peer_done(app.netlink.as_ref().unwrap()) {
        println!("NETLINK: peer disconnected — continuing single-player");
        teardown_netlink(app, "your friend disconnected");
    }
}

/// The linked core stopped inside a frame, parked on the peer: states wait.
pub fn link_mid_frame(app: &mut App) -> bool {
    app.netlink.is_some() && gba::mid_frame_net_link(app.netlink.as_ref().unwrap())
}

/// A same-machine or Host/Join link that is up, on either of their tabs.
pub fn render_netlink_linked(app: &mut App) {
    igText("Paired successfully");
    igText(&app.link.status);
    let nl = app.netlink.as_ref().unwrap();
    if gba::peer_paused(nl) {
        igText("Your friend has paused.");
    } else if gba::stalled(nl) {
        igText("Waiting for your friend...");
    }
    igText("Rewind, turbo and save-state load are paused while linked.");
    if igButton("Disconnect", ImVec2 { x: 0.0, y: 0.0 }) {
        teardown_netlink(app, "");
    }
}

/// Another dingbat window on this computer: pairs by itself while this
/// tab shows (update_link_auto).
pub fn render_link_local(app: &mut App) {
    if !link_ready(app) {
        igTextWrapped("Load a GBA game to link two dingbat windows on this computer.");
        return;
    }
    if app.link.auto {
        // An animated ellipsis so it's visibly working
        let dots = 1 + ((get_ticks() / 400) % 3) as usize;
        igText(&format!("Waiting for another window{}", ".".repeat(dots)));
    } else {
        igTextWrapped("Open this tab in another dingbat window to link the two.");
    }
    // load_rom fails on a ROM file another window has open (game_lock.nim)
    igTextWrapped(LINK_SAME_MACHINE_HINT);
}

/// Host or join by address over TCP (GBA, desktop to desktop).
pub fn render_link_network(app: &mut App) {
    if !link_ready(app) {
        igTextWrapped("Load a GBA game to host or join a link with another dingbat.");
        return;
    }
    match app.link.setup {
        lsListening => {
            igText(&format!("Hosting on port {}", app.link.port));
            igText("Waiting for a friend to join...");
            igText(&format!("They pick Join and enter  your-ip : {}", app.link.port));
            if igButton("Cancel", ImVec2 { x: 0.0, y: 0.0 }) {
                link_cancel_setup(app);
            }
            return;
        }
        lsConnecting => {
            igText(&format!("Connecting to {}:{}...", join_host(&app.link), app.link.port));
            if igButton("Cancel", ImVec2 { x: 0.0, y: 0.0 }) {
                link_cancel_setup(app);
            }
            return;
        }
        lsHandshake => {
            igText("Connected. Waiting for your friend's game to answer");
            igText(&format!("(up to {} s)...", (app.link.hello_timeout_ms / 1000) as i32));
            if igButton("Cancel", ImVec2 { x: 0.0, y: 0.0 }) {
                link_cancel_setup(app);
            }
            return;
        }
        lsNone => {}
    }
    igTextWrapped(
        &("Link with another dingbat by address: one hosts, the other ".to_string()
            + "joins. The host's port must be reachable."),
    );
    igSetNextItemWidth(ui_px(120.0));
    let _ = igInputInt("Port", &mut app.link.port, 1, 100, 0);
    igSeparator();
    igTextWrapped("To host, share your address and port with a friend:");
    if igButton("Host game", ImVec2 { x: 0.0, y: 0.0 }) {
        link_cancel_setup(app);
        let ready = link_ready(app);
        start_host(&mut app.link, ready);
    }
    igSeparator();
    igText("To join, enter the host's address:");
    igSetNextItemWidth(ui_px(200.0));
    let _ = igInputTextWithHint("##link_host", "127.0.0.1", &mut app.link.host_buf, 0, None,
                                std::ptr::null_mut());
    igSameLine(0.0, -1.0);
    if igButton("Join game", ImVec2 { x: 0.0, y: 0.0 }) {
        link_cancel_setup(app);
        let ready = link_ready(app);
        start_join(&mut app.link, ready);
    }
}

/// Three tabs, one cable at a time: Online, this computer, by address.
pub fn render_link_window(app: &mut App) {
    if !app.link_window {
        return;
    }
    // Fixed width, height fitted to the tab showing every frame (y = 0), so a
    // taller tab never scrolls
    igSetNextWindowSize(ImVec2 { x: ui_px(380.0), y: 0.0 }, ImGuiCond_Always as i32);
    if igBegin("Link Cable", Some(&mut app.link_window), ImGuiWindowFlags_NoCollapse as i32) {
        let online_busy = app.online.is_some() && active(app.online.as_ref().unwrap());
        if igBeginTabBar("##link_tabs", 0) {
            for &tab in LinkTab::ALL {
                let label = match tab {
                    ltOnline => "Online",
                    ltLocal => "This computer",
                    ltNetwork => "Over the network",
                };
                let flags = if app.link_tab_pick && tab == app.link_tab {
                    ImGuiTabItemFlags_SetSelected as i32
                } else {
                    0
                };
                if igBeginTabItem(label, None, flags) {
                    app.link_tab = tab;
                    match tab {
                        ltOnline => {
                            if app.netlink.is_some() {
                                igTextDisabled("Off while the link cable is in use.");
                            } else {
                                render_online_section(app);
                            }
                        }
                        ltLocal | ltNetwork => {
                            if online_busy {
                                igTextDisabled("Off while linked online.");
                            } else if app.netlink.is_some() {
                                render_netlink_linked(app);
                            } else if tab == ltLocal {
                                render_link_local(app);
                            } else {
                                render_link_network(app);
                            }
                        }
                    }
                    igEndTabItem();
                }
            }
            app.link_tab_pick = false;
            igEndTabBar();
        }
        if app.link.status.len() > 0 && app.netlink.is_none() && app.link_tab != ltOnline {
            igSeparator();
            igTextWrapped(&app.link.status);
        }
    }
    igEnd();
}

/// Same-machine pairing runs only while its tab shows. Leaving a tab, or
/// closing the window, ends the pairing it started; a link that is up
/// stays.
pub fn update_link_auto(app: &mut App) {
    let tab = app.link_tab;
    let linked = app.netlink.is_some() || (app.online.is_some() && active(app.online.as_ref().unwrap()));
    if app.link_window && app.netlink.is_none() && tab != app.link_tab_shown {
        match app.link_tab_shown {
            ltLocal => {
                // stops auto-pairing and re-arms it for the next visit
                let ready = link_ready(app);
                update_auto(&mut app.link, &mut app.gba_emu, false, ready, linked);
            }
            ltNetwork => link_cancel_setup(app),
            ltOnline => {}
        }
    }
    app.link_tab_shown = tab;
    if app.link_window && tab == ltNetwork {
        return; // a Host/Join waits on its own; auto-pairing is off here
    }
    let ready = link_ready(app);
    update_auto(&mut app.link, &mut app.gba_emu, app.link_window && tab == ltLocal, ready, linked);
}
