//! The per-suite TestDef builders and the NotScored table.

use crate::*;

pub fn build_blargg_tests(repo_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let cpu_instrs_dir = join(&join(repo_dir, "cpu_instrs"), "individual");
    if dir_exists(&cpu_instrs_dir) {
        for rom in find_roms(&cpu_instrs_dir, ".gb") {
            let name = split_file(&rom).1;
            tests.push(TestDef {
                name: "blargg/cpu_instrs/".to_string() + &name,
                rom_path: rom,
                mode: tmSerial,
                timeout: 1800,
                // The only GB tests that run a whole ROM to a verdict with nothing
                // looking at the screen. Deliberately weak: tests/README.md explains
                // why blargg's on-screen text is not an oracle.
                screen_check: true,
                ..Default::default()
            });
        }
    }
    let instr_timing = join(&join(repo_dir, "instr_timing"), "instr_timing.gb");
    if file_exists(&instr_timing) {
        tests.push(TestDef {
            name: "blargg/instr_timing".into(),
            rom_path: instr_timing,
            mode: tmSerial,
            timeout: 1800,
            ..Default::default()
        });
    }
    let mem_timing = join(&join(repo_dir, "mem_timing"), "individual");
    if dir_exists(&mem_timing) {
        for rom in find_roms(&mem_timing, ".gb") {
            let name = split_file(&rom).1;
            tests.push(TestDef {
                name: "blargg/mem_timing/".to_string() + &name,
                rom_path: rom,
                mode: tmSerial,
                timeout: 1800,
                ..Default::default()
            });
        }
    }
    // The remaining Blargg suites report through the SRAM protocol tmSram reads.
    // oam_bug wants ~21 emulated seconds (suite howto). Its carts carry
    // $0143 = $80, but the bug is DMG silicon (Pan Docs: CGB and AGB are not
    // affected) and the howto lists oam_bug only in its DMG table, so the tests
    // are forced --dmg rather than left to the header.
    for (subdir, secs) in [("oam_bug", 21isize), ("mem_timing-2", 4)] {
        let singles = join(&join(repo_dir, subdir), "rom_singles");
        if !dir_exists(&singles) {
            continue;
        }
        for rom in find_roms(&singles, ".gb") {
            // Standalone 7-timing_effect is a broken build (NotScored). Test 7
            // is scored via the combined ROM below.
            if subdir == "oam_bug" && split_file(&rom).1 == "7-timing_effect" {
                continue;
            }
            tests.push(TestDef {
                name: "blargg/".to_string() + subdir + "/" + &split_file(&rom).1,
                rom_path: rom,
                mode: tmSram,
                timeout: std::cmp::max(1800, secs * 70),
                dmg: subdir == "oam_bug",
                ..Default::default()
            });
        }
    }
    // The combined oam_bug.gb is built NO_COPY (runs from ROM), which is what
    // makes test 7 reportable.
    let oam_bug_all = join(&join(repo_dir, "oam_bug"), "oam_bug.gb");
    if file_exists(&oam_bug_all) {
        tests.push(TestDef {
            name: "blargg/oam_bug/combined".into(),
            rom_path: oam_bug_all,
            mode: tmSram,
            timeout: 4200,
            dmg: true,
            ..Default::default()
        });
    }
    let halt_bug = join(repo_dir, "halt_bug.gb");
    if file_exists(&halt_bug) {
        tests.push(TestDef {
            name: "blargg/halt_bug".into(),
            rom_path: halt_bug,
            mode: tmSram,
            timeout: 1800,
            ..Default::default()
        });
    }
    // interrupt_time is CGB-only (the howto records DMG-C failing it). The cart
    // is $0143 = $C0, so `cgb = true` only restates what the header picks.
    let interrupt_time = join(&join(repo_dir, "interrupt_time"), "interrupt_time.gb");
    if file_exists(&interrupt_time) {
        tests.push(TestDef {
            name: "blargg/interrupt_time".into(),
            rom_path: interrupt_time,
            mode: tmSram,
            timeout: 1800,
            cgb: true,
            ..Default::default()
        });
    }
    tests
}

pub fn build_blargg_sound_tests(sound_dir: &str, suite: &str, cgb: bool) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let singles = join(sound_dir, "rom_singles");
    if !dir_exists(&singles) {
        println!("  Warning: blargg {} rom_singles directory not found", suite);
        return tests;
    }
    for rom in find_roms(&singles, ".gb") {
        let name = split_file(&rom).1;
        tests.push(TestDef {
            name: "blargg/".to_string() + suite + "/" + &name,
            rom_path: rom,
            mode: tmSram,
            dmg: !cgb,
            timeout: 1800,
            cgb,
            ..Default::default()
        });
    }
    tests
}

pub fn samesuite_model_for(base: &str) -> String {
    if !base.contains('-') {
        return String::new();
    }
    let tok = base.rsplitn(2, '-').next().unwrap().to_string();
    if tok.len() == 0 {
        return String::new();
    }
    let head = to_lower_ascii(&tok);
    if head == "a"
        || head.starts_with("cgb")
        || head.starts_with("dmg")
        || head.starts_with("agb")
        || head.starts_with("mgb")
    {
        return tok;
    }
    String::new()
}

pub fn build_samesuite_apu_tests(samesuite_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let apu_dir = join(samesuite_dir, "apu");
    if !dir_exists(&apu_dir) {
        println!("  Warning: same-suite apu directory not found");
        return tests;
    }
    for rom in find_roms_recursive(&apu_dir, ".gb") {
        let rel = relative_path(&rom, &apu_dir);
        let tok = samesuite_model_for(&split_file(&rom).1);
        tests.push(TestDef {
            name: "same-suite/apu/".to_string() + &change_file_ext(&rel, ""),
            rom_path: rom,
            mode: tmMooneye,
            timeout: 1800,
            cgb: true,
            model: if tok.len() > 0 { tok } else { "cgbE".into() },
            ..Default::default()
        });
    }
    tests
}

pub fn build_samesuite_core_tests(samesuite_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    for group in ["dma", "ppu", "interrupt", "sgb"] {
        let dir = join(samesuite_dir, group);
        if !dir_exists(&dir) {
            println!("  Warning: same-suite {} directory not found", group);
            continue;
        }
        let is_sgb = group == "sgb";
        for rom in find_roms_recursive(&dir, ".gb") {
            tests.push(TestDef {
                name: "same-suite/".to_string() + group + "/" + &split_file(&rom).1,
                rom_path: rom,
                mode: tmMooneye,
                timeout: 1800,
                cgb: !is_sgb,
                sgb: is_sgb,
                ..Default::default()
            });
        }
    }
    tests
}

pub fn mooneye_model_for(base: &str) -> String {
    if !base.starts_with("boot_") || !base.contains('-') {
        return String::new();
    }
    match base.rsplitn(2, '-').next().unwrap() {
        "dmg0" => "dmg0",
        "mgb" => "mgb",
        "sgb" => "sgb",
        "sgb2" => "sgb2",
        "S" => "sgb",
        "A" => "agb",
        "cgb0" => "cgb0",
        _ => "",
    }
    .to_string()
}

pub fn is_cgb_model(m: &str) -> bool {
    m.starts_with("cgb") || m == "agb" || m == "ags"
}

pub fn mooneye_machines_for(base: &str, cgb_rep: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    if !base.contains('-') {
        return Vec::new();
    }
    let tok = base.rsplitn(2, '-').next().unwrap().to_string();
    const CgbRevs: [&str; 4] = ["cgbab", "cgbc", "cgbd", "cgbe"];
    let mut picked: Vec<String> = Vec::new();
    if tok.len() > 0 && tok.bytes().all(|it| matches!(it, b'G' | b'S' | b'C' | b'A')) {
        for ch in tok.bytes() {
            match ch {
                b'G' => {
                    picked.push("dmgABC".into());
                    picked.push("mgb".into());
                }
                b'S' => {
                    picked.push("sgb".into());
                    picked.push("sgb2".into());
                }
                b'C' => {
                    picked.push(cgb_rep.into());
                    picked.push("agb".into());
                }
                b'A' => picked.push("agb".into()),
                _ => {}
            }
        }
    } else {
        match tok.as_str() {
            "dmg" | "dmgABC" => picked.push("dmgABC".into()),
            "dmgABCmgb" => {
                picked.push("dmgABC".into());
                picked.push("mgb".into());
            }
            "dmg0" => picked.push("dmg0".into()),
            "mgb" => picked.push("mgb".into()),
            "sgb" => picked.push("sgb".into()),
            "sgb2" => picked.push("sgb2".into()),
            "cgb" => picked.push(cgb_rep.into()),
            "cgbABCDE" => {
                for r in CgbRevs {
                    picked.push(r.into());
                }
            }
            "cgb0" => picked.push("cgb0".into()),
            _ => return Vec::new(),
        }
    }
    // Order-preserving dedupe: `GS`-style unions can name the same machine twice.
    for m in picked {
        if !result.contains(&m) {
            result.push(m);
        }
    }
    result
}

pub fn build_mooneye_tests(roms_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let mooneye_dir = join(roms_dir, "mooneye-test-suite");
    if !dir_exists(&mooneye_dir) {
        println!("  Warning: mooneye-test-suite directory not found in game-boy-test-roms");
        return tests;
    }
    for rom in find_roms_recursive(&mooneye_dir, ".gb") {
        let rel = relative_path(&rom, &mooneye_dir);
        let name = "mooneye/".to_string() + &change_file_ext(&rel, "");
        // utils/ holds tools, not tests: bootrom_dumper can only time out and
        // dump_boot_hwio sets the success byte unconditionally. Both in NotScored.
        if rel.starts_with("utils") {
            continue;
        }
        // sprite_priority has no serial verdict; mooneye ships a DMG reference
        // image, so it is a screenshot test like mealybug/acid2.
        if rel == join("manual-only", "sprite_priority.gb") {
            tests.push(TestDef {
                name,
                expected_png: join(&parent_dir(&rom), "sprite_priority-dmg.png"),
                rom_path: rom,
                mode: tmScreenshot,
                timeout: 120,
                ..Default::default()
            });
            continue;
        }
        // The suite's other screenshot ROM: ships `_expected.png` beside it and
        // targets an MGB.
        if rel == join("madness", "mgb_oam_dma_halt_sprites.gb") {
            tests.push(TestDef {
                name,
                expected_png: join(&parent_dir(&rom), "mgb_oam_dma_halt_sprites_expected.png"),
                rom_path: rom,
                mode: tmScreenshot,
                timeout: 120,
                // This reference uses grey ramp 255/176/104 where mooneye (and dingbat)
                // use 255/170/85; any tolerance in [19, 71] is shade-index equality.
                grey_tolerance: 32,
                model: "mgb".into(),
                ..Default::default()
            });
            continue;
        }
        let base = split_file(&rom).1;
        let machines = mooneye_machines_for(&base, "cgbc");
        if machines.len() == 0 {
            tests.push(TestDef {
                name,
                rom_path: rom,
                mode: tmMooneye,
                timeout: 1800,
                // misc/ holds the CGB/AGB-hardware tests (DMG-flagged carts that
                // assert CGB boot state); run them as a DMG cart on CGB hardware
                cgb: rel.starts_with("misc"),
                model: mooneye_model_for(&base),
                ..Default::default()
            });
        } else {
            // One test per machine the TOKEN names, not the directory: the
            // wilbertpol fork's misc/ mixes SGB and MGB ROMs in with CGB ones.
            for m in &machines {
                tests.push(TestDef {
                    name: name.clone() + &(if machines.len() > 1 { "@".to_string() + m } else { String::new() }),
                    rom_path: rom.clone(),
                    mode: tmMooneye,
                    timeout: 1800,
                    cgb: is_cgb_model(m),
                    model: m.clone(),
                    ..Default::default()
                });
            }
        }
    }
    tests
}

