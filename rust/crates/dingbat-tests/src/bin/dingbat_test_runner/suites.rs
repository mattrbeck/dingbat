//! dingbat_test_runner.nim lines 2630-3578: the aggregated suites (dbsuite,
//! SingleStepTests, the mGBA suite, gambatte, DocBoy) and their detail pages.

use crate::*;
use std::collections::HashMap;
use std::sync::LazyLock;

#[derive(Clone, Debug, Default)]
pub struct DbsuiteCase {
    pub name: String,   // "<suite>/<case>"
    pub status: String, // PASS FAIL TIMEOUT CRASH SKIP, or "NOT REACHED"
    pub detail: String, // "got=.. exp=.." as the ROM printed it
}

#[derive(Clone, Debug, Default)]
pub struct DbsuiteGroup {
    pub name: String,
    pub passes: isize,
    pub total: isize,
    pub cases: Vec<DbsuiteCase>,
}

fn or_die<T>(r: Result<T, String>, kind: &str) -> T {
    match r {
        Ok(v) => v,
        Err(e) => unhandled(e, kind),
    }
}

pub fn run_dbsuite(
    harness: &str,
    previous: &HashMap<String, bool>,
    previous_counts: &HashMap<String, isize>,
    regressions: &mut Vec<String>,
    groups: &mut Vec<DbsuiteGroup>,
    bios_path: &str,
) -> SuiteResults {
    println!("\n=== {} ===", DbsuiteSuiteName);
    let rom = join(&join(&join("tests", "roms"), "dbsuite"), "dbsuite.gba");
    let mut cmd = format!("{} {} --mode=mgba-suite --timeout=20000", quote_shell(harness), quote_shell(&rom));
    if bios_path.len() > 0 {
        cmd.push_str(&format!(" --bios={}", quote_shell(bios_path)));
    }
    let (output, _) = exec_cmd_ex(&cmd, false);
    let mut reported: HashMap<String, DbsuiteCase> = HashMap::new();
    for line in split_lines(&output) {
        let s = strip(&line);
        if !s.starts_with("DBSUITE case ") {
            continue;
        }
        let words = split_whitespace(&s["DBSUITE case ".len()..]);
        if words.len() < 2 {
            continue;
        }
        reported.insert(
            words[0].clone(),
            DbsuiteCase { name: words[0].clone(), status: words[1].clone(), detail: words[2..].join(" ") },
        );
    }
    let listing = or_die(
        parse_json(&read_file(&join(&join(&join("tests", "roms"), "dbsuite"), "cases.json"))),
        "JsonParsingError",
    );
    let mut order: Vec<String> = Vec::new();
    let mut by_suite: HashMap<String, DbsuiteGroup> = HashMap::new();
    for c in or_die(listing.at("cases"), "KeyError").items() {
        let suite = or_die(c.at("suite"), "KeyError").get_str();
        let name = suite.clone() + "/" + &or_die(c.at("name"), "KeyError").get_str();
        if !by_suite.contains_key(&suite) {
            order.push(suite.clone());
            by_suite.insert(suite.clone(), DbsuiteGroup { name: suite.clone(), ..Default::default() });
        }
        let got = reported.get(&name).cloned().unwrap_or_else(|| DbsuiteCase {
            name: name.clone(),
            status: "NOT REACHED".into(),
            detail: "the run stopped before this case".into(),
        });
        if let Some(g) = by_suite.get_mut(&suite) {
            g.total += 1;
            if got.status == "PASS" {
                g.passes += 1;
            }
            g.cases.push(got);
        }
    }
    let mut results: Vec<TestResult> = Vec::new();
    for suite in &order {
        let g = by_suite[suite].clone();
        groups.push(g.clone());
        let all_pass = g.passes == g.total;
        let short_name = "dbsuite/".to_string() + suite;
        println!("  [{}] {} - {}/{} passed", if all_pass { "PASS" } else { "FAIL" }, short_name, g.passes, g.total);
        for c in &g.cases {
            if c.status != "PASS" {
                println!("      {} {} {}", c.status, c.name, c.detail);
            }
        }
        results.push(TestResult {
            name: short_name.clone(),
            passed: all_pass,
            output: format!("{}/{} passed", g.passes, g.total),
            always_detail: true,
            ..Default::default()
        });
        if was_passing(previous, DbsuiteSuiteName, &short_name) && !all_pass {
            regressions.push(short_name);
        } else if previous_counts.contains_key(&short_name) && g.passes < previous_counts[&short_name] {
            regressions.push(format!("{} ({} -> {} passing)", short_name, previous_counts[&short_name], g.passes));
        }
    }
    SuiteResults { suite_name: DbsuiteSuiteName.into(), results }
}

pub fn generate_dbsuite_detail_md(groups: &[DbsuiteGroup]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("# dbsuite - Detailed Results".into());
    lines.push("".into());
    lines.push(provenance_line());
    lines.push("".into());
    lines.push(
        concat!(
            "tests/roms/dbsuite/dbsuite.gba (cartridge build) in dingbat. Every ",
            "expected value is an AGB SP (AGS-001) answer; each case's source ",
            "comment in tests/roms/dbsuite/ gives its provenance. A case that is not ",
            "PASS here is dingbat disagreeing with the console."
        )
        .into(),
    );
    lines.push("".into());
    let mut p = 0isize;
    let mut t = 0isize;
    for g in groups {
        p += g.passes;
        t += g.total;
    }
    lines.push(format!("**Total: {}/{}**", p, t));
    lines.push("".into());
    for g in groups {
        lines.push(format!("## {} ({}/{})", g.name, g.passes, g.total));
        lines.push("".into());
        let bad: Vec<&DbsuiteCase> = g.cases.iter().filter(|it| it.status != "PASS").collect();
        if bad.len() == 0 {
            lines.push("All pass.".into());
        } else {
            lines.push("| Case | Status | Got / expected |".into());
            lines.push("|------|--------|----------------|".into());
            for c in bad {
                lines.push(format!("| {} | {} | {} |", c.name, c.status, c.detail.replace('|', "/")));
            }
        }
        lines.push("".into());
    }
    lines.join("\n")
}

