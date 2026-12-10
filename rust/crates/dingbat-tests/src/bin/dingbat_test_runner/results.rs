//! dingbat_test_runner.nim lines 2214-2630: results.md, the committed
//! baseline it is gated against, run_suite and the sharded batch runner.

use crate::*;
use std::collections::HashMap;

pub fn provenance_line() -> String {
    let mut result = "*Generated: ".to_string() + &now_formatted();
    let (sha, code) = exec_cmd_ex("git rev-parse --short HEAD", false);
    if code == 0 && strip(&sha).len() > 0 {
        result.push_str(&(" \u{B7} commit ".to_string() + &strip(&sha)));
    }
    result.push_str(&(" \u{B7} game-boy-test-roms ".to_string() + GbBundleVersion + "*"));
    result
}

pub fn row_detail(r: &TestResult) -> String {
    if r.always_detail {
        return " ".to_string() + &r.output;
    }
    if r.passed {
        return String::new();
    }
    let mut d = split_lines(&strip(&r.output)).join("; ").replace('|', "/");
    if d.len() == 0 {
        d = "(no output)".into();
    } else if d.len() > 160 {
        // PORT: a cut inside a UTF-8 sequence is replaced, not kept raw.
        d = String::from_utf8_lossy(&d.as_bytes()[..157]).into_owned() + "...";
    }
    " ".to_string() + &d
}

pub const DbsuiteSuiteName: &str = "GBA - dbsuite (AGS-001)";

pub fn results_rank(suite_name: &str) -> (isize, String) {
    let console = if suite_name.starts_with("Game Boy") {
        0
    } else if suite_name.starts_with("GBA") {
        1
    } else {
        2
    };
    (console, to_lower_ascii(suite_name))
}

pub fn detail_page(suite_name: &str) -> String {
    if suite_name == "GBA - mGBA Test Suite" {
        "results_mgba_suite.md"
    } else if suite_name == DbsuiteSuiteName {
        "results_dbsuite.md"
    } else if suite_name.contains("SingleStepTests") {
        "results_singlestep.md"
    } else if suite_name == "Game Boy - gambatte" {
        "results_gambatte.md"
    } else if suite_name == "Game Boy - DocBoy" {
        "results_docboy.md"
    } else {
        ""
    }
    .to_string()
}