pub fn build_mealybug_tests(mealybug_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let ppu_dir = join(mealybug_dir, "ppu");
    if !dir_exists(&ppu_dir) {
        println!("  Warning: mealybug ppu directory not found");
        return tests;
    }
    for rom in find_roms(&ppu_dir, ".gb") {
        let test_name = split_file(&rom).1;
        let dmg_png = join(&ppu_dir, &test_name) + "_dmg_blob.png";
        if file_exists(&dmg_png) {
            tests.push(TestDef {
                name: "mealybug/".to_string() + &test_name,
                rom_path: rom.clone(),
                mode: tmScreenshot,
                timeout: 120,
                expected_png: dmg_png,
                ..Default::default()
            });
        }
        let cgb_png = join(&ppu_dir, &test_name) + "_cgb_c.png";
        if file_exists(&cgb_png) {
            tests.push(TestDef {
                name: "mealybug-cgb/".to_string() + &test_name,
                rom_path: rom.clone(),
                mode: tmScreenshot,
                timeout: 120,
                expected_png: cgb_png,
                color: true,
                cgb: true,
                // Pinned to the revision the `_cgb_c` capture is of rather than
                // inherited from the default; also labels the Device column.
                model: "cgbc".into(),
                no_save: true,
                ..Default::default()
            });
        }
        // The `_cgb_d` capture at CGB-D, for all twenty ROMs that ship one.
        let cgb_d_png = join(&ppu_dir, &test_name) + "_cgb_d.png";
        if file_exists(&cgb_d_png) {
            tests.push(TestDef {
                name: "mealybug-cgbd/".to_string() + &test_name,
                rom_path: rom.clone(),
                mode: tmScreenshot,
                timeout: 120,
                expected_png: cgb_d_png,
                color: true,
                cgb: true,
                model: "cgbd".into(),
                no_save: true,
                ..Default::default()
            });
        }
    }
    // `dma/` and `mbc/` ship no reference image and need none: they end on
    // LD B,B with the Fibonacci registers, which tmMooneye reads.
    // --nosave: mbc3_rtc is battery-backed with an RTC.
    for (group, name, cgb, model) in [
        ("dma", "hdma_during_halt-C", true, "cgbc"),
        ("dma", "hdma_timing-C", true, "cgbc"),
        ("mbc", "mbc3_rtc", false, ""),
    ] {
        let rom = join(&join(mealybug_dir, group), &(name.to_string() + ".gb"));
        if !file_exists(&rom) {
            continue;
        }
        tests.push(TestDef {
            name: "mealybug/".to_string() + group + "/" + name,
            rom_path: rom,
            mode: tmMooneye,
            timeout: 1800,
            cgb,
            model: model.into(),
            no_save: true,
            ..Default::default()
        });
    }
    tests
}

pub const MicrotestNoVerdict: [&str; 31] = [
    // The 31 bundled GBMicrotest ROMs that never write $FF82. Denominator 482.
    "000-oam_lock",
    "000-write_to_x8000",
    "001-vram_unlocked",
    "002-vram_locked",
    "004-tima_boot_phase",
    "004-tima_cycle_timer",
    "007-lcd_on_stat",
    "400-dma",
    "500-scx-timing",
    "800-ppu-latch-scx",
    "801-ppu-latch-scy",
    "802-ppu-latch-tileselect",
    "803-ppu-latch-bgdisplay",
    "audio_testbench",
    "cpu_bus_1",
    "dma_basic",
    "flood_vram",
    "lcdon_write_timing",
    "ly_while_lcd_off",
    "minimal",
    "mode2_stat_int_to_oam_unlock",
    "oam_sprite_trashing",
    "poweron",
    "ppu_scx_vs_bgp",
    "ppu_sprite_testbench",
    "ppu_spritex_vs_scx",
    "ppu_win_vs_wx",
    "ppu_wx_early",
    "temp",
    "toggle_lcdc",
    "wave_write_to_0xC003",
];

pub const MicrotestBrokenExpected: [&str; 2] = [
    // Two GBMicrotest ROMs whose $FF81 "expected" byte no Game Boy can produce
    // (docs/dev/gb-test-suite-sources.md 8.6). Denominator 480.
    "halt_op_dupe_delay",
    "stat_write_glitch_l154_d",
];

pub fn build_gbmicrotest_tests(dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    if !dir_exists(dir) {
        println!("  Warning: gbmicrotest directory not found");
        return tests;
    }
    for rom in find_roms(dir, ".gb") {
        let name = split_file(&rom).1;
        if MicrotestNoVerdict.contains(&name.as_str()) {
            continue;
        }
        if MicrotestBrokenExpected.contains(&name.as_str()) {
            continue;
        }
        tests.push(TestDef {
            name: "gbmicrotest/".to_string() + &name,
            rom_path: rom,
            mode: tmMicrotest,
            // ~380 ms emulated == ~23 frames; 30 leaves headroom.
            timeout: if name == "is_if_set_during_ime0" { 30 } else { 2 },
            no_save: true,
            ..Default::default()
        });
    }
    tests
}

pub fn shot(
    name: &str,
    rom: &str,
    png: &str,
    timeout: isize,
    color: bool,
    cgb: bool,
    no_save: bool,
    model: &str,
    press: &str,
) -> TestDef {
    TestDef {
        name: name.into(),
        rom_path: rom.into(),
        mode: tmScreenshot,
        timeout,
        expected_png: png.into(),
        color,
        cgb,
        no_save,
        model: model.into(),
        press: press.into(),
        ..Default::default()
    }
}