// ---- SingleStepTests: per-instruction CPU vectors ----
// Pinned to commits: bumping either is a re-baseline. tests/README.md,
// "SingleStepTests", has the scoring rules and the known divergences.
pub const Sm83TestsRev: &str = "f9c30210245dd691661db39f5ace022c465ecc2f";
pub const Arm7tdmiTestsRev: &str = "e3097d88d428752736b949d94c094d5da50f0db6";
pub const Arm7tdmiPrefixBytes: i64 = 2 * 1024 * 1024;
pub const Arm7tdmiFiles: [&str; 45] = [
    "arm_b_bl",
    "arm_bx",
    "arm_cdp",
    "arm_data_proc_immediate",
    "arm_data_proc_immediate_shift",
    "arm_data_proc_register_shift",
    "arm_ldm_stm",
    "arm_ldr_str_immediate_offset",
    "arm_ldr_str_register_offset",
    "arm_ldrh_strh",
    "arm_ldrsb_ldrsh",
    "arm_mcr_mrc",
    "arm_mrs",
    "arm_msr_imm",
    "arm_msr_reg",
    "arm_mul_mla",
    "arm_mull_mlal",
    "arm_stc_ldc",
    "arm_swi",
    "arm_swp",
    "thumb_add_cmp_mov_hi",
    "thumb_add_sp_or_pc",
    "thumb_add_sub",
    "thumb_add_sub_sp",
    "thumb_b",
    "thumb_bcc",
    "thumb_bl_blx_prefix",
    "thumb_bl_suffix",
    "thumb_bx",
    "thumb_data_proc",
    "thumb_ldm_stm",
    "thumb_ldr_pc_rel",
    "thumb_ldr_str_imm_offset",
    "thumb_ldr_str_reg_offset",
    "thumb_ldr_str_sp_rel",
    "thumb_ldrb_strb_imm_offset",
    "thumb_ldrh_strh_imm_offset",
    "thumb_ldrh_strh_reg_offset",
    "thumb_ldrsb_strb_reg_offset",
    "thumb_ldrsh_ldrsb_reg_offset",
    "thumb_lsl_lsr_asr",
    "thumb_mov_cmp_add_sub",
    "thumb_push_pop",
    "thumb_swi",
    "thumb_undefined_bcc",
];

pub static SingleStepCacheDir: LazyLock<String> = LazyLock::new(|| {
    let env = get_env("DINGBAT_SINGLESTEP_CACHE");
    if env.len() > 0 { env } else { join(&join(&get_home_dir(), ".cache"), "dingbat-singlestep") }
});

pub fn ensure_sm83_vectors() -> String {
    join(&ensure_github_tree("SingleStepTests/sm83", Sm83TestsRev, "sm83", &SingleStepCacheDir), "v1")
}

pub fn ensure_arm7tdmi_vectors() -> String {
    let result = join(&SingleStepCacheDir, "arm7tdmi-")
        + &Arm7tdmiTestsRev[..7]
        + "-"
        + &(Arm7tdmiPrefixBytes / (1024 * 1024)).to_string()
        + "m";
    create_dir(&result);
    let mut announced = false;
    for f in Arm7tdmiFiles {
        let path = join(&result, f) + ".json.bin";
        if file_exists(&path) && get_file_size(&path) == Arm7tdmiPrefixBytes {
            continue;
        }
        if !announced {
            println!(
                "Downloading SingleStepTests/ARM7TDMI (first {} MB of each file)...",
                Arm7tdmiPrefixBytes / (1024 * 1024)
            );
            announced = true;
        }
        download_file(
            &("https://raw.githubusercontent.com/SingleStepTests/ARM7TDMI/".to_string()
                + Arm7tdmiTestsRev
                + "/v1/"
                + f
                + ".json.bin"),
            &(path.clone() + ".part"),
            Arm7tdmiPrefixBytes as isize,
        );
        move_file(&(path.clone() + ".part"), &path);
    }
    result
}

#[derive(Clone, Debug, Default)]
pub struct SstRow {
    pub name: String,
    pub cases: isize,
    pub pass: isize,
    pub state: isize,
    pub bus: isize,
    pub access: isize,
    pub known: Vec<(isize, String)>,
}

pub fn sst_group(suite: &str, stem: &str) -> String {
    if suite == "arm7tdmi" {
        return "arm7tdmi/".to_string() + stem;
    }
    if stem.starts_with("cb_") {
        let op = or_die(parse_hex_int(&stem[3..]), "ValueError");
        return "sm83/".to_string()
            + match op >> 6 {
                0 => "CB 00-3F (rotate, shift, SWAP)",
                1 => "CB 40-7F (BIT)",
                2 => "CB 80-BF (RES)",
                _ => "CB C0-FF (SET)",
            };
    }
    let c = (stem.as_bytes()[0] as char).to_ascii_uppercase();
    format!("sm83/{}0-{}F", c, c)
}

pub fn run_singlestep_suite(
    suite: &str,
    title: &str,
    vector_dir: &str,
    previous: &HashMap<String, bool>,
    previous_counts: &HashMap<String, isize>,
    regressions: &mut Vec<String>,
    detail: &mut Vec<(String, Vec<SstRow>)>,
) -> SuiteResults {
    println!("\n=== {} ===", title);
    let exe = join(&get_current_dir(), "singlestep_test");
    if !file_exists(&exe) {
        println!("Error: singlestep_test not found. Run 'nimble test_build' first.");
        std::process::exit(1);
    }
    let (output, code) = exec_cmd_ex(&format!("{} {} {}", quote_shell(&exe), suite, quote_shell(vector_dir)), true);
    if code != 0 {
        println!("singlestep_test {} exited {}:\n{}", suite, code, output);
        std::process::exit(1);
    }
    let mut rows: Vec<SstRow> = Vec::new();
    let mut index: HashMap<String, usize> = HashMap::new();
    let pi = |s: &str| or_die(parse_int(s), "ValueError");
    for line in split_lines(&output) {
        let w = split_whitespace(&line);
        if w.len() >= 8 && w[0] == "SST" {
            let g = sst_group(suite, &w[2]);
            if !index.contains_key(&g) {
                index.insert(g.clone(), rows.len());
                rows.push(SstRow { name: g.clone(), ..Default::default() });
            }
            let r = &mut rows[index[&g]];
            r.cases += pi(&w[3]);
            r.pass += pi(&w[4]);
            r.state += pi(&w[5]);
            r.bus += pi(&w[6]);
            r.access += pi(&w[7]);
        } else if w.len() >= 5 && w[0] == "KNOWN" {
            let g = sst_group(suite, &w[2]);
            let n = pi(&w[3]);
            let why = w[4..].join(" ");
            let ix = match index.get(&g) {
                Some(&ix) => ix,
                None => unhandled(format!("key not found: {}", g), "KeyError"),
            };
            let r = &mut rows[ix];
            let mut merged = false;
            for k in r.known.iter_mut() {
                if k.1 == why {
                    k.0 += n;
                    merged = true;
                }
            }
            if !merged {
                r.known.push((n, why));
            }
        }
    }
    if rows.len() == 0 {
        println!("singlestep_test reported nothing:\n{}", output);
        std::process::exit(1);
    }
    let mut results: Vec<TestResult> = Vec::new();
    for r in &rows {
        let mut known = 0isize;
        for k in &r.known {
            known += k.0;
        }
        // Green when every failure is a known divergence; the pass count is
        // gated as well (load_singlestep_counts).
        let ok = r.pass + known == r.cases;
        let unexplained = r.cases - r.pass - known;
        // "<pass>/<cases> passed" stands alone: load_previous_counts reads the
        // word before a bare "passed".
        let mut txt = format!("{}/{} passed", r.pass, r.cases);
        let mut notes: Vec<String> = Vec::new();
        if known > 0 {
            notes.push(format!("{} known divergence", known) + if known == 1 { "" } else { "s" });
        }
        if unexplained > 0 {
            notes.push(format!("{} unexplained", unexplained));
        }
        if notes.len() > 0 {
            txt.push_str(&(" (".to_string() + &notes.join(", ") + ")"));
        }
        println!("  [{}] {} - {}", if ok { "PASS" } else { "FAIL" }, r.name, txt);
        results.push(TestResult {
            name: r.name.clone(),
            passed: ok,
            output: txt,
            always_detail: true,
            ..Default::default()
        });
        if was_passing(previous, title, &r.name) && !ok {
            regressions.push(r.name.clone());
        } else if previous_counts.contains_key(&r.name) && r.pass < previous_counts[&r.name] {
            regressions.push(format!("{} ({} -> {} passing)", r.name, previous_counts[&r.name], r.pass));
        }
    }
    detail.push((title.to_string(), rows));
    SuiteResults { suite_name: title.to_string(), results }
}