pub fn generate_results_md(unordered: &[SuiteResults], docboy_failing: isize, docboy_roms: isize) -> String {
    let mut suites: Vec<SuiteResults> = unordered.to_vec();
    suites.sort_by(|a, b| results_rank(&a.suite_name).cmp(&results_rank(&b.suite_name)));
    let mut lines: Vec<String> = Vec::new();
    lines.push("# Dingbat Test Results".into());
    lines.push("".into());
    lines.push(provenance_line());
    lines.push("".into());
    lines.push(concat!(
        "Device column: the hardware the row is scored on. `cart` = the ",
        "cart header picks the device (DMG-ABC for a DMG cart, CPU CGB C for a ",
        "CGB one); `DMG`/`CGB`/`SGB` = forced; a trailing token is a specific ",
        "boot table/revision (`--model`); `\u{2014}` = GBA, which has no ",
        "device axis here. A row name ending `@<model>` is one ARM of a test whose name declares several machines: a ROM that states the devices it was verified on (AGE's `ei-halt-dmgC-cgbBCE`, mealybug's `_cgb_c`/`_cgb_d` capture pair, mooneye's `-GS` family) gets one row per revision rather than one row on whichever machine happened to be the default, so each revision is actually covered. A suite where every row passes has only its summary row \u{2014} its per-row section comes back as soon as anything in it fails."
    ).into());
    lines.push("".into());

    let mut total = 0isize;
    let mut pass_count = 0isize;
    for suite in &suites {
        for r in &suite.results {
            total += 1;
            if r.passed {
                pass_count += 1;
            }
        }
    }

    lines.push("## Summary".into());
    lines.push("".into());
    lines.push("- **Total:** ".to_string() + &total.to_string());
    lines.push("- **Pass:** ".to_string() + &pass_count.to_string());
    lines.push("- **Fail:** ".to_string() + &(total - pass_count).to_string());
    lines.push("".into());
    // The unit of the totals above: a red row of an aggregated suite is many
    // ROMs, and the DocBoy count says how many.
    let mut unit = concat!(
        "A row is one ROM, except in DocBoy (a manifest section), ",
        "gambatte (a directory), dbsuite (a sub-suite), the mGBA suite (a ",
        "section) and SingleStepTests (a vector file or opcode block): there ",
        "a row holds many tests and is green only when all of them pass ",
        "(SingleStepTests: when every failure is a known divergence)."
    )
    .to_string();
    if docboy_roms > 0 {
        let red: usize = suites
            .iter()
            .filter(|it| it.suite_name == "Game Boy - DocBoy")
            .map(|it| it.results.iter().filter(|r| !r.passed).count())
            .fold(0, |a, b| a + b);
        unit.push_str(
            &(" DocBoy's ".to_string()
                + &red.to_string()
                + " red rows are "
                + &docboy_failing.to_string()
                + " failing ROMs of "
                + &docboy_roms.to_string()
                + " ([results_docboy.md](results_docboy.md))."),
        );
    }
    lines.push(unit);
    lines.push("".into());
    // The suite name links to its detail page; load_previous_results reads an
    // all-pass row here as "every row of this suite was green".
    lines.push("| Suite | Pass | Total | Status |".into());
    lines.push("|-------|------|-------|--------|".into());
    for suite in &suites {
        let p = suite.results.iter().filter(|it| it.passed).count();
        let page = detail_page(&suite.suite_name);
        let name = if page.len() > 0 {
            "[".to_string() + &suite.suite_name + "](" + &page + ")"
        } else {
            suite.suite_name.clone()
        };
        let status = if suite.results.len() > 0 && p == suite.results.len() { "\u{1F44C}" } else { "\u{1F440}" };
        lines.push(
            "| ".to_string()
                + &name
                + " | "
                + &p.to_string()
                + " | "
                + &suite.results.len().to_string()
                + " | "
                + status
                + " |",
        );
    }
    lines.push("".into());

    for suite in &suites {
        let p = suite.results.iter().filter(|it| it.passed).count();
        // An all-pass suite gets no section; its summary row says it all.
        if suite.results.len() > 0 && p == suite.results.len() {
            continue;
        }
        lines.push(
            "## ".to_string()
                + &suite.suite_name
                + " ("
                + &p.to_string()
                + "/"
                + &suite.results.len().to_string()
                + ")",
        );
        lines.push("".into());
        lines.push("| Test | Device | Result |".into());
        lines.push("|------|--------|--------|".into());
        for r in &suite.results {
            let emoji = if r.passed { "\u{1F44C}" } else { "\u{1F440}" };
            let dev = if r.device.len() > 0 { r.device.clone() } else { "\u{2014}".to_string() };
            // The FULL test name, suite prefix included: it is the key the gate
            // reads back.
            lines.push("| ".to_string() + &r.name + " | " + &dev + " | " + emoji + &row_detail(r) + " |");
        }
        let page = detail_page(&suite.suite_name);
        if suite.suite_name == DbsuiteSuiteName {
            lines.push("".into());
            lines.push(
                "One row per dbsuite sub-suite (tests/roms/dbsuite). See ".to_string()
                    + "[detailed results]("
                    + &page
                    + ") for every case that is not a pass.",
            );
        } else if suite.suite_name.contains("SingleStepTests") {
            lines.push("".into());
            lines.push(
                "One row per vector file (ARM7TDMI) or opcode block (SM83), ".to_string()
                    + "green when every failure is a known divergence. See "
                    + "[detailed results]("
                    + &page
                    + ") for the checks and the "
                    + "divergences per row, tests/README.md for the evidence.",
            );
        } else if suite.suite_name == "Game Boy - gambatte" {
            lines.push("".into());
            lines.push(
                "Each row is one gambatte subdirectory. See ".to_string()
                    + "[detailed results]("
                    + &page
                    + ") for individual test outcomes.",
            );
        } else if suite.suite_name == "Game Boy - DocBoy" {
            lines.push("".into());
            lines.push(
                "Each row is one section of a DocBoy manifest ".to_string()
                    + "(`docboy/<manifest>/<section>`). See "
                    + "[detailed results]("
                    + &page
                    + ") for individual test outcomes.",
            );
        } else if page.len() > 0 {
            lines.push("".into());
            lines.push("See [detailed results](".to_string() + &page + ") for individual test outcomes.");
        }
        lines.push("".into());
    }

    // Bullets, not a table: the baseline parsers treat every "| x | y |" line
    // as a potential result row, and these must never be keyed by the gate.
    lines.push("## Deliberately not scored".into());
    lines.push("".into());
    lines.push(
        concat!(
            "Everything skipped on purpose, with the reason and the builder ",
            "that skips it. If a suite's row count looks short, the answer is here."
        )
        .into(),
    );
    lines.push("".into());
    for (what, why) in NotScored {
        lines.push("- **".to_string() + what + "** \u{2014} " + why);
    }
    lines.push("".into());
    lines.join("\n")
}