pub fn build_small_screenshot_tests(roms_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    #[allow(clippy::too_many_arguments)]
    fn add_if(
        tests: &mut Vec<TestDef>,
        name: &str,
        rom: &str,
        png: &str,
        timeout: isize,
        color: bool,
        cgb: bool,
        no_save: bool,
        model: &str,
        press: &str,
    ) {
        if file_exists(rom) && file_exists(png) {
            tests.push(shot(name, rom, png, timeout, color, cgb, no_save, model, press));
        }
    }

    // BullyGB (Hacktix). The only bundled reference is a CGB capture.
    let bully = join(roms_dir, "bully");
    add_if(
        &mut tests,
        "bully/bully",
        &join(&bully, "bully.gb"),
        &join(&bully, "bully.png"),
        120,
        true,
        true,
        false,
        "",
        "",
    );

    // strikethrough (Hacktix): both devices scored.
    let strike = join(roms_dir, "strikethrough");
    add_if(
        &mut tests,
        "strikethrough/strikethrough-dmg",
        &join(&strike, "strikethrough.gb"),
        &join(&strike, "strikethrough-dmg.png"),
        60,
        false,
        false,
        false,
        "",
        "",
    );
    add_if(
        &mut tests,
        "strikethrough/strikethrough-cgb",
        &join(&strike, "strikethrough.gb"),
        &join(&strike, "strikethrough-cgb.png"),
        60,
        true,
        true,
        false,
        "",
        "",
    );

    // scribbltests (Hacktix).
    let scribbl = join(roms_dir, "scribbltests");
    add_if(
        &mut tests,
        "scribbltests/lycscx",
        &join(&join(&scribbl, "lycscx"), "lycscx.gb"),
        &join(&join(&scribbl, "lycscx"), "lycscx-cgb-dmg.png"),
        30,
        false,
        false,
        false,
        "",
        "",
    );
    add_if(
        &mut tests,
        "scribbltests/lycscy",
        &join(&join(&scribbl, "lycscy"), "lycscy.gb"),
        &join(&join(&scribbl, "lycscy"), "lycscy-cgb-dmg.png"),
        30,
        false,
        false,
        false,
        "",
        "",
    );
    add_if(
        &mut tests,
        "scribbltests/palettely",
        &join(&join(&scribbl, "palettely"), "palettely.gb"),
        &join(&join(&scribbl, "palettely"), "palettely-dmg.png"),
        30,
        false,
        false,
        false,
        "",
        "",
    );
    add_if(
        &mut tests,
        "scribbltests/scxly",
        &join(&join(&scribbl, "scxly"), "scxly.gb"),
        &join(&join(&scribbl, "scxly"), "scxly-dmg.png"),
        30,
        false,
        false,
        false,
        "",
        "",
    );
    add_if(
        &mut tests,
        "scribbltests/statcount-auto",
        &join(&join(&scribbl, "statcount"), "statcount-auto.gb"),
        &join(&join(&scribbl, "statcount"), "statcount_auto-cgb-dmg.png"),
        300,
        false,
        false,
        false,
        "",
        "",
    );

    // turtle-tests (Powerlated) — window Y-trigger behavior.
    let turtle = join(roms_dir, "turtle-tests");
    for name in ["window_y_trigger", "window_y_trigger_wx_offscreen"] {
        add_if(
            &mut tests,
            &("turtle-tests/".to_string() + name),
            &join(&join(&turtle, name), &(name.to_string() + ".gb")),
            &join(&join(&turtle, name), &(name.to_string() + ".png")),
            60,
            false,
            false,
            false,
            "",
            "",
        );
    }

    // cgb-acid-hell (mattcurrie). Finishes on LD B,B.
    let hell = join(roms_dir, "cgb-acid-hell");
    add_if(
        &mut tests,
        "cgb-acid-hell/cgb-acid-hell",
        &join(&hell, "cgb-acid-hell.gbc"),
        &join(&hell, "cgb-acid-hell.png"),
        120,
        true,
        true,
        false,
        "",
        "",
    );

    // little-things-gb (pinobatch).
    let little = join(roms_dir, "little-things-gb");
    add_if(
        &mut tests,
        "little-things-gb/firstwhite",
        &join(&little, "firstwhite.gb"),
        &join(&little, "firstwhite-dmg-cgb.png"),
        60,
        false,
        false,
        false,
        "",
        "",
    );
    // tellinglys: the eight keys pressed one after another, timed (--input);
    // the schedule is DocBoy's manifest entry for this ROM.
    const TellinglysInput: &str = concat!(
        "2621440:a:press,3932160:a:release,6553600:b:press,7864320:b:release,",
        "9175040:start:press,10485760:start:release,",
        "11796480:select:press,13107200:select:release,",
        "14417920:left:press,15728640:left:release,",
        "17039360:right:press,19660800:right:release,",
        "22282240:up:press,23592960:up:release,",
        "24903680:down:press,26214400:down:release"
    );
    let tl_rom = join(&little, "tellinglys.gb");
    if file_exists(&tl_rom) && file_exists(&join(&little, "tellinglys-dmg.png")) {
        let mut t = shot(
            "little-things-gb/tellinglys-dmg",
            &tl_rom,
            &join(&little, "tellinglys-dmg.png"),
            720,
            false,
            false,
            false,
            "",
            "",
        );
        t.input = TellinglysInput.into();
        tests.push(t);
    }
    if file_exists(&tl_rom) && file_exists(&join(&little, "tellinglys-cgb.png")) {
        let mut t = shot(
            "little-things-gb/tellinglys-cgb",
            &tl_rom,
            &join(&little, "tellinglys-cgb.png"),
            720,
            true,
            true,
            false,
            "",
            "",
        );
        t.input = TellinglysInput.into();
        tests.push(t);
    }

    // nitro2k01's windesync-validate: the DMG window's glitch pixel, which only
    // some WX/SCX pairs insert. The reference is the author's Super Game Boy
    // capture, in its own greys (255/191/63 for shades 0/1/3).
    let wd_rom = ensure_rom_download(
        "https://github.com/nitro2k01/little-things-gb/releases/download/Win-desync-v1.0/windesync-validate.gb",
        "windesync-validate-v1.0.gb",
        "930eb79f47288e88d51d4d8796e8d52f068236e9",
    );
    let wd_png = ensure_rom_download(
        &("https://raw.githubusercontent.com/nitro2k01/little-things-gb/".to_string()
            + WindesyncRev
            + "/windesync-validate/images/windesync-reference-sgb.png"),
        "windesync-reference-sgb.png",
        "d37c0415cea015bc8b4ffaeaae3ac1816b32da51",
    );
    let mut t = shot("little-things-gb/windesync-validate-dmg", &wd_rom, &wd_png, 30, false, false, false, "", "");
    t.ref_grey_map = vec![(191, 170), (63, 0)];
    tests.push(t);

    // MBC3 bank tester: only the DMG test is scored (NotScored). Battery-backed,
    // hence --nosave.
    let mbc3 = join(roms_dir, "mbc3-tester");
    add_if(
        &mut tests,
        "mbc3-tester/mbc3-tester",
        &join(&mbc3, "mbc3-tester.gb"),
        &join(&mbc3, "mbc3-tester-dmg.png"),
        60,
        false,
        false,
        true,
        "",
        "",
    );

    // rtc3test (aaaaaa123456789): the MBC3 clock; --press drives its menu.
    let rtc = join(roms_dir, "rtc3test");
    for (sub, press, frames) in [
        ("basic-tests", "60:a", 1000isize),
        ("range-tests", "60:down,80:a", 800),
        ("sub-second-writes", "60:down,80:down,100:a", 1900),
    ] {
        add_if(
            &mut tests,
            &("rtc3test/".to_string() + sub + "-dmg"),
            &join(&rtc, "rtc3test.gb"),
            &join(&rtc, &("rtc3test-".to_string() + sub + "-dmg.png")),
            frames,
            false,
            false,
            true,
            "",
            press,
        );
        add_if(
            &mut tests,
            &("rtc3test/".to_string() + sub + "-cgb"),
            &join(&rtc, "rtc3test.gb"),
            &join(&rtc, &("rtc3test-".to_string() + sub + "-cgb.png")),
            frames,
            true,
            true,
            true,
            "",
            press,
        );
    }
    tests
}

pub fn age_device_tokens(base: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let parts: Vec<&str> = base.split('-').collect();
    for i in (0..parts.len()).rev() {
        let p = parts[i];
        if p.len() > 3 && (p.starts_with("dmg") || p.starts_with("cgb") || p.starts_with("ncm")) {
            result.insert(0, p.to_string());
        } else {
            break;
        }
    }
    result
}

pub fn age_model_for(device: &str) -> String {
    match to_lower_ascii(device).as_str() {
        "dmg0" | "dmg" | "dmga" | "dmgb" | "dmgc" | "dmgabc" | "mgb" | "cgb0" | "cgb0b" | "cgba" | "cgbab" | "cgbb"
        | "cgbc" | "cgb0bc" | "cgbbc" | "cgbd" | "cgbcd" | "cgb" | "cgbe" | "cgbde" | "cgbcde" | "cgbabcde" => {
            device.to_string()
        }
        _ => String::new(),
    }
}

pub fn age_models_for(device: &str) -> Vec<String> {
    let mut result: Vec<String> = Vec::new();
    let d = to_lower_ascii(device);
    // `ncm` = the same CGB revisions running a DMG cart in compatibility mode
    // (force_cgb, the mealybug `_cgb_c` path); the span letters mean the same.
    if !(d.starts_with("cgb") || d.starts_with("ncm")) || d.len() <= 3 {
        let one = age_model_for(device);
        return if one.len() > 0 { vec![one] } else { Vec::new() };
    }
    for ch in d[3..].bytes() {
        let name = match ch {
            b'0' => "cgb0",
            b'a' | b'b' => "cgbab",
            b'c' => "cgbc",
            b'd' => "cgbd",
            b'e' => "cgbe",
            _ => "",
        };
        if name.len() == 0 {
            // not a revision span after all
            let one = age_model_for(device);
            return if one.len() > 0 { vec![one] } else { Vec::new() };
        }
        if !result.iter().any(|r| r == name) {
            result.push(name.to_string());
        }
    }
    result
}

pub fn build_age_tests(age_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    if !dir_exists(age_dir) {
        println!("  Warning: age-test-roms directory not found");
        return tests;
    }
    for rom in find_roms_recursive(age_dir, ".gb") {
        let rel = change_file_ext(&relative_path(&rom, age_dir), "");
        let base = split_file(&rom).1;
        // Screenshot ROMs are the ones with `<base>-<device>.png` siblings.
        let mut shots: Vec<(String, String)> = Vec::new();
        for png in find_roms(&parent_dir(&rom), ".png") {
            let pbase = split_file(&png).1;
            if !pbase.contains('-') {
                continue;
            }
            let cut = pbase.rfind('-').unwrap();
            if pbase[..cut] == base {
                shots.push((pbase[cut + 1..].to_string(), png));
            }
        }
        if shots.len() > 0 {
            for (device, png) in &shots {
                // `ncm` (CGB in non-CGB mode) is a DMG-flagged cart on a CGB: --cgb
                // forces compatibility mode, exactly as mealybug's `_cgb_c` tests run.
                let cgb = device.starts_with("cgb") || device.starts_with("ncm");
                let models = age_models_for(device);
                // A span becomes one test per revision it names; the suffix is added
                // only when there is more than one.
                let ms = if models.len() == 0 { vec![String::new()] } else { models.clone() };
                for m in &ms {
                    let mut t = shot(
                        &("age/".to_string()
                            + &rel
                            + "-"
                            + device
                            + &(if models.len() > 1 { "@".to_string() + m } else { String::new() })),
                        &rom,
                        png,
                        120,
                        cgb,
                        cgb,
                        false,
                        "",
                        "",
                    );
                    t.model = m.clone();
                    t.dmg = !cgb; // see the DMG arms below
                    tests.push(t);
                }
            }
            continue;
        }
        let devices = age_device_tokens(&base);
        let dmg = devices.iter().any(|it| it.starts_with("dmg"));
        // `ncm` tests are DMG-flagged carts run on a CGB (compatibility mode).
        let cgb = devices.iter().any(|it| it.starts_with("cgb") || it.starts_with("ncm"));
        if !dmg && !cgb {
            continue; // no device token the harness can name
        }
        // One test per machine the name declares.
        let mut arms: Vec<(bool, String)> = Vec::new();
        for d in &devices {
            let is_cgb = d.starts_with("cgb") || d.starts_with("ncm");
            for m in age_models_for(d) {
                if !arms.contains(&(is_cgb, m.clone())) {
                    arms.push((is_cgb, m));
                }
            }
        }
        if arms.len() == 0 {
            arms.push((!dmg, String::new()));
        }
        for (arm_cgb, m) in &arms {
            tests.push(TestDef {
                name: "age/".to_string() + &rel + &(if arms.len() > 1 { "@".to_string() + m } else { String::new() }),
                rom_path: rom.clone(),
                mode: tmMooneye,
                timeout: 1800,
                cgb: *arm_cgb,
                // A DMG case must say so: 8 AGE ROMs carry a `$80` CGB flag.
                dmg: !*arm_cgb,
                model: m.clone(),
                // AGE signals failure with non-Fibonacci registers, not a signature,
                // so LD B,B must end the run or a failing ROM burns the whole timeout.
                bb_breakpoint: true,
                ..Default::default()
            });
        }
    }
    tests
}