pub fn generate_singlestep_detail_md(detail: &[(String, Vec<SstRow>)]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("# SingleStepTests - Detailed Results".into());
    lines.push("".into());
    lines.push(
        format!("SingleStepTests/sm83 at `{}` (every case) and ", &Sm83TestsRev[..7])
            + &format!("SingleStepTests/ARM7TDMI at `{}` (the first ", &Arm7tdmiTestsRev[..7])
            + &format!("{} MB of each file), run by ", Arm7tdmiPrefixBytes / (1024 * 1024))
            + concat!(
                "`singlestep_test` on the CPU cores. A case passes when the final ",
                "registers and memory and the bus sequence all agree; ARM7TDMI also ",
                "scores each access's N/S type. Known divergences are failures where ",
                "dingbat follows the console or the documentation, or the encoding is ",
                "UNPREDICTABLE; tests/README.md, \"SingleStepTests\", gives the evidence ",
                "for each."
            ),
    );
    lines.push("".into());
    for (title, rows) in detail {
        lines.push("## ".to_string() + title);
        lines.push("".into());
        lines.push("| Row | Cases | Pass | State | Bus | Access | Known divergences |".into());
        lines.push("|-----|-------|------|-------|-----|--------|-------------------|".into());
        for r in rows {
            let mut ks: Vec<String> = Vec::new();
            for k in &r.known {
                ks.push(format!("{} {}", k.0, k.1));
            }
            lines.push(
                format!("| {} | {} | {} | {} | {} | ", r.name, r.cases, r.pass, r.state, r.bus)
                    + &format!("{} | {} |", r.access, ks.join("; ")),
            );
        }
        lines.push("".into());
    }
    lines.join("\n")
}

pub fn run_mgba_suite(
    harness: &str,
    previous: &HashMap<String, bool>,
    regressions: &mut Vec<String>,
    detail: &mut Vec<MgbaSuiteDetail>,
    bios_path: &str,
) -> SuiteResults {
    println!("\n=== GBA - mGBA Test Suite ===");
    // The suite ROM tracks mattrbeck/mgba-suite-auto's LATEST release, so the
    // sha1 is what tests/results_mgba_suite.md was baselined on; a mismatch is
    // a loud warning, not a failure (docs/dev/mgba-suite-verdicts.md).
    const MgbaSuiteSha1: &str = "35d330ee6b6ab0004c473d0f62c2c91b2f34f60a";
    let rom_path = ensure_rom_download(
        "https://github.com/mattrbeck/mgba-suite-auto/releases/latest/download/suite.gba",
        "mgba-suite.gba",
        MgbaSuiteSha1,
    );
    let mut cmd = format!("{} {} --mode=mgba-suite --timeout=36000", quote_shell(harness), quote_shell(&rom_path));
    if bios_path.len() > 0 {
        cmd.push_str(&format!(" --bios={}", quote_shell(bios_path)));
    }
    let (output, code) = exec_cmd_ex(&cmd, false);
    let mut results: Vec<TestResult> = Vec::new();
    let mut current_suite = String::new();
    let mut current_tests: Vec<MgbaTestDetail> = Vec::new();
    let mut pending_fail = false;
    let mut seen_suites: Vec<String> = Vec::new();
    for line in split_lines(&strip(&output)) {
        let stripped = strip(&line);
        if stripped.len() == 0 {
            continue;
        }
        if stripped.starts_with("BEGIN: ") {
            let name = stripped[7..].to_string();
            if seen_suites.contains(&name) {
                break; // Suite is looping; stop after first complete pass
            }
            current_suite = name;
            current_tests = Vec::new();
            pending_fail = false;
        } else if stripped.starts_with("END: ") {
            let counts = &stripped[5..];
            let parts: Vec<&str> = counts.split('/').collect();
            if parts.len() == 2 {
                let passes = or_die(parse_int(&strip(parts[0])), "ValueError");
                let total = or_die(parse_int(&strip(parts[1])), "ValueError");
                let passed = passes == total;
                let status = if passed { "PASS" } else { "FAIL" };
                println!("  [{}] mgba-suite/{} - {}/{} passed", status, current_suite, passes, total);
                results.push(TestResult {
                    name: "mgba-suite/".to_string() + &current_suite,
                    passed,
                    output: format!("{}/{} passed", passes, total),
                    ..Default::default()
                });
                detail.push(MgbaSuiteDetail {
                    name: current_suite.clone(),
                    passes,
                    total,
                    tests: current_tests.clone(),
                    ..Default::default()
                });
                if was_passing(previous, "GBA - mGBA Test Suite", &("mgba-suite/".to_string() + &current_suite))
                    && !passed
                {
                    regressions.push("mgba-suite/".to_string() + &current_suite);
                }
                seen_suites.push(current_suite.clone());
            }
            pending_fail = false;
        } else if stripped.starts_with("PASS: ") {
            current_tests.push(MgbaTestDetail { name: stripped[6..].to_string(), passed: true, ..Default::default() });
            pending_fail = false;
        } else if stripped.starts_with("FAIL: ") {
            current_tests.push(MgbaTestDetail { name: stripped[6..].to_string(), passed: false, ..Default::default() });
            pending_fail = true;
        } else if pending_fail && stripped.ends_with(": FAIL") {
            // "DMA0 16: Got 0x00001DB2 vs 0x0000FACE: FAIL" -> actual/expected from "Got X vs Y"
            if let Some(colon_pos) = stripped.find(": ") {
                if current_tests.len() > 0 && stripped.len() >= colon_pos + 2 + 7 {
                    // strip ": FAIL", collapse ws
                    let reason = split_whitespace(&stripped[colon_pos + 2..stripped.len() - 6]).join(" ");
                    if reason.starts_with("Got ") && reason.contains(" vs ") {
                        let inner = &reason[4..]; // strip "Got "
                        let vs_pos = inner.find(" vs ").unwrap();
                        // misc-edge.c alone passes (expected, value) to doResult; un-swap it
                        // here (docs/dev/mgba-suite-verdicts.md).
                        let swapped = current_suite.starts_with("Misc");
                        let last = current_tests.len() - 1;
                        current_tests[last].actual =
                            if swapped { inner[vs_pos + 4..].to_string() } else { inner[..vs_pos].to_string() };
                        current_tests[last].expected =
                            if swapped { inner[..vs_pos].to_string() } else { inner[vs_pos + 4..].to_string() };
                    } else {
                        let last = current_tests.len() - 1;
                        current_tests[last].actual = reason;
                    }
                }
            }
            pending_fail = false;
        }
    }
    // If a suite was started but never finished (timeout), record it
    if current_suite.len() > 0
        && (results.len() == 0 || results[results.len() - 1].name != "mgba-suite/".to_string() + &current_suite)
    {
        println!("  [TIMEOUT] mgba-suite/{}", current_suite);
        results.push(TestResult {
            name: "mgba-suite/".to_string() + &current_suite,
            passed: false,
            output: "timed out".into(),
            timed_out: true,
            ..Default::default()
        });
        detail.push(MgbaSuiteDetail {
            name: current_suite.clone(),
            tests: current_tests,
            timed_out: true,
            ..Default::default()
        });
    }
    SuiteResults { suite_name: "GBA - mGBA Test Suite".into(), results }
}

