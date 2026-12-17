//! The desktop app's held input and key routing (held_input.rs), driven with
//! the event sequences that stuck buttons or fired shortcuts in the app: a key
//! released while Cmd/Ctrl is down, while ImGui or a binding capture has the
//! keyboard, or by SDL on a focus loss; the keyboard, two pads and their
//! sticks sharing one input; a fresh core after a load; the trigger's fast
//! forward; a held Tab; and bindings the game could never receive. The traces
//! are the Lean model's (tools/formal/DesktopState/RunInput.lean, bug_* /
//! regress_*).
//!
//!   cargo build --profile testrel -p dingbat-desktop --no-default-features --features test_harness --bin desktop_input_test
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::common::input::*;
use dingbat_desktop::held_input::*;
use dingbat_desktop::pending::*;
use std::collections::HashMap;

// A failed assertion prints and exits 1.
macro_rules! do_assert {
    ($cond:expr) => {
        if !($cond) {
            eprintln!("Error: unhandled exception: `{}`  [AssertionDefect]", stringify!($cond));
            std::process::exit(1);
        }
    };
    ($cond:expr, $msg:expr) => {
        if !($cond) {
            eprintln!("Error: unhandled exception: `{}` {} [AssertionDefect]", stringify!($cond), $msg);
            std::process::exit(1);
        }
    };
}

const KZ: i32 = 122; // bound to A (default bindings)
const KS: i32 = 115; // bound to R, and Cmd/Ctrl+S is Quick Save
const KRIGHT: i32 = 0x4000004F; // bound to RIGHT
const KSHIFT: i32 = 0x400000E1;
const KMOD: i32 = SHORTCUT_KEYS[0]; // Cmd on macOS, Ctrl elsewhere

/// `{...}` of Inputs as held_input's bit mask.
fn set(xs: &[Input]) -> u32 {
    let mut r = 0u32;
    for x in xs {
        r |= input_bit(*x);
    }
    r
}

// The test's state, passed down.
struct T {
    bindings: HashMap<i32, Input>,
    h: HeldInput,
    core: u32,           // what the core has been told is held
    shortcuts: Vec<i32>, // shortcut keys fired
    rewinding: bool,
    captured: Vec<i32>, // releases the binding capture took
}

fn sync(t: &mut T) {
    let (pressed, released) = take_changes(&mut t.h);
    do_assert!((pressed & released) == 0);
    do_assert!((pressed & t.core) == 0 && (released & !t.core) == 0);
    t.core = (t.core | pressed) & !released;
}

fn key(t: &mut T, k: i32, pressed: bool, repeat: bool, modheld: bool, imgui: bool, capturing: bool) {
    let r = route_key(&mut t.h, &t.bindings, k, pressed, repeat, modheld, imgui, capturing, &HashMap::new());
    sync(t);
    match r {
        krShortcut => {
            // The modifier's own press routes here too; the app's shortcut table
            // has no entry for it
            if !SHORTCUT_KEYS.contains(&k) {
                t.shortcuts.push(k);
            }
        }
        krRewind => t.rewinding = pressed,
        krCapture => t.captured.push(k),
        _ => {}
    }
}

// key() with repeat, modheld, imgui and capturing all false
fn k(t: &mut T, k_: i32, pressed: bool) {
    key(t, k_, pressed, false, false, false, false);
}

fn kmod(t: &mut T, k_: i32, pressed: bool) {
    key(t, k_, pressed, false, true, false, false);
}

fn reset_all(t: &mut T) {
    t.h = HeldInput::default();
    t.core = 0;
    t.shortcuts = vec![];
    t.rewinding = false;
    t.captured = vec![];
}