pub fn build_wilbertpol_tests(roms_dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let dir = join(roms_dir, "mooneye-test-suite-wilbertpol");
    if !dir_exists(&dir) {
        println!("  Warning: mooneye-test-suite-wilbertpol directory not found");
        return tests;
    }
    for rom in find_roms_recursive(&dir, ".gb") {
        let rel = relative_path(&rom, &dir);
        let name = "mooneye-wilbertpol/".to_string() + &change_file_ext(&rel, "");
        if rel.starts_with("utils") || rel.starts_with("logic-analysis") {
            continue;
        }
        // This fork's `-C` is the Color GROUP (README: cgb+agb+ags), and its
        // sources name no CPU revision ("pass: CGB, AGS"). Its Color rows run on
        // CGB-E: every `-C`/`-cgb` ROM in the fork passes on CGB D and E and six
        // (`ly_lyc{,_0,_144,_153}-C`, `ly_new_frame-C`, `ly00_mode1_2-C`) fail on
        // C, while the CPU-CGB-C rows of gambatte (`ly0/lycint152_ly153_*`,
        // `lycint152_ly0stat_*`) and AGE (`ly-dmgC-cgbBC`, `stat-mode-dmgC-cgbBC`
        // against their `-cgbE` twins) assert the C behaviour dingbat has -- no
        // machine passes both. SameBoy, which claims the whole fork, tests it on
        // CGB-E too. Upstream mooneye never carried these gpu ROMs (they were
        // written for the fork after its author's one upstream PR).
        const WilbertpolCgbRep: &str = "cgbe";
        // The two screenshot ROMs.
        if rel == join("manual-only", "sprite_priority.gb") {
            tests.push(shot(
                &name,
                &rom,
                &join(&parent_dir(&rom), "sprite_priority-dmg.png"),
                120,
                false,
                false,
                false,
                "",
                "",
            ));
            continue;
        }
        if rel == join("madness", "mgb_oam_dma_halt_sprites.gb") {
            let mut t = shot(
                &name,
                &rom,
                &join(&parent_dir(&rom), "mgb_oam_dma_halt_sprites_expected.png"),
                120,
                false,
                false,
                false,
                "",
                "",
            );
            // Same 255/176/104 grey ramp as the Gekkio test of this name; see there.
            t.grey_tolerance = 32;
            t.model = "mgb".into();
            tests.push(t);
            continue;
        }
        let base = split_file(&rom).1;
        // The suffix after the last '-' is the only thing that picks the device.
        let suffix = if base.contains('-') { base.rsplitn(2, '-').next().unwrap().to_string() } else { String::new() };
        let machines = mooneye_machines_for(&base, WilbertpolCgbRep);
        if machines.len() == 0 {
            tests.push(TestDef {
                name,
                rom_path: rom,
                mode: tmMooneye,
                timeout: 1800,
                cgb: ["C", "cgb", "cgb0", "A"].contains(&suffix.as_str()),
                model: mooneye_model_for(&base),
                ed_breakpoint: true,
                ..Default::default()
            });
        } else {
            for m in &machines {
                tests.push(TestDef {
                    name: name.clone() + &(if machines.len() > 1 { "@".to_string() + m } else { String::new() }),
                    rom_path: rom.clone(),
                    mode: tmMooneye,
                    timeout: 1800,
                    cgb: is_cgb_model(m),
                    model: m.clone(),
                    ed_breakpoint: true,
                    ..Default::default()
                });
            }
        }
    }
    tests
}

pub fn build_acid2_tests() -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    let dmg_rom = ensure_rom_download(
        "https://github.com/mattcurrie/dmg-acid2/releases/download/v1.0/dmg-acid2.gb",
        "dmg-acid2.gb",
        "",
    );
    let dmg_ref = ensure_png_download(
        "https://raw.githubusercontent.com/mattcurrie/dmg-acid2/master/img/reference-dmg.png",
        "dmg-acid2-reference.png",
    );
    tests.push(TestDef {
        name: "acid2/dmg-acid2".into(),
        rom_path: dmg_rom,
        mode: tmScreenshot,
        timeout: 120,
        expected_png: dmg_ref,
        color: false,
        ..Default::default()
    });
    let cgb_rom = ensure_rom_download(
        "https://github.com/mattcurrie/cgb-acid2/releases/download/v1.1/cgb-acid2.gbc",
        "cgb-acid2.gbc",
        "",
    );
    let cgb_ref = ensure_png_download(
        "https://raw.githubusercontent.com/mattcurrie/cgb-acid2/master/img/reference.png",
        "cgb-acid2-reference.png",
    );
    tests.push(TestDef {
        name: "acid2/cgb-acid2".into(),
        rom_path: cgb_rom,
        mode: tmScreenshot,
        timeout: 120,
        expected_png: cgb_ref,
        color: true,
        cgb: true,
        ..Default::default()
    });
    tests
}

// gbdev/GBEmulatorShootout, pinned to a commit; bump with the CI cache key.
pub const ShootoutRev: &str = "38b926bdbc26993d1b4c43e97979ecc66287bf02";

/// The per-pixel luma tolerance gbdev's own runner uses for its references.
pub const ShootoutTolerance: isize = 50;

pub fn ensure_shootout_file(rel: &str) -> String {
    let dir = join(&RomCacheDir, &("shootout-".to_string() + &ShootoutRev[..7]));
    let path = join(&dir, rel);
    if file_exists(&path) {
        return path;
    }
    create_dir(&parent_dir(&path));
    download_file(
        &("https://raw.githubusercontent.com/gbdev/GBEmulatorShootout/".to_string() + ShootoutRev + "/testroms/" + rel),
        &path,
        0,
    );
    path
}

pub fn build_shootout_tests() -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    println!("Downloading shootout test ROMs...");

    // ax6/rtc3test (MBC3 RTC): the shootout's three pre-split builds.
    for (n, secs) in [(1, 9.5f64), (2, 7.5), (3, 20.0)] {
        tests.push(TestDef {
            name: format!("rtc3test/rtc3test-{}", n),
            rom_path: ensure_shootout_file(&format!("ax6/rtc3test-{}.gb", n)),
            mode: tmScreenshot,
            grey_tolerance: ShootoutTolerance,
            // The shootout's own budget: `runtime + startup_time(1.0) + 5.0` s.
            timeout: ((secs + 6.0) * 59.7275) as isize,
            expected_png: ensure_shootout_file(&format!("ax6/rtc3test-{}.png", n)),
            cgb: true,
            color: true,
            // Battery-backed RTC cart: no .sav into the shared cache dir.
            no_save: true,
            ..Default::default()
        });
    }

    // CasualPokePlayer's MBC3 tests. DMG, half a second each.
    for name in ["rtc-invalid-banks-test", "latch-rtc-test", "ramg-mbc3-test"] {
        tests.push(TestDef {
            name: "cpp/".to_string() + name,
            rom_path: ensure_shootout_file(&("cpp/".to_string() + name + ".gb")),
            mode: tmScreenshot,
            grey_tolerance: ShootoutTolerance,
            timeout: 30,
            expected_png: ensure_shootout_file(&("cpp/".to_string() + name + ".png")),
            no_save: true,
            ..Default::default()
        });
    }
    // `sgb-ext-test`: the SGB packet-protocol stress test, run on the SGB.
    tests.push(TestDef {
        name: "cpp/sgb-ext-test".into(),
        rom_path: ensure_shootout_file("cpp/sgb-ext-test.gb"),
        mode: tmScreenshot,
        grey_tolerance: ShootoutTolerance,
        timeout: ((0.5 + 6.0) * 59.7275) as isize,
        expected_png: ensure_shootout_file("cpp/sgb-ext-test.png"),
        sgb: true,
        no_save: true,
        ..Default::default()
    });

    // daid's tests. Mid-scanline BGP writes have three legitimate DMG outcomes;
    // the shootout accepts any, and so does this test.
    let rom = ensure_shootout_file("daid/ppu_scanline_bgp.gb");
    let png = ensure_shootout_file("daid/ppu_scanline_bgp_0.dmg.png");
    let alt1 = ensure_shootout_file("daid/ppu_scanline_bgp_1.dmg.png");
    let alt2 = ensure_shootout_file("daid/ppu_scanline_bgp_2.dmg.png");
    tests.push(TestDef {
        name: "daid/ppu_scanline_bgp-dmg".into(),
        rom_path: rom,
        mode: tmScreenshot,
        grey_tolerance: ShootoutTolerance,
        timeout: 30,
        expected_png: png,
        alt_pngs: vec![alt1, alt2],
        ..Default::default()
    });
    // The same ROM on a CGB in compatibility mode at the revision its capture
    // is of (quirks.mixer_write_immediate splits CGB-C from CGB-E).
    tests.push(TestDef {
        name: "daid/ppu_scanline_bgp-gbc".into(),
        rom_path: ensure_shootout_file("daid/ppu_scanline_bgp.gb"),
        mode: tmScreenshot,
        grey_tolerance: ShootoutTolerance,
        timeout: 30,
        expected_png: ensure_shootout_file("daid/ppu_scanline_bgp.gbc.png"),
        color: true,
        cgb: true,
        model: "cgbe".into(),
        ..Default::default()
    });
    // STOP turns the DMG's LCD off, so the reference is a blank panel.
    tests.push(TestDef {
        name: "daid/stop_instr-dmg".into(),
        rom_path: ensure_shootout_file("daid/stop_instr.gb"),
        mode: tmScreenshot,
        grey_tolerance: ShootoutTolerance,
        timeout: 30,
        expected_png: ensure_shootout_file("daid/stop_instr.dmg.png"),
        ..Default::default()
    });
    // The same ROM on a CGB: the panel goes black.
    tests.push(TestDef {
        name: "daid/stop_instr-gbc".into(),
        rom_path: ensure_shootout_file("daid/stop_instr.gb"),
        mode: tmScreenshot,
        grey_tolerance: ShootoutTolerance,
        timeout: 30,
        expected_png: ensure_shootout_file("daid/stop_instr.gbc.png"),
        color: true,
        cgb: true,
        model: "cgbe".into(),
        ..Default::default()
    });
    // A mode-3 STOP on a CGB keeps displaying.
    tests.push(TestDef {
        name: "daid/stop_instr_gbc_mode3".into(),
        rom_path: ensure_shootout_file("daid/stop_instr_gbc_mode3.gb"),
        mode: tmScreenshot,
        grey_tolerance: ShootoutTolerance,
        timeout: 30,
        expected_png: ensure_shootout_file("daid/stop_instr_gbc_mode3.png"),
        color: true,
        cgb: true,
        ..Default::default()
    });
    // Speed-switch trio. Native CGB carts ($143 = $C0).
    for which in ["div", "ly", "stat"] {
        tests.push(TestDef {
            name: "daid/speed_switch_timing_".to_string() + which,
            rom_path: ensure_shootout_file(&("daid/speed_switch_timing_".to_string() + which + ".gbc")),
            mode: tmScreenshot,
            grey_tolerance: ShootoutTolerance,
            timeout: 30,
            expected_png: ensure_shootout_file(&("daid/speed_switch_timing_".to_string() + which + ".png")),
            color: true,
            cgb: true,
            ..Default::default()
        });
    }

    // `acid/which.gb` ships no reference image; the shootout scores it INFO.
    tests
}