pub fn generate_mgba_detail_md(details: &[MgbaSuiteDetail]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("# mGBA Test Suite - Detailed Results".into());
    lines.push("".into());
    lines.push("*Generated: ".to_string() + &now_formatted() + "*");
    lines.push("".into());
    let mut total_pass = 0isize;
    let mut total_all = 0isize;
    for suite in details {
        total_pass += suite.passes;
        total_all += suite.total;
        let status = if suite.timed_out {
            " (timed out)".to_string()
        } else if suite.passes == suite.total {
            String::new()
        } else {
            format!(" ({}/{} passed)", suite.passes, suite.total)
        };
        lines.push("## ".to_string() + &suite.name + &status);
        lines.push("".into());
        let failures: Vec<&MgbaTestDetail> = suite.tests.iter().filter(|it| !it.passed).collect();
        if suite.timed_out {
            lines.push("Suite did not complete (emulator timed out).".into());
            lines.push("".into());
        } else if failures.len() == 0 {
            lines.push("All tests passed.".into());
            lines.push("".into());
        } else {
            lines.push(format!("{}/{} tests passed, {} failed:", suite.passes, suite.total, failures.len()));
            lines.push("".into());
            lines.push("| Test | Actual | Expected |".into());
            lines.push("|------|--------|----------|".into());
            for t in failures {
                lines.push("| ".to_string() + &t.name + " | " + &t.actual + " | " + &t.expected + " |");
            }
            lines.push("".into());
        }
    }
    if total_all > 0 {
        lines.push("## Summary".into());
        lines.push("".into());
        lines.push(format!("- **Total:** {}", total_all));
        lines.push(format!("- **Pass:** {}", total_pass));
        lines.push(format!("- **Fail:** {}", total_all - total_pass));
        lines.push("".into());
    }
    lines.join("\n")
}

// ==================== gambatte ====================
// sinamas' gambatte suite from the game-boy-test-roms bundle; filename rules
// and scoring in tests/README.md. Reported per subdirectory; detail in
// tests/results_gambatte.md.

#[derive(Clone, Debug, Default)]
pub struct GambatteRow {
    pub dev: String,      // "dmg" | "cgb"
    pub kind: String,     // "hex" | "png" | "audio"
    pub expected: String, // hex string, the reference PNG's path, or "0"/"1"
    pub rom: String,
    pub group: String, // top-level directory under gambatte/
    pub name: String,  // display name, unique per row
}

#[derive(Clone, Debug, Default)]
pub struct GambatteGroup {
    pub name: String,
    pub passes: isize,
    pub total: isize,
    pub failures: Vec<(String, String)>, // (row name, detail)
}

pub fn gambatte_hex_prefix(tail: &str) -> String {
    let mut result = String::new();
    for c in tail.chars() {
        if c.is_ascii_hexdigit() {
            result.push(c);
        } else {
            break;
        }
    }
    result
}

pub fn gambatte_row_reads_powerup_wram(stem: &str) -> bool {
    if !(stem.starts_with("oamdma_srcFE00_") || stem.starts_with("oamdma_srcFF00_")) {
        return false;
    }
    for target in ["read0000", "readA000", "readC000", "readFE00", "readFE45"] {
        if stem.contains(target) {
            return true;
        }
    }
    false
}

pub fn gambatte_row_reads_powerup_objpal(stem: &str) -> bool {
    ["scx_during_m3_spx2", "scx_during_m3_spx2_ds", "scx_attrib_during_m3_spx2_ds"].contains(&stem)
}