pub fn suite_allpass_key(suite_name: &str) -> String {
    "\0suite-all-passed\0".to_string() + suite_name
}

pub fn was_passing(previous: &HashMap<String, bool>, suite_name: &str, test_name: &str) -> bool {
    if let Some(v) = previous.get(test_name) {
        *v
    } else {
        previous.get(&suite_allpass_key(suite_name)).copied().unwrap_or(false)
    }
}

pub fn load_previous_results(path: &str) -> HashMap<String, bool> {
    let mut result: HashMap<String, bool> = HashMap::new();
    if !file_exists(path) {
        return result;
    }
    let content = read_file(path);
    let mut in_summary = false;
    for line in split_lines(&content) {
        if line.starts_with("| Suite |") {
            in_summary = true;
            continue;
        }
        if in_summary {
            if !line.starts_with('|') {
                in_summary = false;
            } else if !line.starts_with("|---") {
                let parts: Vec<String> = line.split('|').map(strip).collect();
                if parts.len() >= 4 {
                    let mut name = parts[1].clone();
                    if name.starts_with('[') && name.contains("](") {
                        name = name[1..name.find("](").unwrap()].to_string();
                    }
                    if let (Ok(p), Ok(t)) = (parse_int(&parts[2]), parse_int(&parts[3])) {
                        if t > 0 && p == t {
                            result.insert(suite_allpass_key(&name), true);
                        }
                    }
                }
            }
            continue;
        }
        if line.starts_with("## ") && line.ends_with(')') {
            let open = line.rfind('(').map(|x| x as isize).unwrap_or(-1);
            if open > 3 {
                let open = open as usize;
                let inner = &line[open + 1..line.len() - 1];
                let halves: Vec<&str> = inner.split('/').collect();
                if halves.len() == 2 {
                    if let (Ok(p), Ok(t)) = (parse_int(&strip(halves[0])), parse_int(&strip(halves[1]))) {
                        if t > 0 && p == t {
                            result.insert(suite_allpass_key(&strip(&line[3..open])), true);
                        }
                    }
                }
            }
            continue;
        }
    }
    for line in split_lines(&content) {
        if line.starts_with("| ")
            && !line.starts_with("| Test")
            && !line.starts_with("|---")
            && !line.starts_with("| Suite")
        {
            let parts: Vec<String> = line.split('|').map(strip).collect();
            if parts.len() >= 3 {
                let name = parts[1].clone();
                // The verdict cell is found by content, not position.
                let mut passed = false;
                for cell in &parts[2..] {
                    if cell.contains("\u{1F44C}") {
                        passed = true;
                        break;
                    }
                }
                result.insert(name, passed);
            }
        }
    }
    result
}