// jsmolka/gba-tests, pinned to a commit.
pub const JsmolkaRev: &str = "a6447c5404c8fc2898ddc51f438271f832083b7e";

pub fn ensure_jsmolka_test_roms() -> String {
    let dir = join(&RomCacheDir, "gba-tests-") + &JsmolkaRev[..7];
    let inner = join(&dir, "gba-tests-") + JsmolkaRev;
    if tree_intact(&dir) {
        return inner;
    }
    if dir_exists(&dir) {
        remove_dir(&dir);
    }
    println!("Downloading jsmolka/gba-tests...");
    create_dir(&RomCacheDir);
    let zipfile = join(&RomCacheDir, "gba-tests.zip");
    download_file(&format!("https://github.com/jsmolka/gba-tests/archive/{}.zip", JsmolkaRev), &zipfile, 0);
    if let Err(e) = zip::extract_all(&zipfile, &dir) {
        println!("Failed to extract: {}", e);
        if dir_exists(&dir) {
            remove_dir(&dir);
        }
        remove_file(&zipfile);
        std::process::exit(1);
    }
    remove_file(&zipfile);
    stamp_tree(&dir);
    inner
}

// alyosha-tas/gba-tests (MIT) and png183's fork of it. Pinned like JsmolkaRev.
pub const AlyoshaRev: &str = "66f5f1d60cd7030b600606886c76f5c821ecaf9d";
pub const Png183Rev: &str = "87937453b780e7fafc64eef80b89293ead9c636c";

pub fn ensure_github_tree(repo: &str, rev: &str, prefix: &str, cache_dir: &str) -> String {
    let dir = join(cache_dir, prefix) + "-" + &rev[..7];
    let inner = join(&dir, repo.split('/').nth(1).unwrap()) + "-" + rev;
    if tree_intact(&dir) {
        return inner;
    }
    if dir_exists(&dir) {
        remove_dir(&dir);
    }
    println!("Downloading {}...", repo);
    create_dir(cache_dir);
    let zipfile = join(cache_dir, prefix) + ".zip";
    download_file(&format!("https://github.com/{}/archive/{}.zip", repo, rev), &zipfile, 0);
    if let Err(e) = zip::extract_all(&zipfile, &dir) {
        println!("Failed to extract: {}", e);
        if dir_exists(&dir) {
            remove_dir(&dir);
        }
        remove_file(&zipfile);
        std::process::exit(1);
    }
    remove_file(&zipfile);
    stamp_tree(&dir);
    inner
}

pub fn build_alyosha_tests(alyosha: &str, png183: &str, jsmolka: &str) -> Vec<TestDef> {
    let mut result: Vec<TestDef> = Vec::new();
    const DrawOnly: [&str; 3] = ["Sprite_Disable_Midline", "Sprite_Disable_on_VRAM_Access", "stripes_x_offset"];
    const NoHardwareVerdict: [&str; 3] =
        ["unsafe/prefetcher_branch_thumb_arm_2", "unsafe/fifo_dma_disable_jam", "unsafe/fifo_dma_disable_jam_2"];
    let mut seen: Vec<String> = Vec::new();
    for rom in walk_dir_rec(jsmolka, false) {
        if rom.ends_with(".gba") {
            seen.push(secure_hash_file(&rom));
        }
    }
    for (label, root) in [("alyosha", alyosha), ("png183", png183)] {
        let glyphs = join(&join(root, "lib"), "glyphs.asm");
        let mut roms: Vec<String> = Vec::new();
        for rom in walk_dir_rec(root, false) {
            if rom.ends_with(".gba") {
                roms.push(rom);
            }
        }
        roms.sort();
        for rom in roms {
            let h = secure_hash_file(&rom);
            if seen.contains(&h) || DrawOnly.contains(&split_file(&rom).1.as_str()) {
                continue;
            }
            seen.push(h); // the fork's copy of a skipped ROM is skipped with it
            // '/' on every host: the names are results.md's keys
            let rel = change_file_ext(&relative_path(&rom, root), "").replace('\\', "/");
            if NoHardwareVerdict.contains(&rel.as_str()) {
                continue;
            }
            result.push(TestDef {
                name: label.to_string() + "/" + &rel,
                rom_path: rom,
                mode: tmScreenshot,
                timeout: 600,
                color: true,
                no_save: true,
                verdict_glyphs: glyphs.clone(),
                ..Default::default()
            });
        }
    }
    result
}

// Single-ROM GBA suites fetched from release assets, each pinned by SHA-1.
pub const RtcTestUrl: &str = "https://github.com/CasualPokePlayer/gba-rtc-test/releases/download/r2/RtcTestROM.gba";
pub const RtcTestSha1: &str = "b76a045b79b2c7ec73787a73ceee8508355af43e";

// PeterLemon/GBA: bare-metal BIOS-call ROMs, each shipping the frame it draws.
pub const PeterLemonRev: &str = "efdb535c9c6212c154379c947e758e173fd1e03d";
pub const PeterLemonBios: [&str; 25] = [
    "Arithmetic/ARCTAN/BIOSARCTAN",
    "Arithmetic/DIV/BIOSDIV",
    "Arithmetic/SQRT/BIOSSQRT",
    "Decompress/BIT/1BPP/BIOSBIT1BPP",
    "Decompress/BIT/2BPP/BIOSBIT2BPP",
    "Decompress/BIT/4BPP/BIOSBIT4BPP",
    "Decompress/BIT/8BPP/BIOSBIT8BPP",
    "Decompress/DIFF/BIOSDIFF",
    "Decompress/HUFFMAN/BIOSHUFFMAN",
    "Decompress/LZ77/BIOSLZ77",
    "Decompress/RLE/BIOSRLE",
    "MemoryCopy/CPUFASTSET/BIOSCPUFASTSET",
    "MemoryCopy/CPUSET/BIOSCPUSET",
    "Misc/CHECKSUM/BIOSCHECKSUM",
    "Reset/RegisterRam/BIOSRegisterRamReset",
    "RotationScaling/BGAffineSet/BIOSBGAFFINESET",
    "RotationScaling/OBJAffineSet/BIOSOBJAFFINESET",
    "Sound/Bias/BIOSSoundBias",
    "Sound/ChannelClear/BIOSSoundChannelClear",
    "Sound/DriverInit/BIOSSoundDriverInit",
    "Sound/DriverMain/BIOSSoundDriverMain",
    "Sound/DriverMode/BIOSSoundDriverMode",
    "Sound/DriverVSync/BIOSSoundDriverVSync",
    "Sound/GetJumpList/BIOSSoundGetJumpList",
    "Sound/MidiKey2Freq/BIOSMidiKey2Freq",
];

pub fn build_peterlemon_bios_tests() -> Vec<TestDef> {
    let mut result: Vec<TestDef> = Vec::new();
    for rel in PeterLemonBios {
        let base = format!("https://raw.githubusercontent.com/PeterLemon/GBA/{}/BIOS/{}", PeterLemonRev, rel);
        let file = "peterlemon-".to_string() + &PeterLemonRev[..7] + "-" + &split_path_tail(rel);
        let rom_path = ensure_rom_download(&(base.clone() + ".gba"), &(file.clone() + ".gba"), "");
        let expected_png = ensure_rom_download(&(base + ".png"), &(file + ".png"), "");
        result.push(TestDef {
            name: "peterlemon/".to_string() + &split_path_tail(rel),
            rom_path,
            mode: tmScreenshot,
            timeout: 300,
            color: true,
            no_save: true,
            expected_png,
            ..Default::default()
        });
    }
    result
}

pub const HadesTestsRev: &str = "29274ce31005f45bf5ca214bbb599377633a511e";
pub const SwpTestUrl: &str = "https://github.com/zaydlang/SwpTestsGBA/releases/download/v1.0.0/SwpBusLocking.gba";
pub const AgbeegUrl: &str =
    "https://github.com/zaydlang/AGBEEG-Aging-Cartridge/releases/download/v0.0.2/AGBEEG_AGING_CARTRIDGE.gba";
pub const AgbeegSha1: &str = "4949798dde70f46d24bca5ee9c890cfa7c5101d8";

pub fn build_gba_misc_tests() -> Vec<TestDef> {
    let mut result: Vec<TestDef> = Vec::new();
    // gba-rtc-test r2: 17 pin-level tests of the cart's Seiko S-3511A.
    result.push(TestDef {
        name: "gba-rtc-test/RtcTestROM".into(),
        rom_path: ensure_rom_download(RtcTestUrl, "gba-rtc-test-r2.gba", RtcTestSha1),
        mode: tmScreenshot,
        timeout: 300,
        color: true,
        no_save: true,
        expected_hash: "5E310AB13DD390CA".into(),
        ..Default::default()
    });

    // hades-emu/Hades-Tests (GPL-2.0): per-check PASS/FAIL and a "Total: a/b" line.
    for (rom, hash) in [
        ("bios-openbus", "2E1EF1B0B52F22CA"),
        ("timer-basic", "65ABD86A89664A82"),
        ("dma-latch", "3AFCD8AEBF4E993A"),
        ("dma-start-delay", "827A85AE0D672D8E"),
    ] {
        result.push(TestDef {
            name: "hades/".to_string() + rom,
            rom_path: ensure_rom_download(
                &format!("https://raw.githubusercontent.com/hades-emu/Hades-Tests/{}/roms/{}.gba", HadesTestsRev, rom),
                &("hades-".to_string() + &HadesTestsRev[..7] + "-" + rom + ".gba"),
                "",
            ),
            mode: tmScreenshot,
            timeout: 300,
            color: true,
            no_save: true,
            expected_hash: hash.into(),
            ..Default::default()
        });
    }

    // zaydlang/SwpTestsGBA: the verdict is the backdrop, drawn as #18B518.
    result.push(TestDef {
        name: "swp/SwpBusLocking".into(),
        rom_path: ensure_rom_download(SwpTestUrl, "swp-v1.0.0-SwpBusLocking.gba", ""),
        mode: tmScreenshot,
        timeout: 120,
        color: true,
        no_save: true,
        pass_rgb: "18B518".into(),
        ..Default::default()
    });

    // zaydlang/AGBEEG-Aging-Cartridge v0.0.2: one test per CI-port check.
    for check in [
        "ROM_ACCESS_DURING_PREFETCH",
        "TOGGLE_PREFETCHER",
        "SWP_LOCKS_BUS",
        "LDM_DOES_NOT_LOCK_BUS",
        "STM_DOES_NOT_LOCK_BUS",
        "CPU_RUNS_IDLES_DURING_DMA",
    ] {
        result.push(TestDef {
            name: "agbeeg/".to_string() + &to_lower_ascii(check),
            rom_path: ensure_rom_download(AgbeegUrl, "agbeeg-v0.0.2.gba", AgbeegSha1),
            mode: tmScreenshot,
            timeout: 600,
            color: true,
            no_save: true,
            agbeeg_check: check.into(),
            ..Default::default()
        });
    }

    // This repo's semiobjwin.gba (tests/roms/semiobjwin.s).
    result.push(TestDef {
        name: "dingbat/semiobjwin".into(),
        rom_path: "tests/roms/semiobjwin.gba".into(),
        mode: tmScreenshot,
        timeout: 400, // the picture is static; 400 clears a --bios boot
        color: true,
        no_save: true,
        expected_png: "tests/roms/semiobjwin_expected.png".into(),
        ..Default::default()
    });
    result
}