pub fn build_gambatte_rows(gambatte_dir: &str) -> Vec<GambatteRow> {
    let mut rows: Vec<GambatteRow> = Vec::new();
    let mut roms: Vec<String> = Vec::new();
    for path in walk_dir_rec(gambatte_dir, false) {
        if path.ends_with(".gb") || path.ends_with(".gbc") {
            roms.push(path);
        }
    }
    roms.sort();
    for rom in &roms {
        let rel = relative_path(rom, gambatte_dir);
        let group = if rel.contains('/') { rel.split('/').next().unwrap().to_string() } else { "(root)".into() };
        let fname = extract_filename(rom);
        let stem = change_file_ext(&fname, "");
        // Device markers, in gambatte's own precedence order.
        let mut dmg_marker = "";
        let mut cgb_marker = "";
        if stem.contains("dmg08_cgb04c_out") {
            dmg_marker = "dmg08_cgb04c_out";
            cgb_marker = "dmg08_cgb04c_out";
        } else if stem.contains("dmg08_out") {
            dmg_marker = "dmg08_out";
            if stem.contains("cgb04c_out") {
                cgb_marker = "cgb04c_out";
            }
        } else if stem.contains("_out") {
            cgb_marker = "_out";
        }
        for (dev, marker) in [("dmg", dmg_marker), ("cgb", cgb_marker)] {
            if marker.len() == 0 {
                continue;
            }
            let tail = &fname[fname.find(marker).unwrap() + marker.len()..];
            if tail.starts_with("audio0") || tail.starts_with("audio1") {
                // Audio verdict: the final frame's mix is constant (0) or not (1).
                rows.push(GambatteRow {
                    dev: dev.into(),
                    kind: "audio".into(),
                    expected: (tail.as_bytes()[5] as char).to_string(),
                    rom: rom.clone(),
                    group: group.clone(),
                    name: change_file_ext(&rel, "") + " [" + dev + ", audio]",
                });
                continue;
            }
            if dev == "dmg" && gambatte_row_reads_powerup_wram(&stem) {
                continue; // verdict is uninitialised WRAM; recorded in NotScored
            }
            let expected = gambatte_hex_prefix(tail);
            if expected.len() == 0 {
                continue;
            }
            rows.push(GambatteRow {
                dev: dev.into(),
                kind: "hex".into(),
                expected: to_upper_ascii(&expected),
                rom: rom.clone(),
                group: group.clone(),
                name: change_file_ext(&rel, "") + " [" + dev + "]",
            });
        }
        // Reference-image rows. A shared _dmg08_cgb04c.png scores both devices.
        let base = change_file_ext(rom, "");
        let both = base.clone() + "_dmg08_cgb04c.png";
        let mut png_for: Vec<(&str, String)> = Vec::new();
        if file_exists(&both) {
            png_for = vec![("dmg", both.clone()), ("cgb", both.clone())];
        } else {
            if file_exists(&(base.clone() + "_dmg08.png")) {
                png_for.push(("dmg", base.clone() + "_dmg08.png"));
            }
            if file_exists(&(base.clone() + "_cgb04c.png")) {
                png_for.push(("cgb", base.clone() + "_cgb04c.png"));
            }
        }
        for (dev, png) in png_for {
            if dev == "cgb" && gambatte_row_reads_powerup_objpal(&stem) {
                continue; // pixel 0 is uninitialised OBJ palette RAM; in NotScored
            }
            rows.push(GambatteRow {
                dev: dev.into(),
                kind: "png".into(),
                expected: png,
                rom: rom.clone(),
                group: group.clone(),
                name: change_file_ext(&rel, "") + " [" + dev + ", png]",
            });
        }
    }
    rows
}

pub fn run_gambatte_suite(
    harness: &str,
    previous: &HashMap<String, bool>,
    previous_counts: &HashMap<String, isize>,
    regressions: &mut Vec<String>,
    groups: &mut Vec<GambatteGroup>,
    gb_test_roms_dir: &str,
) -> SuiteResults {
    println!("\n=== Game Boy - gambatte ===");
    let gambatte_dir = join(gb_test_roms_dir, "gambatte");
    if !dir_exists(&gambatte_dir) {
        println!("  Warning: gambatte directory not found in game-boy-test-roms");
        return SuiteResults { suite_name: "Game Boy - gambatte".into(), ..Default::default() };
    }
    let rows = build_gambatte_rows(&gambatte_dir);
    if rows.len() == 0 {
        println!("  Warning: gambatte directory held no scorable ROMs");
        return SuiteResults { suite_name: "Game Boy - gambatte".into(), ..Default::default() };
    }

    let mut list_lines: Vec<String> = Vec::new();
    for r in &rows {
        list_lines.push(r.dev.clone() + "\t" + &r.kind + "\t" + &r.expected + "\t" + &r.rom);
    }
    let verdicts = run_sharded_batch(harness, "gambatte", "dingbat-gambatte", "GAM", &list_lines);
    let mut passed: Vec<bool> = vec![false; rows.len()];
    let mut detail: Vec<String> = vec![String::new(); rows.len()];
    for i in 0..rows.len() {
        let (p, d) = split_verdict(&verdicts[i]);
        passed[i] = p;
        detail[i] = d;
    }

    let mut order: Vec<String> = Vec::new();
    let mut by_group: HashMap<String, GambatteGroup> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        if !by_group.contains_key(&row.group) {
            order.push(row.group.clone());
            by_group.insert(row.group.clone(), GambatteGroup { name: row.group.clone(), ..Default::default() });
        }
        if let Some(g) = by_group.get_mut(&row.group) {
            g.total += 1;
            if passed[i] {
                g.passes += 1;
            } else {
                g.failures.push((row.name.clone(), detail[i].clone()));
            }
        }
    }

    let mut results: Vec<TestResult> = Vec::new();
    let mut total_pass = 0isize;
    let mut total_all = 0isize;
    for name in &order {
        let g = by_group[name].clone();
        groups.push(g.clone());
        total_pass += g.passes;
        total_all += g.total;
        let all_pass = g.passes == g.total;
        let short_name = "gambatte/".to_string() + name;
        println!("  [{}] {} - {}/{} passed", if all_pass { "PASS" } else { "FAIL" }, short_name, g.passes, g.total);
        results.push(TestResult {
            name: short_name.clone(),
            passed: all_pass,
            output: format!("{}/{} passed", g.passes, g.total),
            always_detail: true,
            // Each gambatte subdirectory mixes DMG and CGB rows, so the aggregate
            // has no single device.
            device: "per-ROM".into(),
            ..Default::default()
        });
        // Regression on either bit: an all-green group going red, or a pass COUNT
        // dropping.
        if was_passing(previous, "Game Boy - gambatte", &short_name) && !all_pass {
            regressions.push(short_name);
        } else if previous_counts.contains_key(&short_name) && g.passes < previous_counts[&short_name] {
            regressions.push(format!("{} ({} -> {} passing)", short_name, previous_counts[&short_name], g.passes));
        }
    }
    println!("  gambatte total: {}/{} passed", total_pass, total_all);
    SuiteResults { suite_name: "Game Boy - gambatte".into(), results }
}