pub fn load_previous_counts(path: &str) -> HashMap<String, isize> {
    let mut result: HashMap<String, isize> = HashMap::new();
    if !file_exists(path) {
        return result;
    }
    for line in split_lines(&read_file(path)) {
        if !line.starts_with("| ") || line.starts_with("| Test") || line.starts_with("|---") {
            continue;
        }
        let parts: Vec<String> = line.split('|').map(strip).collect();
        if parts.len() < 3 {
            continue;
        }
        // Scan every cell after the name: the count sits in the verdict cell.
        'cells: for cell in &parts[2..] {
            let words = split_whitespace(cell);
            for (i, w) in words.iter().enumerate() {
                if w == "passed" && i > 0 && words[i - 1].contains('/') {
                    let halves: Vec<&str> = words[i - 1].split('/').collect();
                    if let Ok(v) = parse_int(halves[0]) {
                        result.insert(parts[1].clone(), v);
                    }
                    break 'cells;
                }
            }
        }
    }
    result
}

pub fn load_singlestep_counts(path: &str, counts: &mut HashMap<String, isize>) {
    if !file_exists(path) {
        return;
    }
    let mut in_table = false;
    for line in split_lines(&read_file(path)) {
        if line.starts_with("| Row |") {
            in_table = true;
        } else if !line.starts_with('|') {
            in_table = false;
        } else if in_table && !line.starts_with("|---") {
            let parts: Vec<String> = line.split('|').map(strip).collect();
            if parts.len() >= 4 {
                if let Ok(v) = parse_int(&parts[3]) {
                    counts.insert(parts[1].clone(), v);
                }
            }
        }
    }
}

pub fn device_label(t: &TestDef) -> String {
    if matches!(t.mode, tmMgba | tmMgbaSuite | tmJsmolka | tmFuzzArm) {
        return String::new();
    }
    // Nor does a GBA ROM scored by screenshot (jsmolka's ppu/ and nes/ tests).
    if t.rom_path.ends_with(".gba") {
        return String::new();
    }
    let mut result = if t.sgb {
        "SGB"
    } else if t.dmg {
        "DMG"
    } else if t.cgb {
        "CGB"
    // Screenshot tests take the absence of --cgb as "force a DMG".
    } else if t.mode == tmScreenshot {
        "DMG"
    } else {
        "cart"
    }
    .to_string();
    if t.model.len() > 0 {
        // A `--model` token pins the machine even with no --dmg/--cgb flag.
        if result == "cart" {
            let m = to_lower_ascii(&t.model);
            result = if m.starts_with("dmg") || m == "mgb" {
                "DMG".into()
            } else if m.starts_with("cgb") {
                "CGB".into()
            } else if m.starts_with("sgb") {
                "SGB".into()
            } else if m.starts_with("agb") {
                "AGB".into()
            } else {
                result
            };
        }
        result.push_str(&(" ".to_string() + &t.model));
    }
    result
}

pub fn run_suite(
    name: &str,
    tests: &[TestDef],
    harness: &str,
    previous: &HashMap<String, bool>,
    regressions: &mut Vec<String>,
) -> SuiteResults {
    println!("\n=== {} ===", name);
    let mut results: Vec<TestResult> = Vec::new();
    for test in tests {
        let mut r = run_test(test, harness);
        r.device = device_label(test);
        let status = if r.passed { "PASS" } else { "FAIL" };
        if matches!(test.mode, tmScreenshot | tmFuzzArm | tmMagenGreen | tmMagenNoRed | tmMicrotest) {
            println!("  [{}] {} - {}", status, test.name, r.output);
        } else {
            println!("  [{}] {}", status, test.name);
        }
        let passed = r.passed;
        results.push(r);
        if was_passing(previous, name, &test.name) && !passed {
            regressions.push(test.name.clone());
        }
    }
    SuiteResults { suite_name: name.to_string(), results }
}