// nba-emu/hw-test (BSD-3-Clause), pinned to a commit on Codeberg.
pub const NbaHwTestRev: &str = "fbc99140e06f083c0a47612467cfbb02470e56dc";
pub const NbaHwTestRoms: [(&str, &str, isize); 11] = [
    // (path, SHA-1, checks when the ROM prints no closing line)
    ("bus/128kb-boundary", "b64c89cf379dc10151369511e52790fc94623617", 18),
    ("dma/burst-into-tears", "9191fa47ef48a2a672751c4a81ab7fb4800da371", 0),
    ("dma/force-nseq-access", "fd468aad0428c73c8d400df1b1989e3523009f15", 0),
    ("dma/latch", "204f6ed5bb97e2b766b9dd486888a6d626366928", 0),
    ("dma/start-delay", "def66784ae36eddf20e813d27f68843d41385e0f", 0),
    ("haltcnt", "d91ece70fb59e53ffb92d94eccb5b3d504708751", 0),
    ("irq/irq-delay", "2e6c61b9b31d62905d353f0482b2afe79f140abd", 0),
    ("ppu/vram-mirror", "e76b52b46037e792fec61e21f654deb4e77546f0", 0),
    ("timer/reload", "9e931cc45cd7701e97bb0601718aa9c88e865e92", 0),
    ("timer/start-stop", "778a94262427df64b6707bc88075593132085034", 0),
    ("timer/tick-before-reload", "3352a9a465e1a9f37546c2815bbc25d4827b158c", 0),
];

pub fn build_nba_hwtest_tests() -> Vec<TestDef> {
    let mut result: Vec<TestDef> = Vec::new();
    for (rel, sha, checks) in NbaHwTestRoms {
        let stem = split_path_tail(rel);
        result.push(TestDef {
            name: "nba-hw-test/".to_string() + rel,
            rom_path: ensure_rom_download(
                &format!("https://codeberg.org/nba-emu/hw-test/raw/commit/{}/{}/{}.gba", NbaHwTestRev, rel, stem),
                &("nba-hw-test-".to_string() + &NbaHwTestRev[..7] + "-" + &stem + ".gba"),
                sha,
            ),
            mode: tmScreenshot,
            timeout: 600,
            color: true,
            no_save: true,
            console_verdict: true,
            console_checks: checks,
            ..Default::default()
        });
    }
    result
}

pub fn build_hwverified_tests() -> Vec<TestDef> {
    let mut result: Vec<TestDef> = Vec::new();
    for rom in [
        "msrtbit", "psrmask", "thumbcmp", "ldmuser", "pcwb", "bxdecode", "irqwin", "dmabyte", "capdma", "sweep",
        "iomap", "irqstorm",
    ] {
        result.push(TestDef {
            name: "hwverified/".to_string() + rom,
            rom_path: join("tests/roms/hwverified", &(rom.to_string() + ".gba")),
            mode: tmScreenshot,
            timeout: 600,
            color: true,
            no_save: true,
            pass_rgb: "00FF00".into(),
            ..Default::default()
        });
    }
    result
}

pub fn build_jsmolka_tests(dir: &str) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    for (group, rom) in [
        ("arm", "arm"),
        ("thumb", "thumb"),
        ("memory", "memory"),
        ("bios", "bios"),
        ("save", "none"),
        ("save", "sram"),
        ("save", "flash64"),
        ("save", "flash128"),
        ("unsafe", "unsafe"),
    ] {
        tests.push(TestDef {
            name: "jsmolka/".to_string() + rom,
            rom_path: join(&join(dir, group), &(rom.to_string() + ".gba")),
            mode: tmJsmolka,
            timeout: 600,
            ..Default::default()
        });
    }
    for (group, rom, hash) in [
        ("ppu", "hello", "6D0A0BE051BD8867"),
        ("ppu", "shades", "75702E9A20F4A272"),
        ("ppu", "stripes", "3A6AD0222561C072"),
        ("nes", "nes", "20BEB1A765920412"),
    ] {
        tests.push(TestDef {
            name: "jsmolka/".to_string() + rom,
            rom_path: join(&join(dir, group), &(rom.to_string() + ".gba")),
            mode: tmScreenshot,
            timeout: 120,
            expected_hash: hash.into(),
            color: true,
            ..Default::default()
        });
    }
    tests
}

// DenSinH/FuzzARM (GPL-3.0), pinned to a commit.
pub const FuzzArmRev: &str = "a675329cd57da48e3e406216ba2d79dd7e09ee20";

pub const FuzzArmRoms: [&str; 5] = ["ARM_DataProcessing", "ARM_Any", "THUMB_DataProcessing", "THUMB_Any", "FuzzARM"];

pub fn ensure_fuzzarm_test_roms() -> Vec<String> {
    let mut paths: Vec<String> = Vec::new();
    for rom in FuzzArmRoms {
        paths.push(ensure_rom_download(
            &("https://raw.githubusercontent.com/DenSinH/FuzzARM/".to_string() + FuzzArmRev + "/" + rom + ".gba"),
            &("fuzzarm-".to_string() + &FuzzArmRev[..7] + "-" + rom + ".gba"),
            "",
        ));
    }
    paths
}

pub fn build_fuzzarm_tests(paths: &[String]) -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    for (i, rom) in FuzzArmRoms.iter().enumerate() {
        tests.push(TestDef {
            name: "fuzzarm/".to_string() + rom,
            rom_path: paths[i].clone(),
            mode: tmFuzzArm,
            // Generous: a clean pass is ~40 frames, and each reported failure costs
            // two more (one to hold the button, one to release it).
            timeout: 20000,
            ..Default::default()
        });
    }
    tests
}

// alloncm/MagenTests (MIT), a release tag pinned.
pub const MagenRelease: &str = "0.5.0";

pub fn build_magen_tests() -> Vec<TestDef> {
    let mut tests: Vec<TestDef> = Vec::new();
    for rom in [
        "hblank_vram_dma",
        "key0_lock_after_boot",
        "mbc_oob_sram_mbc1",
        "mbc_oob_sram_mbc3",
        "mbc_oob_sram_mbc5",
        "ppu_disabled_state",
        "bg_oam_priority",
    ] {
        let path = ensure_rom_download(
            &("https://github.com/alloncm/MagenTests/releases/download/".to_string()
                + MagenRelease
                + "/"
                + rom
                + ".gbc"),
            &("magen-".to_string() + MagenRelease + "-" + rom + ".gbc"),
            "",
        );
        tests.push(TestDef {
            name: "magen/".to_string() + rom,
            rom_path: path,
            // bg_oam_priority is the one that draws rather than filling the screen.
            mode: if rom == "bg_oam_priority" { tmMagenNoRed } else { tmMagenGreen },
            // Every one of them settles by frame 60; 300 is slack, not a wait.
            timeout: 300,
            ..Default::default()
        });
    }
    tests
}

// nitro2k01/little-things-gb, pinned for windesync-validate's reference image.
pub const WindesyncRev: &str = "f6b6e957e92aeb54ac2eded9e757067da2d962dd";

// MBC30: two self-checking ROMs, each a release asset pinned by SHA-1.
pub const Mbc30TestRelease: &str = "v1.1";
pub const Mbc30TestSha: &str = "ea2061146246ec251aeec11a8822a6d4f677c471";
pub const Mbc3oTestRelease: &str = "v1.0.3";
pub const Mbc3oTestSha: &str = "482bb40be9220c1fdd77cc9e469a0c22422664b9";

pub fn build_mbc_tests() -> Vec<TestDef> {
    let zoomten = ensure_rom_download(
        &("https://github.com/ZoomTen/mbc30test/releases/download/".to_string() + Mbc30TestRelease + "/MBC3_Test.gbc"),
        &("zoomten-mbc30test-".to_string() + Mbc30TestRelease + "-MBC3_Test.gbc"),
        Mbc30TestSha,
    );
    let deltabeard = ensure_rom_download(
        &("https://github.com/deltabeard/simple-mbc3O-test/releases/download/".to_string()
            + Mbc3oTestRelease
            + "/mbc3Otest.gb"),
        &("deltabeard-simple-mbc3O-test-".to_string() + Mbc3oTestRelease + "-mbc3Otest.gb"),
        Mbc3oTestSha,
    );
    let mut tests: Vec<TestDef> = Vec::new();
    // evie's sram128: all 16 banks of a 128 KiB MBC5 SRAM, a Passed/FAILED line
    // each. The reference is the author's 6x README screenshot of a pass (one
    // pixel of window border), its two shades mapped to white and black.
    let sram_rom = ensure_rom_download(
        "https://github.com/evie-calico/sram128/releases/download/v1.0.1/sram128.gb",
        "sram128-v1.0.1.gb",
        "149a6080a55dd9ab3bc463c0223c6afd19fbdb2e",
    );
    let sram_png = ensure_rom_download(
        "https://user-images.githubusercontent.com/15271137/180015447-9d7cf536-55f4-4a7b-9d79-87e31b84c56e.png",
        "sram128-pass.png",
        "6509fac0dfe99713a3fc9a9eafafb9920c051bbf",
    );
    let mut t = shot("sram128/sram128-dmg", &sram_rom, &sram_png, 240, false, false, true, "", "");
    t.ref_sample = (1, 6);
    t.ref_grey_map = vec![(224, 255), (8, 0)];
    tests.push(t);
    for dmg in [false, true] {
        let suffix = if dmg { "-dmg" } else { "" };
        for screen in ["rom", "sram"] {
            tests.push(TestDef {
                name: "mbc30test/".to_string() + screen + suffix,
                rom_path: zoomten.clone(),
                mode: tmMbc30Test,
                mbc30_screen: screen.into(),
                dmg,
                timeout: 1200,
                ..Default::default()
            });
        }
        tests.push(TestDef {
            name: "simple-mbc3O-test".to_string() + suffix,
            rom_path: deltabeard.clone(),
            mode: tmSerial,
            serial_pass: "All banks OK".into(),
            serial_fail: "Bank check fail".into(),
            no_save: true,
            dmg,
            timeout: 300,
            ..Default::default()
        });
    }
    tests
}