pub fn generate_gambatte_detail_md(groups: &[GambatteGroup]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("# gambatte Test Suite - Detailed Results".into());
    lines.push("".into());
    lines.push("*Generated: ".to_string() + &now_formatted() + "*");
    lines.push("".into());
    lines.push("Each row is one ROM run on one device. `[dmg]` / `[cgb]` is the".into());
    lines.push("device the filename asks for; `[.., png]` rows are scored against the".into());
    lines.push("reference image next to the ROM, the rest against the hex value the".into());
    lines.push("ROM draws on screen. See tests/README.md for the mechanism.".into());
    lines.push("".into());
    let mut total_pass = 0isize;
    let mut total_all = 0isize;
    for g in groups {
        total_pass += g.passes;
        total_all += g.total;
    }
    lines.push(format!("**{}/{} passed.**", total_pass, total_all));
    lines.push("".into());
    for g in groups {
        let status = if g.passes == g.total { String::new() } else { format!(" ({}/{} passed)", g.passes, g.total) };
        lines.push("## ".to_string() + &g.name + &status);
        lines.push("".into());
        if g.failures.len() == 0 {
            lines.push(format!("All {} tests passed.", g.total));
            lines.push("".into());
        } else {
            lines.push(format!("{}/{} tests passed, {} failed:", g.passes, g.total, g.failures.len()));
            lines.push("".into());
            lines.push("| Test | Result |".into());
            lines.push("|------|--------|".into());
            for (name, det) in &g.failures {
                lines.push("| ".to_string() + name + " | " + det + " |");
            }
            lines.push("".into());
        }
    }
    lines.join("\n")
}

// ==================== DocBoy ====================
// Docheinstein/docboy's own test ROMs (MIT), scored the way its runner scores
// them. One results.md row per manifest section; every row in
// tests/results_docboy.md.

pub const DocboyRev: &str = "01e04d3d9fcb4ea28d05f468771127b2f6bd3549";
pub const DocboySuiteName: &str = "Game Boy - DocBoy";
pub const DocboyManifests: [&str; 4] = ["dmg", "cgb", "cgb_dmg_mode", "cgb_dmg_ext_mode"];

pub fn docboy_samesuite_edit(rom: &str) -> bool {
    rom.starts_with("samesuite/apu/channel_1/") && rom.ends_with("-cgbE.gb")
}

pub fn docboy_keep(rel: &str) -> bool {
    if !rel.starts_with("tests/") {
        return false;
    }
    let parts: Vec<&str> = rel.split('/').collect();
    if parts.len() == 3 && parts[1] == "config" {
        return rel.ends_with(".json");
    }
    if parts.len() >= 3 && parts[1] == "results" {
        return true;
    }
    if parts.len() >= 4 && parts[1] == "roms" && parts[3] == "docboy" {
        return true;
    }
    parts.len() >= 4 && parts[1] == "roms" && parts[2] == "cgb" && docboy_samesuite_edit(&parts[3..].join("/"))
}

pub fn ensure_docboy_tests() -> String {
    let dir = join(&RomCacheDir, "docboy-") + &DocboyRev[..7];
    let tests = join(&dir, "tests");
    let top_up = tree_intact(&dir);
    if top_up && file_exists(&join(&join(&tests, "roms/cgb/samesuite/apu/channel_1"), "channel_1_sweep-cgbE.gb")) {
        return tests;
    }
    if !top_up && dir_exists(&dir) {
        remove_dir(&dir);
    }
    println!("Downloading Docheinstein/docboy...");
    create_dir(&RomCacheDir);
    let pid = get_current_process_id().to_string();
    let zipfile = join(&RomCacheDir, "docboy-") + &pid + ".zip";
    let staging = if top_up { dir.clone() } else { join(&RomCacheDir, "docboy-") + &pid };
    download_file(&format!("https://github.com/Docheinstein/docboy/archive/{}.zip", DocboyRev), &zipfile, 0);
    let prefix = "docboy-".to_string() + DocboyRev + "/";
    let extract = || -> Result<(), String> {
        let reader = zip::open_zip_archive(&zipfile)?;
        for path in reader.walk_files() {
            if !path.starts_with(&prefix) {
                continue;
            }
            let rel = &path[prefix.len()..];
            if !docboy_keep(rel) {
                continue;
            }
            let dest = join(&staging, rel);
            if top_up && file_exists(&dest) {
                continue;
            }
            try_create_dir(&parent_dir(&dest))?;
            try_write_file(&dest, &reader.extract_file(&path)?)?;
        }
        Ok(())
    };
    if let Err(e) = extract() {
        println!("Failed to extract: {}", e);
        if !top_up && dir_exists(&staging) {
            remove_dir(&staging);
        }
        remove_file(&zipfile);
        std::process::exit(1);
    }
    remove_file(&zipfile);
    stamp_tree(&staging);
    if top_up {
        return tests;
    }
    if move_dir(&staging, &dir).is_err() {
        remove_dir(&staging); // another runner put its copy in place first
    }
    tests
}

#[derive(Clone, Debug, Default)]
pub struct DocboyRow {
    pub dev: String,      // "dmg" | "cgb" (CPU CGB E; the header picks the mode)
    pub kind: String,     // "mem" | "fb" | "fb2"
    pub instr: isize,     // check_at_instruction opcode, -1 = periodic checks
    pub expected: String, // see docboy_batch
    pub rom: String,
    pub rom2: String,
    pub input: String, // --input spec from the manifest's `inputs`, or "-"
    pub group: String, // "docboy/<manifest>/<section>"
    pub name: String,
}

#[derive(Clone, Debug, Default)]
pub struct DocboyGroup {
    pub name: String,
    pub device: String,
    pub passes: isize,
    pub total: isize,
    pub failures: Vec<(String, String)>,
}

#[derive(Clone, Debug, Default)]
pub struct DocboySkips {
    pub disabled: isize,
    pub vendored: isize,
    pub not_scored: isize,
}