pub fn run_sharded_batch(
    harness: &str,
    mode: &str,
    work_name: &str,
    prefix: &str,
    list_lines: &[String],
) -> Vec<String> {
    let mut result: Vec<String> = vec![String::new(); list_lines.len()];
    if list_lines.len() == 0 {
        return result;
    }
    // Per process: concurrent runners (one per worktree) sharing one directory
    // would delete each other's shards
    let work_dir = join(&get_temp_dir(), work_name) + "-" + &get_current_process_id().to_string();
    remove_dir(&work_dir);
    create_dir(&work_dir);
    struct RemoveOnDrop(String);
    impl Drop for RemoveOnDrop {
        fn drop(&mut self) {
            remove_dir(&self.0);
        }
    }
    let _cleanup = RemoveOnDrop(work_dir.clone());
    let shards = std::cmp::max(1, std::cmp::min(count_processors(), 16)) as usize;
    let mut shard_rows: Vec<Vec<usize>> = vec![Vec::new(); shards];
    // Round-robin, not contiguous blocks: cost per entry is far from uniform.
    for i in 0..list_lines.len() {
        shard_rows[i % shards].push(i);
    }
    let mut out_paths: Vec<String> = vec![String::new(); shards];
    let mut procs: Vec<std::process::Child> = Vec::new();
    for s in 0..shards {
        if shard_rows[s].len() == 0 {
            continue;
        }
        let list_path = join(&work_dir, &format!("list{}.tsv", s));
        out_paths[s] = join(&work_dir, &format!("out{}.txt", s));
        let mut lines: Vec<String> = Vec::new();
        for &i in &shard_rows[s] {
            lines.push(list_lines[i].clone());
        }
        write_file(&list_path, &(lines.join("\n") + "\n"));
        let child = std::process::Command::new(harness)
            .arg(format!("--mode={}", mode))
            .arg("--list=".to_string() + &list_path)
            .arg("--out=".to_string() + &out_paths[s])
            .spawn();
        match child {
            Ok(c) => procs.push(c),
            Err(e) => unhandled(e, "OSError"),
        }
    }
    for mut p in procs {
        let _ = p.wait();
    }
    for s in 0..shards {
        if out_paths[s].len() == 0 || !file_exists(&out_paths[s]) {
            continue;
        }
        for line in split_lines(&read_file(&out_paths[s])) {
            if !line.starts_with(&(prefix.to_string() + " ")) {
                continue;
            }
            let parts: Vec<&str> = line.splitn(3, ' ').collect();
            if parts.len() < 3 {
                continue;
            }
            let local = match parse_int(parts[1]) {
                Ok(v) => v,
                Err(_) => continue,
            };
            if local < 0 || local as usize >= shard_rows[s].len() {
                continue;
            }
            result[shard_rows[s][local as usize]] = parts[2].to_string();
        }
    }
    result
}

pub fn split_verdict(v: &str) -> (bool, String) {
    if v.len() == 0 {
        return (false, "harness produced no verdict (crash or timeout in its shard)".into());
    }
    match v.find(' ') {
        None => (v == "PASS", String::new()),
        Some(sp) => (&v[..sp] == "PASS", strip(&v[sp + 1..])),
    }
}

pub fn run_microtest_suite(
    name: &str,
    tests: &[TestDef],
    harness: &str,
    previous: &HashMap<String, bool>,
    regressions: &mut Vec<String>,
) -> SuiteResults {
    println!("\n=== {} ===", name);
    let mut list_lines: Vec<String> = Vec::new();
    for t in tests {
        list_lines.push(t.timeout.to_string() + "\t" + &t.rom_path);
    }
    let verdicts = run_sharded_batch(harness, "microtest", "dingbat-microtest", "MT", &list_lines);
    let mut results: Vec<TestResult> = Vec::new();
    for (i, t) in tests.iter().enumerate() {
        let (passed, detail) = split_verdict(&verdicts[i]);
        println!("  [{}] {} - {}", if passed { "PASS" } else { "FAIL" }, t.name, detail);
        results.push(TestResult {
            name: t.name.clone(),
            passed,
            output: detail,
            device: device_label(t),
            ..Default::default()
        });
        if was_passing(previous, name, &t.name) && !passed {
            regressions.push(t.name.clone());
        }
    }
    SuiteResults { suite_name: name.to_string(), results }
}