/// Every deliberate skip, so "why isn't X here?" is answerable from the
/// results page. Keep in sync with the skip sites (each names its builder).
pub const NotScored: &[(&str, &str)] = &[
    (
        "blargg/oam_bug/7-timing_effect",
        concat!(
            "broken standalone build: its verbose output overruns the ",
            "$A004..$BFFF text window into the $C000 copy of its own code, so it ",
            "never reports. The shootout's test list comments it out (\"This test ",
            "is broken.\"), and DocBoy's maintainer keeps an open issue on the ",
            "hang (docboy#67, \"blargg's 7-timing_effect.gb hangs with a blank ",
            "screen (Issue #33)\"; #33 itself no longer resolves). Test 7 is ",
            "scored through `blargg/oam_bug/combined` instead. ",
            "(build_blargg_tests)",
        ),
    ),
    (
        "daid/rom_and_ram, acid/which",
        concat!(
            "ship no reference image; the shootout's ",
            "test.py gives a test with no pass image the default result INFO, not ",
            "pass/fail. (build_shootout_tests)",
        ),
    ),
    (
        "magen/oam_internal_priority",
        concat!(
            "its only stated criterion is prose (\"2 ",
            "pairs of rectangles connected or touching\") plus a SameBoy window ",
            "capture in the repo's images/ (318x295, an emulator's output, not a ",
            "hardware frame); nothing machine-checkable to score against. The ",
            "harness frame shows the same two touching pairs. (build_magen_tests)",
        ),
    ),
    (
        "mooneye/wilbertpol `ags` arms",
        concat!(
            "`ags` is AGB silicon in a different ",
            "package — the suite's own README says so — and dingbat models one AGB, ",
            "so a `-C`/`-A` token's `ags` member folds into its `agb` arm rather ",
            "than inventing a machine. Everything else those tokens name IS run: ",
            "see mooneye_machines_for. (build_mooneye_tests / build_wilbertpol_tests)",
        ),
    ),
    (
        "mooneye/wilbertpol revision 0 under a bare model token",
        concat!(
            "an open coverage gap, not a justified skip. mooneye_machines_for ",
            "runs one representative revision per bare token: `G` -> dmgABC and ",
            "mgb, `-dmg` -> dmgABC, `-cgb` and `C` -> cgbc (Gekkio) or cgbe ",
            "(wilbertpol), plus agb for `C`. The suite's README defines the ",
            "tokens by model (\"dmg = Game Boy\", \"cgb = Game Boy Color\") and ",
            "does not exclude revision 0; separate revision-0 ROMs exist only for ",
            "four Gekkio boot tests (`boot_div-dmg0`, `boot_hwio-dmg0`, ",
            "`boot_regs-dmg0`, `misc/boot_div-cgb0`), which are scored. Run at ",
            "revision 0, the 47 bare-token arms pass except, at dmg0, Gekkio ",
            "`ppu/hblank_ly_scx_timing-GS` and `ppu/vblank_stat_intr-GS` and ",
            "wilbertpol `boot_regs-dmg`, `gpu/hblank_ly_scx_timing-GS` and ",
            "`gpu/vblank_stat_intr-GS`, and at cgb0 wilbertpol `ly_lyc-C`, ",
            "`ly_lyc_0-C`, `ly_lyc_144-C`, `ly_lyc_153-C`, `ly_new_frame-C` and ",
            "`ly00_mode1_2-C`. (build_mooneye_tests / build_wilbertpol_tests)",
        ),
    ),
    (
        "gambatte `oamdma_src{FE00,FF00}_*read*` DMG rows (9)",
        concat!(
            "their verdict is uninitialised WRAM. That source fetches through the ",
            "echo, so it reads $DE00/$DF00, and a colliding CPU read gets the ",
            "DMA's latch rather than its own byte. No single fill value passes ",
            "them: they need $FF at $DE00/$DE9E and $00 at $DF00/$DF45/$DF9E, and ",
            "all-zero WRAM passes the 5 FF00 rows and fails the 4 FE00 rows. Pan ",
            "Docs says WRAM is random on power-up and GB_POWERUP_WRAM_PATTERN ",
            "honours that, so these record one console's power-up bytes, not a ",
            "rule. The non-colliding members of the same family (`busyread8000`, ",
            "`busyreadFF4B`) and every CGB arm ARE scored. (build_gambatte_rows / ",
            "gambatte_row_reads_powerup_wram)",
        ),
    ),
    (
        "gambatte `scx_during_m3_spx2{,_ds}`, `scx_attrib_during_m3_spx2_ds` CGB rows (3)",
        concat!(
            "their only disagreement is x = 0 on lines 0-7, the ",
            "object's column 6 in OBJ palette 0 colour 2, which the ROM never ",
            "writes (no OCPS/OCPD store in any of the three). Pan Docs: in CGB mode ",
            "the boot ROM leaves object colours uninitialised apart from byte 0, ",
            "and the CGB boot ROM disassembly agrees. The reference colour is a ",
            "word no ROM write sets; with that one word ",
            "in place dingbat matches all three frames, and SameBoy draws the same ",
            "pixel in its own random word. The DMG halves, `spx0`/`spx1` and the ",
            "other scx_during_m3 rows ARE scored. ",
            "(build_gambatte_rows / gambatte_row_reads_powerup_objpal)",
        ),
    ),
    (
        "gambatte's AGB column",
        concat!(
            "gambatte's runner marks it `FIXME: Actual AGB ",
            "results` and feeds it the CGB expectations, so it asserts nothing ",
            "about AGB. (build_gambatte_rows)",
        ),
    ),
    (
        "gbmicrotest: 31 ROMs that never write the $FF82 verdict byte",
        concat!(
            "scanned ",
            "all 513 bundled ROMs for `ldh ($82),a` / `ld ($ff82),a`; 482 contain one ",
            "and these 31 contain neither, so the harness would be scoring ",
            "uninitialised HRAM rather than a result. The upstream sources agree ",
            "(none of the 31 .s files calls a test_finish macro) and GateBoy's own ",
            "test list never runs them. All 31 were failing rows before the skip. ",
            "The honest suite denominator is 482. (build_gbmicrotest_tests)",
        ),
    ),
    (
        "gbmicrotest: 2 ROMs whose expected byte is unreachable",
        concat!(
            "`halt_op_dupe_delay` ",
            "wants DIV = $55 about 62 M-cycles after resetting DIV, which needs a ",
            "5,440 M-cycle HALT its own HBlank-every-line setup rules out ($55 is the ",
            "suite's scratch marker; its sibling `halt_op_dupe` is correctly written ",
            "and passes). `stat_write_glitch_l154_d` is missing the `xor a ; ",
            "ldh ($FF0F),a` its three siblings have, so it asserts IF = $E0 across a ",
            "whole frame of LCD-on time it never cleared VBlank in -- restore that ",
            "clear and it passes, strip it from `_c` at identical timing and `_c` ",
            "produces `_d`'s byte. Both are ROM ",
            "defects, not verdicts. The honest suite denominator is 480. ",
            "(build_gbmicrotest_tests)",
        ),
    ),
    (
        "scribbltests/fairylake, scribbltests/winpos",
        concat!(
            "ship no reference ",
            "image: the bundle's howto says so and upstream has only animated ",
            "GIFs; fairylake is a WIP demo and winpos is a joypad-driven WX/WY ",
            "explorer. (build_small_screenshot_tests)",
        ),
    ),
    (
        "gambatte/jpadirq_1, gambatte/jpadirq_2",
        concat!(
            "interactive observation ROMs ",
            "with no expected result: each shows a running hex count of joypad ",
            "interrupts (jpadirq_2 also the live P1 nibble while it flips the ",
            "selected group) for a person pressing buttons on hardware. The ",
            "filenames carry no `_out` verdict, gambatte's testrunner does not run ",
            "them, and gambatte's own note on them (test/hwtests/jpadirq.txt) says ",
            "a real press bounces several times on DMG and CGB, so the count for a ",
            "press has no single right value. (build_gambatte_rows)",
        ),
    ),
    (
        "gambatte root: cgb_bgp_dumper, cgb_objp_dumper, fexx_ffxx_dumper, fexx_read_reset_set_dumper, ioregs_reset_dumper, vram_dumper, wram_dumper, sram",
        concat!(
            "tools, not tests: the dumpers copy palette, ",
            "$FExx/$FFxx, I/O, VRAM or WRAM contents into cart RAM for study on ",
            "hardware, and sram writes four bytes to cart RAM and shows $00. No ",
            "`_out` verdict, no reference beside them in the bundle, and gambatte's ",
            "testrunner does not run them. (gambatte-core's test/hwtests keeps ",
            "hardware cart-RAM dumps for five of the seven dumpers; the bundle does ",
            "not ship them.) (build_gambatte_rows)",
        ),
    ),
    (
        "mbc3-tester CGB reference",
        concat!(
            "a CGB compatibility-mode capture the ",
            "harness can run (--cgb) and matches pixel-for-pixel in layout at every ",
            "CGB revision, except that its green is #7BFF4A where the howto beside ",
            "it, every mealybug `_cgb_c` capture and the boot ROM's default compat ",
            "palette ($1BEF) give #7BFF31 -- a colour no compat palette produces. ",
            "An exact row fails on those 3,825 pixels alone, so only the DMG row is ",
            "scored. (build_small_screenshot_tests)",
        ),
    ),
    (
        "mooneye/utils/ (bootrom_dumper, dump_boot_hwio)",
        concat!(
            "tools, not pass/fail ",
            "tests. bootrom_dumper waits for a boot ROM to dump and can only time out ",
            "(docs/dev/gb-failure-triage.md calls it unrecoverable); dump_boot_hwio ends ",
            "in quit_dump_mem, which sets the success byte unconditionally, so its ",
            "green row was a gate that could not fail. (build_mooneye_tests)",
        ),
    ),
    (
        "mooneye-wilbertpol utils/, logic-analysis/",
        concat!("tools and analysis ", "captures, not pass/fail tests. (build_wilbertpol_tests)",),
    ),
    (
        "DocBoy: 645 rows its own manifests disable",
        concat!(
            "`\"enabled\": false`, ",
            "so DocBoy's runner never runs them and states no verdict for them: ",
            "640 `double_speed/apu/ch4` and 2 `double_speed/apu/ch3` CGB rows, ",
            "`mbc/huc3/huc3_tick` (\"takes a long time (1 real minute)\") and two ",
            "`cgb_dmg_mode` `m3_lcdc_win_en_change_multiple_wx_*_signed_addressing_",
            "source` rows (\"glitch is different, probably uses another memory ",
            "bus\"). (build_docboy_rows)",
        ),
    ),
    (
        "alyosha `unsafe/` (3)",
        concat!(
            "expected values no console produced. The ",
            "suite's own unsafe/README.md: `prefetcher_branch_thumb_arm_2` ",
            "\"crashes on console due to the prefetcher being misaligned when ",
            "switching from thumb to arm mode\", and \"fifo_dma_disable_jam and ",
            "fifo_dma_disable_jam_2 also crash on console due to FIFO DMA being ",
            "triggered but then disabled before it starts\". Read here, the two ",
            "FIFO ROMs print \"All tests passed\" and the prefetcher ROM fails its ",
            "second check (TM0 after the Thumb `bx r2` at 0x0800019E into ARM code ",
            "at 0x080001A4, a branch from an odd halfword: expected 0x53, read ",
            "0x4E); none of the three counts either way. (build_alyosha_tests)",
        ),
    ),
    (
        "nba-hw-test: five picture ROMs",
        concat!(
            "`ppu/bgpd`, `ppu/bgx`, ",
            "`ppu/dispcnt-latch`, `ppu/greenswap` and `ppu/sprite-hmosaic` print no ",
            "verdict; each draws a picture and ships an `expected.png` that is a ",
            "photograph of a console (bgpd, greenswap: 4000x3000) or a scaled ",
            "capture with a window border (1083x724, 602x402, 2056x1480), not a ",
            "240x160 frame an exact comparison can use. (build_nba_hwtest_tests)",
        ),
    ),
    (
        "nba-hw-test: two menu ROMs",
        concat!(
            "`ppu/ram-access-timing` and ",
            "`ppu/status-irq-dma` wait at a menu for key presses, and the harness ",
            "schedules presses for Game Boy runs only (`--press`). Not run: a ",
            "coverage gap, not a judgment on the ROMs. (build_nba_hwtest_tests)",
        ),
    ),
    (
        "nba-hw-test: archive/",
        concat!(
            "the suite's own archive/README.md: ROMs ",
            "\"replaced or deemed unfit for purpose\", \"not considered to be a ",
            "part of the NBA hw-test suite anymore\". (build_nba_hwtest_tests)",
        ),
    ),
    (
        "DocBoy manifests: 717 vendored ROMs of other suites",
        concat!(
            "everything outside `docboy/` in its manifests (blargg, mooneye, ",
            "gbmicrotest, mealybug, SameSuite, daid, magen, acid2, ",
            "little-things-gb, hacktix, firstwhite, rtc3test, cpp, zoomten, ",
            "tepples) but the 8 SameSuite ROMs DocBoy edited. Those suites are ",
            "scored from their upstream releases in the sections above, each by ",
            "its own author's verdict; DocBoy's entries re-check them against ",
            "DocBoy's own frame dumps. The 8 edits ",
            "(`samesuite/apu/channel_1/*-cgbE`, expectations rewritten for CPU ",
            "CGB E) are DocBoy rows, scored but for ",
            "`channel_1_sweep_restart_2-cgbE` (its own entry). ",
            "(build_docboy_rows)",
        ),
    ),
    (
        "DocBoy: the KEY1 switch's IME-set leaf (8)",
        concat!(
            "`{,double_speed_}stop_key1_joypad0_interrupt1_ime1_*_div_round1`: ",
            "`EI; STOP` with a request pending; DocBoy wants the divider held 8 ",
            "T. AGE `speed-switch/caution/spsw-interrupts-cgbE` (source header: ",
            "\"Verified: 2022-02-11 pass: CPU CGB E - CPU-CGB-06\"), scored and ",
            "passing here, runs the same sequence and needs 4 ",
            "(`spsw_irq_leaf_hold_short`): with an 8 T hold all 8 DocBoy rows ",
            "pass and exactly that AGE row breaks. The two ROMs disagree by one ",
            "M-cycle. (AGE's own runner blacklists `speed-switch/caution`; its ",
            "WARNING.md reports the author's CGB E unstable for a while after ",
            "running those ROMs several times in a row.) Pan Docs' STOP chart ",
            "does not settle it: the rendered `imgs/stop_diagram.svg` puts \"The ",
            "CPU glitches non-deterministically\" on IME disabled, the older ",
            "`imgs/gb_stop.png` in the same repo on IME enabled. The IME-clear ",
            "leaf beside it IS scored. (build_docboy_rows, DocboyNotScored)",
        ),
    ),
    (
        "DocBoy: a joypad interrupt on key release (3)",
        concat!(
            "`joypad_{buttons,dpad}_interrupt_release` want the interrupt when ",
            "the key is let go, and ",
            "`cpu/interactive_visual/stop_immediate_exit_joypad_interrupt` wants ",
            "a release to end a STOP (its comment, the only one on bounce: \"even ",
            "on button release, because of switch bouncing\"), while ",
            "`joypad_keep_pressed_interrupt` wants exactly one interrupt for a ",
            "held press. Pan Docs (\"INT $60\") raises it on a high-to-low edge; ",
            "gambatte's hardware note (test/hwtests/jpadirq.txt) has transitions ",
            "\"multiple times per button press/release\", so release bounce is ",
            "real but its count varies. Here the two release rows read the fail ",
            "value and the STOP row never reports ($FFF0 stays $00). ",
            "(build_docboy_rows, DocboyNotScored)",
        ),
    ),
    (
        "DocBoy: $FEA0-$FEFF as RAM on the CGB E (29)",
        concat!(
            "13 rows in `cgb/memory` and 13 in `cgb_dmg_mode/memory` write the ",
            "area outside modes 2/3 and read it back as RAM, `$FEC0-$FEFF` ",
            "repeating 16 bytes. Pan Docs (\"FEA0-FEFF range\") gives that kind ",
            "of answer only to CGB revisions 0-D (\"a unique RAM area, but is ",
            "masked with a revision-specific value\"), and has CGB E, AGB, AGS ",
            "and GBP return the high nibble of the low address byte twice, which ",
            "dingbat follows. Under dingbat's CGB D model 14 of the 26 memory ",
            "rows pass. Three ",
            "`cgb/hdma/gdma_source_wram_dma_source_ram_{160,256,480_bytes_overflow}` ",
            "rows compare `$FE00-$FEFF` after an OAM DMA beside a GDMA: OAM ",
            "matches byte for byte and only `$FEA0-$FEFF` differs. Settling it ",
            "needs a CGB E with a real cart (a flashcart answers for that range ",
            "itself, docs/dev/hwprobe-questions.md). The two read-while-blocked ",
            "rows per manifest ($FF) ARE scored. (build_docboy_rows, ",
            "DocboyNotScored)",
        ),
    ),
    (
        "DocBoy: `boot_hram` (4)",
        concat!(
            "3 ROMs (dmg, cgb, cgb_dmg_mode; the dmg manifest lists its ROM ",
            "twice) expect `$FFFE` = $4C (dmg) or $C0 (cgb, cgb_dmg_mode). Every ",
            "other byte they check matches what Nintendo's boot ROMs leave ",
            "(dingbat's skip-boot carries it); no boot ROM writes `$FFFE`, and ",
            "DocBoy's source says \"FFFE seems to be hardcoded to C0 even before ",
            "boot rom\" (4C on the DMG). Pan Docs (\"Power Up Sequence\"): \"The ",
            "console's WRAM and HRAM are random on power-up.\" ",
            "(build_docboy_rows, DocboyNotScored)",
        ),
    ),
    (
        "DocBoy: an MBC3 RTC latch on a bit-0 rising edge only (3)",
        concat!(
            "`mbc3_rtc_latch_{0_to_2,1_to_0,1_to_1}`: DocBoy latches on a rising ",
            "edge of bit 0 (0->1, 0->3 and 4->3 latch, the scored `0_to_1`, ",
            "`0_to_3`, `4_to_3`; 0->2, 1->0 and 1->1 do not). The scored Shootout ",
            "row `cpp/latch-rtc-test` has low->low, high->low and high->high ",
            "writes all latching in its reference, and dingbat latches on any ",
            "write to `$6000-$7FFF` (mbc3.rs): a bit-0 rule passes DocBoy's 3 ",
            "and fails that row. Provenance as known: the capture's author states ",
            "it was run on his own flashcart with a real MBC3+RTC chip; DocBoy's ",
            "maintainer runs an Everdrive X7. (build_docboy_rows, ",
            "DocboyNotScored)",
        ),
    ),
    (
        "DocBoy: fresh cart RAM reading $FF (1)",
        concat!(
            "`dmg/mbc/mbc1/mbc1_initial_ram` wants every byte of a new MBC1 ",
            "cart's RAM to read $FF before anything is written. Pan Docs (\"Power ",
            "Up Sequence\"): \"external RAM in the cartridge, when present, ",
            "usually contains random garbage data when first powered on.\" No ",
            "suite in the tree reads cart RAM before writing it; mooneye's ",
            "`emulator-only/mbc1/ram_*` read it disabled ($FF, open bus) and ",
            "clear it first. dingbat keeps $00 for a cart with no save file; $FF ",
            "stays an open choice (it would change every new save's first ",
            "boot). (build_docboy_rows, DocboyNotScored)",
        ),
    ),
    (
        "DocBoy: SameSuite `channel_1_sweep_restart_2` rewritten for CGB E (1)",
        concat!(
            "`cgb/samesuite/apu/channel_1/channel_1_sweep_restart_2-cgbE`: ",
            "DocBoy's maintainer rebuilt SameSuite's ROM with a new expectation ",
            "(docboy ccb5b248, \"Update samesuite tests roms not even passing on ",
            "real hardware\"; its bytes differ from the bundle's). It fails here, ",
            "while upstream `channel_1_sweep_restart_2`, scored on CGB E in ",
            "SameSuite APU, passes, and SameSuite's apu README says \"CPU-CGB-E – ",
            "passes all tests\": two CGB E claims for one test that cannot both ",
            "be met. The other 7 edited ROMs are scored. (build_docboy_rows, ",
            "DocboyNotScored)",
        ),
    ),
];