pub const DocboyNotScored: [&str; 22] = [
    // Row-name globs (`*` = any run of characters) of DocBoy rows left
    // unscored. Each family is one "DocBoy: ..." entry in NotScored.
    // The KEY1 switch's IME-set leaf (8).
    "cgb/docboy/double_speed/interactive/*stop_key1_joypad0_interrupt1_ime1_*_div_round1",
    // A joypad interrupt on key release (3).
    "dmg/docboy/joypad/interactive/joypad_*_interrupt_release",
    "dmg/docboy/cpu/interactive_visual/stop_immediate_exit_joypad_interrupt",
    // $FEA0-$FEFF as RAM on a CPU CGB E (29).
    "cgb/docboy/hdma/gdma_source_wram_dma_source_ram_160_bytes",
    "cgb/docboy/hdma/gdma_source_wram_dma_source_ram_256_bytes",
    "cgb/docboy/hdma/gdma_source_wram_dma_source_ram_480_bytes_overflow",
    "cgb/docboy/memory/not_usable_area_write*",
    "cgb/docboy/memory/not_usable_read_hblank",
    "cgb/docboy/memory/not_usable_read_ppu_off",
    "cgb/docboy/memory/not_usable_read_vblank",
    "cgb/docboy/memory/not_usable_write_*",
    "cgb_dmg_mode/docboy/memory/not_usable_area_write*",
    "cgb_dmg_mode/docboy/memory/not_usable_read_hblank",
    "cgb_dmg_mode/docboy/memory/not_usable_read_ppu_off",
    "cgb_dmg_mode/docboy/memory/not_usable_read_vblank",
    "cgb_dmg_mode/docboy/memory/not_usable_write_*",
    // $FFFE after the boot ROM (4).
    "*/docboy/boot/boot_hram*", // the dmg manifest lists it twice (`#2`)
    // An MBC3 RTC latch on a bit-0 rising edge only (3).
    "dmg/docboy/mbc/mbc3/mbc3_rtc_latch_0_to_2",
    "dmg/docboy/mbc/mbc3/mbc3_rtc_latch_1_to_0",
    "dmg/docboy/mbc/mbc3/mbc3_rtc_latch_1_to_1",
    // Fresh cart RAM reading $FF (1).
    "dmg/docboy/mbc/mbc1/mbc1_initial_ram",
    // DocBoy's CGB E rewrite of SameSuite channel_1_sweep_restart_2 (1).
    "cgb/samesuite/apu/channel_1/channel_1_sweep_restart_2-cgbE",
];

pub fn docboy_glob(pat: &str, s: &str) -> bool {
    let pat = pat.as_bytes();
    let s = s.as_bytes();
    let mut p = 0isize;
    let mut i = 0isize;
    let mut star = -1isize;
    let mut mark = -1isize;
    let plen = pat.len() as isize;
    while i < s.len() as isize {
        if p < plen && pat[p as usize] != b'*' && pat[p as usize] == s[i as usize] {
            p += 1;
            i += 1;
        } else if p < plen && pat[p as usize] == b'*' {
            star = p;
            mark = i;
            p += 1;
        } else if star >= 0 {
            p = star + 1;
            mark += 1;
            i = mark;
        } else {
            return false;
        }
    }
    while p < plen && pat[p as usize] == b'*' {
        p += 1;
    }
    p == plen
}

pub fn docboy_not_scored(name: &str) -> bool {
    for pat in DocboyNotScored {
        if docboy_glob(pat, name) {
            return true;
        }
    }
    false
}

pub fn docboy_opcode(n: &JsonNode) -> Result<isize, String> {
    if n.is_int() {
        return Ok(n.get_int());
    }
    const regs: [&str; 8] = ["b", "c", "d", "e", "h", "l", "(hl)", "a"];
    let m = to_lower_ascii(&n.get_str()).replace(' ', "");
    if m.starts_with("ld") && m.contains(',') {
        let halves: Vec<&str> = m[2..].split(',').collect();
        let d = regs.iter().position(|r| *r == halves[0]).map(|x| x as isize).unwrap_or(-1);
        let r = regs.iter().position(|r| *r == halves[1]).map(|x| x as isize).unwrap_or(-1);
        if d >= 0 && r >= 0 && !(d == 6 && r == 6) {
            return Ok(0x40 + 8 * d + r);
        }
    }
    Err("unknown instruction ".to_string() + &n.get_str())
}

pub fn docboy_input_spec(inputs: &JsonNode) -> Result<String, String> {
    let mut items: Vec<String> = Vec::new();
    for e in inputs.items() {
        let at = if e.has_key("trigger_at_tick") {
            e.at("trigger_at_tick")?.get_biggest_int().to_string()
        } else {
            "@".to_string() + &to_hex(docboy_opcode(e.at("trigger_at_instruction")?)? as u64, 2)
        };
        items.push(at + ":" + &e.at("key")?.get_str() + ":" + &e.at("state")?.get_str());
    }
    Ok(items.join(","))
}

// PORT: the KeyError/ValueError a Nim proc here would raise comes back as Err;
// run_docboy_suite ends the program on it, as the uncaught raise did.
pub fn build_docboy_rows(tests: &str, skips: &mut DocboySkips) -> Result<Vec<DocboyRow>, String> {
    let mut result: Vec<DocboyRow> = Vec::new();
    let mut seen: HashMap<String, isize> = HashMap::new();
    for manifest in DocboyManifests {
        let doc = parse_file(&(join(&join(tests, "config"), manifest) + ".json"))?;
        let dev = if manifest == "dmg" { "dmg" } else { "cgb" };
        let roms = join(&join(tests, "roms"), manifest);
        let refs = join(&join(tests, "results"), manifest);
        for (section, entries) in doc.pairs() {
            for t in entries.items() {
                let rom = t.at("rom")?.get_str();
                if !rom.starts_with("docboy/") && !(manifest == "cgb" && docboy_samesuite_edit(&rom)) {
                    skips.vendored += 1;
                    continue;
                }
                if t.has_key("enabled") && !t.at("enabled")?.get_bool() {
                    skips.disabled += 1;
                    continue;
                }
                let mut row = DocboyRow {
                    dev: dev.into(),
                    instr: -1,
                    rom: join(&roms, &rom),
                    rom2: "-".into(),
                    input: "-".into(),
                    group: "docboy/".to_string() + manifest + "/" + section,
                    ..Default::default()
                };
                if t.has_key("inputs") {
                    row.input = docboy_input_spec(t.at("inputs")?)?;
                }
                if t.has_key("check_at_instruction") {
                    row.instr = docboy_opcode(t.at("check_at_instruction")?)?;
                }
                if t.has_key("framebuffer") {
                    if t.has_key("rom2") {
                        row.kind = "fb2".into();
                        row.rom2 = join(&roms, &t.at("rom2")?.get_str());
                        row.expected = join(&refs, &t.at("framebuffer")?.get_str())
                            + "|"
                            + &join(&refs, &t.at("framebuffer2")?.get_str());
                    } else {
                        row.kind = "fb".into();
                        row.expected = join(&refs, &t.at("framebuffer")?.get_str());
                    }
                } else if t.has_key("memory") {
                    row.kind = "mem".into();
                    let mut parts: Vec<String> = Vec::new();
                    for m in t.at("memory")?.items() {
                        let fail = if m.has_key("fail_value") { m.at("fail_value")?.get_int() } else { -1 };
                        parts.push(format!("{}:{}:{}", m.at("address")?.get_int(), m.at("value")?.get_int(), fail));
                    }
                    row.expected = parts.join(",");
                } else {
                    // DocBoy's own rows are memory or framebuffer; anything else would
                    // be a manifest this runner does not understand yet.
                    println!("  Warning: DocBoy row {}/{} has no verdict this runner knows", manifest, rom);
                    continue;
                }
                let mut name = manifest.to_string() + "/" + &change_file_ext(&rom, "");
                if row.kind == "fb2" {
                    name.push_str(
                        &(" + ".to_string() + &change_file_ext(&extract_filename(&t.at("rom2")?.get_str()), "")),
                    );
                }
                *seen.entry(name.clone()).or_insert(0) += 1;
                if seen[&name] > 1 {
                    let k = seen[&name];
                    name.push_str(&(" #".to_string() + &k.to_string()));
                }
                if docboy_not_scored(&name) {
                    skips.not_scored += 1;
                    continue;
                }
                row.name = name;
                result.push(row);
            }
        }
    }
    Ok(result)
}