fn main() {
    let bindings: HashMap<i32, Input> = HashMap::from([(KZ, Input::A), (KS, Input::R), (KRIGHT, Input::RIGHT)]);
    let mut t = T {
        bindings: bindings.clone(),
        h: HeldInput::default(),
        core: 0,
        shortcuts: vec![],
        rewinding: false,
        captured: vec![],
    };
    let t = &mut t;

    // -- Finding 6: a game key let go while Cmd/Ctrl is down -----------------------

    // cmd_held_release
    {
        // Hold S (R), touch Cmd, let go of S first: R is released and no Quick Save
        reset_all(t);
        k(t, KS, true);
        do_assert!(t.core == set(&[Input::R]));
        kmod(t, KMOD, true);
        kmod(t, KS, false);
        k(t, KMOD, false);
        do_assert!(t.core == 0, "R stuck after its key was released with Cmd down");
        do_assert!(t.shortcuts.len() == 0, "releasing S with Cmd down fired a shortcut");
    }

    // cmd_s_still_saves_once
    {
        // Cmd+S held long enough to repeat: one Quick Save, on the press
        reset_all(t);
        kmod(t, KMOD, true);
        kmod(t, KS, true);
        do_assert!(t.shortcuts == vec![KS]);
        key(t, KS, true, true, true, false, false);
        kmod(t, KS, false);
        k(t, KMOD, false);
        do_assert!(t.shortcuts == vec![KS], "a key repeat or the release fired it again");
        do_assert!(t.core == 0, "the chorded S pressed R");
    }

    // cmd_tab_away
    {
        // Cmd+Tab away holding Right, S and backquote: SDL releases every held key
        // in scancode order, the modifier last, each release carrying Cmd
        reset_all(t);
        k(t, KRIGHT, true);
        k(t, KS, true);
        k(t, KEY_BACKQUOTE, true);
        do_assert!(t.core == set(&[Input::RIGHT, Input::R]) && t.rewinding);
        kmod(t, KMOD, true);
        for k_ in [KS, KEY_BACKQUOTE, KRIGHT] {
            // s(22) grave(53) right(79)
            kmod(t, k_, false);
        }
        k(t, KMOD, false);
        do_assert!(t.core == 0, "a key released on focus loss stayed held");
        do_assert!(!t.rewinding, "rewind stayed on after a focus loss");
        do_assert!(t.shortcuts.len() == 0, "focus loss fired a shortcut");
    }

    // rewind_release_with_cmd
    {
        reset_all(t);
        k(t, KEY_BACKQUOTE, true);
        kmod(t, KMOD, true);
        kmod(t, KEY_BACKQUOTE, false);
        do_assert!(!t.rewinding, "rewind stuck on after backquote was let go");
    }

    // -- Finding 12: a release taken by ImGui or a binding capture -----------------

    // imgui_takes_release
    {
        // Hold Right, click into a text field (WantCaptureKeyboard), let go
        reset_all(t);
        k(t, KRIGHT, true);
        key(t, KRIGHT, false, false, false, true, false);
        do_assert!(t.core == 0, "RIGHT stuck behind WantCaptureKeyboard");
        // ...and a press ImGui takes never reaches the game
        key(t, KZ, true, false, false, true, false);
        do_assert!(t.core == 0);
        k(t, KZ, false);
    }

    // capture_takes_release
    {
        // Hold Z, click a Keybindings button: Z's release becomes the binding, and
        // the game lets go of A too
        reset_all(t);
        k(t, KZ, true);
        key(t, KZ, false, false, false, false, true);
        do_assert!(t.captured == vec![KZ]);
        do_assert!(t.core == 0, "A stuck after a binding capture took Z's release");
        // A press during a capture is the capture's, not the game's
        key(t, KS, true, false, false, false, true);
        do_assert!(t.core == 0);
        do_assert!(t.shortcuts.len() == 0);
    }

    // -- Low: several sources for one input -----------------------------------------

    // keyboard_and_pad
    {
        // Hold Z and pad A; let go of pad A: Z still holds A
        reset_all(t);
        pad_added(&mut t.h, 1);
        k(t, KZ, true);
        pad_button(&mut t.h, 1, 0, true, Input::A, true);
        sync(t);
        pad_button(&mut t.h, 1, 0, true, Input::A, false);
        sync(t);
        do_assert!((input_bit(Input::A) & t.core) != 0, "a pad release dropped the key the keyboard holds");
        k(t, KZ, false);
        do_assert!(t.core == 0);
    }

    // two_pads
    {
        // Pad 2's release does not drop pad 1's A; pad 2's idle stick does not
        // drop pad 1's stick; unplugging pad 2 keeps pad 1 and the keyboard
        reset_all(t);
        pad_added(&mut t.h, 1);
        pad_added(&mut t.h, 2);
        k(t, KZ, true);
        pad_button(&mut t.h, 1, 0, true, Input::A, true);
        sync(t);
        pad_button(&mut t.h, 2, 0, true, Input::A, true);
        sync(t);
        pad_button(&mut t.h, 2, 0, true, Input::A, false);
        sync(t);
        pad_stick(&mut t.h, 1, Input::RIGHT, true);
        sync(t);
        pad_stick(&mut t.h, 2, Input::RIGHT, false);
        sync(t); // drift inside the deadzone
        do_assert!(t.core == set(&[Input::A, Input::RIGHT]));
        k(t, KZ, false);
        do_assert!(t.core == set(&[Input::A, Input::RIGHT]), "pad 1's A lost to the keyboard's release");
        pad_removed(&mut t.h, 2);
        sync(t);
        do_assert!(t.core == set(&[Input::A, Input::RIGHT]));
        pad_removed(&mut t.h, 1);
        sync(t);
        do_assert!(t.core == 0, "unplugging pad 1 left its holds");
    }

    // unplug_keeps_keyboard
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        k(t, KZ, true);
        pad_button(&mut t.h, 1, 14, true, Input::RIGHT, true);
        sync(t);
        pad_removed(&mut t.h, 1);
        sync(t);
        do_assert!(t.core == set(&[Input::A]), "unplugging the last pad released a held key");
    }

    // two_buttons_one_input
    {
        // Default mapping binds both a and x to A: letting go of one keeps A
        reset_all(t);
        pad_added(&mut t.h, 1);
        pad_button(&mut t.h, 1, 0, true, Input::A, true);
        pad_button(&mut t.h, 1, 2, true, Input::A, true);
        sync(t);
        pad_button(&mut t.h, 1, 2, true, Input::A, false);
        sync(t);
        do_assert!(t.core == set(&[Input::A]));
    }

    // stick_and_dpad
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        pad_stick(&mut t.h, 1, Input::RIGHT, true);
        pad_button(&mut t.h, 1, 14, true, Input::RIGHT, true);
        sync(t);
        pad_stick(&mut t.h, 1, Input::RIGHT, false);
        sync(t);
        do_assert!(t.core == set(&[Input::RIGHT]), "recentring the stick dropped the d-pad's RIGHT");
        pad_button(&mut t.h, 1, 14, true, Input::RIGHT, false);
        sync(t);
        do_assert!(t.core == 0);
    }

    // release_after_rebind
    {
        // A key released after Apply rebound it lets go of what its press held
        reset_all(t);
        k(t, KZ, true);
        let mut rebound = bindings.clone();
        rebound.insert(KZ, Input::B);
        let _ = route_key(&mut t.h, &rebound, KZ, false, false, false, false, false, &HashMap::new());
        sync(t);
        do_assert!(t.core == 0);
    }

    // fresh_core
    {
        // Reset or a new game: the fresh core hears the keys still held
        reset_all(t);
        k(t, KRIGHT, true);
        core_replaced(&mut t.h);
        t.core = 0;
        sync(t);
        do_assert!(t.core == set(&[Input::RIGHT]), "a key held across a reset was not re-pressed");
    }

    // -- Low: fast forward -------------------------------------------------------------

    // tab_repeat
    {
        reset_all(t);
        let mut toggles = 0;
        for rep in [false, true, true, true] {
            if route_key(&mut t.h, &bindings, KEY_TAB, true, rep, false, false, false, &HashMap::new()) == krFastForward
            {
                toggles += 1;
            }
        }
        do_assert!(toggles == 1, "holding Tab toggled fast forward on key repeat");
        do_assert!(
            route_key(&mut t.h, &bindings, KEY_TAB, false, false, false, false, false, &HashMap::new()) == krNone
        );
    }

    // trigger_clears_2x
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        let mut sp = Speed { sync: true, turbo: true }; // 2x Speed on
        pad_trigger(&mut t.h, 1, true);
        apply_trigger(&mut t.h, &mut sp, false);
        do_assert!(!sp.sync && !sp.turbo, "trigger left 2x and fast forward both on");
        pad_trigger(&mut t.h, 1, false);
        apply_trigger(&mut t.h, &mut sp, false);
        do_assert!(sp.sync && sp.turbo, "the release did not bring 2x back");
    }

    // trigger_keeps_tab_ff
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        let mut sp = Speed { sync: false, turbo: false }; // Tab latched fast forward
        pad_trigger(&mut t.h, 1, true);
        apply_trigger(&mut t.h, &mut sp, false);
        pad_trigger(&mut t.h, 1, false);
        apply_trigger(&mut t.h, &mut sp, false);
        do_assert!(!sp.sync, "the trigger's release cancelled Tab's fast forward");
    }

    // trigger_two_pads
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        pad_added(&mut t.h, 2);
        let mut sp = Speed { sync: true, turbo: false };
        pad_trigger(&mut t.h, 1, true);
        apply_trigger(&mut t.h, &mut sp, false);
        pad_trigger(&mut t.h, 2, false);
        apply_trigger(&mut t.h, &mut sp, false);
        do_assert!(!sp.sync, "pad 2's idle trigger ended pad 1's fast forward");
        pad_removed(&mut t.h, 1);
        apply_trigger(&mut t.h, &mut sp, false);
        do_assert!(sp.sync);
    }

    // trigger_linked
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        let mut sp = Speed { sync: true, turbo: false };
        pad_trigger(&mut t.h, 1, true);
        apply_trigger(&mut t.h, &mut sp, true);
        do_assert!(sp.sync, "the trigger fast-forwarded a linked game");
    }

    // trigger_held_across_load
    {
        reset_all(t);
        pad_added(&mut t.h, 1);
        let mut sp = Speed { sync: true, turbo: false };
        pad_trigger(&mut t.h, 1, true);
        apply_trigger(&mut t.h, &mut sp, false);
        core_replaced(&mut t.h);
        sp = Speed { sync: true, turbo: false }; // the fresh core
        apply_trigger(&mut t.h, &mut sp, false);
        do_assert!(!sp.sync, "a trigger held across a load stopped fast-forwarding");
    }

    // -- A notice closed with Return or Escape (round 3) ---------------------------

    // modal_keys
    {
        // What an open modal does with a press: Escape cancels (or is OK, on a
        // notice), Return is the default button; nothing on the frame it appears
        do_assert!(modal_key_of(false, true, false) == mkCancel);
        do_assert!(modal_key_of(false, false, true) == mkDefault);
        do_assert!(modal_key_of(false, false, false) == mkNone);
        for esc in [false, true] {
            for ent in [false, true] {
                do_assert!(modal_key_of(true, esc, ent) == mkNone);
            }
        }
    }

    // modal_key_not_for_the_game
    {
        // Return is Start. Pressed with a notice up (WantCaptureKeyboard), it
        // closes the notice and the game never sees it; its release, after, lets
        // go of nothing. Start held from before the notice is let go as usual.
        reset_all(t);
        const KRETURN: i32 = 13;
        let bindings2: HashMap<i32, Input> = HashMap::from([(KRETURN, Input::START)]);
        let _ = route_key(&mut t.h, &bindings2, KRETURN, true, false, false, true, false, &HashMap::new());
        sync(t);
        do_assert!(t.core == 0, "the Return that closed a notice pressed Start");
        let _ = route_key(&mut t.h, &bindings2, KRETURN, false, false, false, false, false, &HashMap::new());
        sync(t);
        do_assert!(t.core == 0);
        let _ = route_key(&mut t.h, &bindings2, KRETURN, true, false, false, false, false, &HashMap::new());
        sync(t);
        do_assert!(t.core == set(&[Input::START]));
        let _ = route_key(&mut t.h, &bindings2, KRETURN, false, false, false, true, false, &HashMap::new());
        sync(t);
        do_assert!(t.core == 0);
    }

    // -- Finding 15: bindings the game can never receive -------------------------------

    // unbindable
    {
        for k_ in SHORTCUT_KEYS {
            do_assert!(!bindable_key(k_));
        }
        for k_ in [KEY_F9, KEY_F12, KEY_BACKQUOTE] {
            do_assert!(!bindable_key(k_));
        }
        for k_ in [KZ, KS, KRIGHT, KSHIFT, KEY_TAB] {
            do_assert!(bindable_key(k_));
        }
    }

    // -- Asked for, done later by the loop (pending.rs) -----------------------------

    // frame_advance_as_a_link_pairs
    {
        let mut p = Pending { step: true, ..Pending::default() };
        do_assert!(p.take_step(true, false), "Frame Advance ran no frame");
        do_assert!(!p.take_step(true, false), "one press ran two frames");
        p.step = true; // pressed, and the link came up before the frame ran
        do_assert!(!p.take_step(true, true), "a paused frame ran through the link");
        do_assert!(!p.take_step(true, false), "the press was kept for after the link");
        p.step = true;
        do_assert!(!p.take_step(false, false));
    }

    // window_save_while_the_linked_frame_is_parked
    {
        let mut p = Pending::default();
        do_assert!(p.slot_save(3, false) && !p.states_due(false), "a Save between frames waited");
        do_assert!(!p.slot_save(3, true), "a state was written from inside a frame");
        do_assert!(!p.slot_save(5, true) && !p.slot_save(3, true));
        do_assert!(!p.states_due(true), "still parked");
        do_assert!(p.states_due(false) && p.slots == [3, 5], format!("{:?}", p.slots));
        p.slot_delete(3);
        do_assert!(p.slots == [5], "a Save still waiting undoes the slot's Delete");
        p.save = true;
        p.slot_delete(5);
        do_assert!(p.save && p.slots.is_empty());
        p.slot_delete(0);
        do_assert!(!p.save, "a Quick Save still waiting undoes the Quick slot's Delete");
        p.load = true;
        p.clear();
        do_assert!(!p.states_due(false));
    }

    println!("ok");
}