pub fn run_docboy_suite(
    harness: &str,
    previous: &HashMap<String, bool>,
    previous_counts: &HashMap<String, isize>,
    regressions: &mut Vec<String>,
    groups: &mut Vec<DocboyGroup>,
) -> SuiteResults {
    println!("\n=== {} ===", DocboySuiteName);
    let mut skips = DocboySkips::default();
    let tests_dir = ensure_docboy_tests();
    let rows = match build_docboy_rows(&tests_dir, &mut skips) {
        Ok(r) => r,
        Err(e) => unhandled(e, "ValueError"),
    };
    println!(
        "  {} rows; not scored: {} disabled upstream, {} vendored from other suites, {} DocboyNotScored",
        rows.len(),
        skips.disabled,
        skips.vendored,
        skips.not_scored
    );
    let mut list_lines: Vec<String> = Vec::new();
    for r in &rows {
        list_lines.push(
            [
                r.dev.clone(),
                r.kind.clone(),
                r.instr.to_string(),
                r.expected.clone(),
                r.rom.clone(),
                r.rom2.clone(),
                r.input.clone(),
            ]
            .join("\t"),
        );
    }
    let verdicts = run_sharded_batch(harness, "docboy", "dingbat-docboy", "DOC", &list_lines);
    let mut order: Vec<String> = Vec::new();
    let mut by_group: HashMap<String, DocboyGroup> = HashMap::new();
    for (i, row) in rows.iter().enumerate() {
        if !by_group.contains_key(&row.group) {
            order.push(row.group.clone());
            by_group.insert(
                row.group.clone(),
                DocboyGroup {
                    name: row.group.clone(),
                    device: if row.dev == "dmg" { "DMG dmgABC".into() } else { "CGB cgbE".into() },
                    ..Default::default()
                },
            );
        }
        let (passed, detail) = split_verdict(&verdicts[i]);
        if let Some(g) = by_group.get_mut(&row.group) {
            g.total += 1;
            if passed {
                g.passes += 1;
            } else {
                g.failures.push((row.name.clone(), detail));
            }
        }
    }
    let mut results: Vec<TestResult> = Vec::new();
    let mut total_pass = 0isize;
    let mut total_all = 0isize;
    for name in &order {
        let g = by_group[name].clone();
        groups.push(g.clone());
        total_pass += g.passes;
        total_all += g.total;
        let all_pass = g.passes == g.total;
        println!("  [{}] {} - {}/{} passed", if all_pass { "PASS" } else { "FAIL" }, name, g.passes, g.total);
        results.push(TestResult {
            name: name.clone(),
            passed: all_pass,
            output: format!("{}/{} passed", g.passes, g.total),
            always_detail: true,
            device: g.device.clone(),
            ..Default::default()
        });
        // Gated as gambatte's groups are: all-green going red, or the count dropping.
        if was_passing(previous, DocboySuiteName, name) && !all_pass {
            regressions.push(name.clone());
        } else if previous_counts.contains_key(name) && g.passes < previous_counts[name] {
            regressions.push(format!("{} ({} -> {} passing)", name, previous_counts[name], g.passes));
        }
    }
    println!("  DocBoy total: {}/{} passed", total_pass, total_all);
    SuiteResults { suite_name: DocboySuiteName.into(), results }
}

pub fn generate_docboy_detail_md(groups: &[DocboyGroup]) -> String {
    let mut lines: Vec<String> = Vec::new();
    lines.push("# DocBoy Test Suite - Detailed Results".into());
    lines.push("".into());
    lines.push("*Generated: ".to_string() + &now_formatted() + " \u{B7} Docheinstein/docboy " + &DocboyRev[..8] + "*");
    lines.push("".into());
    lines.push("DocBoy's own ROMs (`docboy/` in its tests/config manifests), each".into());
    lines.push("scored by the verdict its manifest names, the way DocBoy's runner".into());
    lines.push("checks it: `$FFF0` = 1 pass / 2 fail, polled every 100,000 4 MHz".into());
    lines.push("ticks, or an exact RGB565 match with the reference PNG at the next".into());
    lines.push("VBlank (or at `ld b,b` / `ld c,c` when the row names one). DMG rows".into());
    lines.push("run on a DMG ABC, the three CGB manifests on a CPU CGB E with the".into());
    lines.push("cart header picking the mode. See tests/README.md for the mechanism".into());
    lines.push("and docs/dev/gb-failure-triage.md for the failing families.".into());
    lines.push("".into());
    let mut total_pass = 0isize;
    let mut total_all = 0isize;
    for g in groups {
        total_pass += g.passes;
        total_all += g.total;
    }
    lines.push(format!("**{}/{} passed.**", total_pass, total_all));
    lines.push("".into());
    for g in groups {
        let status = if g.passes == g.total { String::new() } else { format!(" ({}/{} passed)", g.passes, g.total) };
        lines.push("## ".to_string() + &g.name + &status);
        lines.push("".into());
        if g.failures.len() == 0 {
            lines.push(format!("All {} tests passed ({}).", g.total, g.device));
            lines.push("".into());
        } else {
            lines.push(format!("{}/{} tests passed on {}, {} failed:", g.passes, g.total, g.device, g.failures.len()));
            lines.push("".into());
            lines.push("| Test | Result |".into());
            lines.push("|------|--------|".into());
            for (name, det) in &g.failures {
                lines.push("| ".to_string() + name + " | " + &det.replace('|', "/") + " |");
            }
            lines.push("".into());
        }
    }
    lines.join("\n")
}
