//! Port of tests/nds_wifi_test.nim: DS wifi (nds/io/wifi.rs, nds/air.rs),
//! consoles on one Air. First the wifi blocks alone, driven through their
//! registers on their own schedulers, then the wifi_link test ROM
//! (tests/nds/src/wifi_link) on two whole machines in lockstep and on one
//! machine alone.
//!
//! cargo build --profile testrel -p dingbat-tests --bin nds_wifi_test
//! (the ROM part needs tests/nds/tools/build_wifi.sh; BIOS/firmware dumps
//! from $DINGBAT_NDS_BIOS are used when present)

#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use dingbat_core::nds::air::{deliver_mail, firmware_with_mac, new_air_link, run_frames, AirStation, AIR_QUANTUM};
use dingbat_core::nds::*;
use std::cell::Cell;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, msg: &str, detail: &str) {
    if cond {
        println!("  [PASS] {}", msg);
    } else {
        println!(
            "  [FAIL] {}{}",
            msg,
            if detail.len() > 0 { format!("  ({})", detail) } else { String::new() }
        );
        failures.with(|f| f.set(f.get() + 1));
    }
}

fn hex(v: u64) -> String {
    format!("0x{:08X}", v & 0xFFFF_FFFF)
}

// ---------------------------------------------------------------------------
// Wifi blocks alone

// PORT: Nim's Wifi holds its scheduler and IrqCtl as cursors; here the
// station owns all three and the test's procs take the station.
struct Station {
    s: NdsScheduler,
    w: Wifi,
    irq: IrqCtl,
}

impl AirStation for Station {
    fn radio(&mut self) -> (&mut Wifi, &mut NdsScheduler) {
        (&mut self.w, &mut self.s)
    }
}

fn write16(x: &mut Station, a: u32, v: u16) {
    wifi::write16(&mut x.w, &mut x.s, &mut x.irq, a, v);
}

fn read16(x: &mut Station, a: u32) -> u16 {
    wifi::read16(&mut x.w, &mut x.s, &mut x.irq, a)
}

fn new_station(air: Option<&Rc<RefCell<Air>>>, mac: [u8; 6], fw: Vec<u8>) -> Station {
    let mut result = Station { s: sched::new_nds_scheduler(), w: wifi::new_wifi(), irq: IrqCtl::default() };
    if let Some(air) = air {
        wifi::attach(&mut result.w, air.clone(), fw, 0);
    }
    let w = &mut result;
    for i in 0..=2usize {
        write16(w, 0x04808018u32 + (2 * i) as u32, mac[2 * i] as u16 | ((mac[2 * i + 1] as u16) << 8));
    }
    // GBATEK "DS Wifi Initialization", the parts the model looks at
    write16(w, 0x04808036u32, 0); // W_POWER_US: on
    write16(w, 0x04808030u32, 0x8000);
    write16(w, 0x04808050u32, 0x4C00); // RX ring 0C00h..1F60h
    write16(w, 0x04808052u32, 0x5F60);
    write16(w, 0x04808056u32, 0x0600);
    write16(w, 0x0480805Au32, 0x0600);
    write16(w, 0x04808030u32, 0x8001);
    write16(w, 0x048080D0u32, 0x0001); // other BSSs' beacons
    write16(w, 0x048080E0u32, 0x0008);
    write16(w, 0x04808004u32, 1); // W_MODE_RST
    write16(w, 0x048080E8u32, 1); // W_US_COUNTCNT
    write16(w, 0x0480803Cu32, 2); // power up -> RX
    write16(w, 0x04808010u32, 0xFFFF);
    result
}

/// Lockstep in AIR_QUANTUM steps, each block's events at their times.
/// PORT: Nim's `post` and ACK reach the other blocks at once; here the Air's
/// mail is handed over (air.rs `deliver_mail`) before and after each block runs.
fn run(st: &mut [Station], until: i64) {
    let air = st[0].w.air.clone().unwrap();
    deliver_mail(&air, st);
    let mut t = 0i64;
    for x in st.iter() {
        t = t.max(x.s.now);
    }
    while t < until {
        let q = until.min(t + AIR_QUANTUM);
        for i in 0..st.len() {
            let x = &mut st[i];
            while x.s.next_at() <= q {
                x.s.now = x.s.now.max(x.s.next_at());
                let mut ev: NdsEvent = evHBlank;
                let mut at: i64 = 0;
                while x.s.pop_due(&mut ev, &mut at) {
                    if ev == evWifi {
                        wifi::on_event(&mut x.w, &mut x.s, &mut x.irq);
                    }
                }
            }
            x.s.now = q;
            deliver_mail(&air, st);
        }
        t = q;
    }
}

fn us(n: i64) -> i64 {
    (n * sched::MASTER_HZ as i64 + 999_999) / 1_000_000
}

/// TX header + IEEE header + body at wifi RAM byte offset `off`.
fn put_frame(w: &mut Station, off: isize, fc: u16, a1: [u8; 6], a2: [u8; 6], a3: [u8; 6], body: &[u8], rate: u16) {
    let mut b = vec![0u8; 12 + 24 + body.len()];
    b[8] = rate as u8;
    let n = 24 + body.len() + 4;
    b[10] = (n & 0xFF) as u8;
    b[11] = (n >> 8) as u8;
    b[12] = (fc & 0xFF) as u8;
    b[13] = (fc >> 8) as u8;
    for i in 0..=5usize {
        b[16 + i] = a1[i];
        b[22 + i] = a2[i];
        b[28 + i] = a3[i];
    }
    for (i, x) in body.iter().enumerate() {
        b[36 + i] = *x;
    }
    if b.len() % 2 == 1 {
        b.push(0);
    }
    let mut i = 0usize;
    while i <= b.len() - 1 {
        write16(w, 0x04804000u32 + (off as usize + i) as u32, b[i] as u16 | ((b[i + 1] as u16) << 8));
        i += 2;
    }
}

fn rd(w: &mut Station, o: isize) -> u16 {
    read16(w, 0x04808000u32 + o as u32)
}

fn ram16(w: &Station, byte_off: isize) -> u16 {
    w.w.ram[((byte_off >> 1) & 0xFFF) as usize]
}

const MAC_A: [u8; 6] = [0x00u8, 0x09, 0xBF, 0x00, 0x00, 0xA1];
const MAC_B: [u8; 6] = [0x00u8, 0x09, 0xBF, 0x00, 0x00, 0xB2];
const MAC_X: [u8; 6] = [0x00u8, 0x09, 0xBF, 0x00, 0x00, 0xEE];
const BCAST: [u8; 6] = [0xFFu8, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF];

fn beacon_and_filter() {
    println!("beacons over the air");
    let air = Rc::new(RefCell::new(wifi::new_air()));
    let mut st = [
        new_station(Some(&air), MAC_A, vec![]),
        new_station(Some(&air), MAC_B, vec![]),
        new_station(Some(&air), MAC_X, vec![]),
    ];
    // A beacons every 16 "ms"
    let mut body = vec![0u8; 12 + 4];
    body[8] = 16;
    body[10] = 0x21;
    body[12] = 1;
    body[13] = 2;
    body[14] = 0x82;
    body[15] = 0x84;
    {
        let a = &mut st[0];
        put_frame(a, 0, 0x0080, BCAST, MAC_A, MAC_A, &body, 0x14);
        write16(a, 0x04808020u32, 0x0900); // BSSID = own MAC
        write16(a, 0x04808022u32, 0x00BF);
        write16(a, 0x04808024u32, 0xA100);
        write16(a, 0x0480808Cu32, 16);
        write16(a, 0x0480811Cu32, 16);
        write16(a, 0x048080EAu32, 1);
        write16(a, 0x04808008u32, 0x8000); // TXSTAT + IRQ01 after beacons
        write16(a, 0x04808080u32, 0x8000);
    }
    // X filters other BSSs out (RXFILTER bit 0 clear)
    write16(&mut st[2], 0x048080D0u32, 0);
    run(&mut st, us(40_000));
    let wr = rd(&mut st[1], 0x054) as isize;
    check(wr != 0x600, "B stored A's beacons", &format!("WRCSR {}", hex(wr as u64)));
    let hdr = 0xC00isize;
    {
        let b = &st[1];
        check(ram16(b, hdr) == 0x0011, "RXHDR[00h] = 0011h: beacon, other BSS", &hex(ram16(b, hdr) as u64));
        check(
            ram16(b, hdr + 6) == 0x14 && ram16(b, hdr + 8) == 24 + 16,
            "RXHDR rate 2 Mbit/s, length = header + body (no FCS)",
            "",
        );
        check(
            ram16(b, hdr + 12) == 0x0080 && ram16(b, hdr + 12 + 10) == 0x0900,
            "frame control and source address as sent",
            "",
        );
    }
    let b = &st[1];
    let ts0 = ram16(b, hdr + 36) as u32 | ((ram16(b, hdr + 38) as u32) << 16);
    let next = hdr + 12 + ((24 + 16 + 3) & !3);
    let ts1 = ram16(b, next + 36) as u32 | ((ram16(b, next + 38) as u32) << 16);
    check(ts1 - ts0 == 16 * 1024, "beacon timestamps 16 x 1024 us apart", &format!("{}", ts1 - ts0));
    check((rd(&mut st[1], 0x010) & 0x41) == 0x41, "B: IRQ06 and IRQ00", "");
    check(
        (rd(&mut st[0], 0x010) & 0x4082) == 0x4082 && rd(&mut st[0], 0x0B8) == 0x0301,
        "A: IRQ14, IRQ07, IRQ01 and W_TXSTAT 0301h",
        "",
    );
    check(rd(&mut st[2], 0x054) == 0x600, "X (RXFILTER bit 0 clear) ignores another BSS's beacon", "");
    // a different channel hears nothing
    let air2 = Rc::new(RefCell::new(wifi::new_air()));
    let mut fw = vec![0u8; 0x200];
    fw[0x40] = 2;
    for ch in 1..=14usize {
        let e = (5u32 << 18) | (0x1700 + ch) as u32;
        for k in 0..=2usize {
            fw[0xF2 + (ch - 1) * 6 + k] = ((e >> (8 * k)) & 0xFF) as u8;
        }
    }
    let mut st2 = [new_station(Some(&air2), MAC_A, fw.clone()), new_station(Some(&air2), MAC_B, fw.clone())];
    for (i, ch) in [(0usize, 1u16), (1, 7)] {
        write16(&mut st2[i], 0x0480817Eu32, 0x1700 + ch);
        write16(&mut st2[i], 0x0480817Cu32, 0x0014); // RF[05h] from the table
    }
    check(st2[0].w.channel == 1 && st2[1].w.channel == 7, "channel from the firmware RF table", "");
    {
        let a2 = &mut st2[0];
        put_frame(a2, 0, 0x0080, BCAST, MAC_A, MAC_A, &body, 0x14);
        write16(a2, 0x0480808Cu32, 16);
        write16(a2, 0x0480811Cu32, 16);
        write16(a2, 0x048080EAu32, 1);
        write16(a2, 0x04808080u32, 0x8000);
    }
    run(&mut st2, us(40_000));
    check(rd(&mut st2[1], 0x054) == 0x600, "a console on channel 7 does not hear channel 1", "");
}

fn unicast_ack() {
    println!("station frames: ACK and retries");
    let air = Rc::new(RefCell::new(wifi::new_air()));
    let mut st = [new_station(Some(&air), MAC_A, vec![]), new_station(Some(&air), MAC_B, vec![])];
    let body = [0x50u8, 0x49, 0x4E, 0x47];
    // to B: received and ACKed on the first try
    put_frame(&mut st[0], 0x200, 0x0108, MAC_B, MAC_A, MAC_B, &body, 0x14);
    write16(&mut st[0], 0x0480802Cu32, 0x0707);
    write16(&mut st[0], 0x048080A0u32, 0x8100);
    write16(&mut st[0], 0x048080AEu32, 1);
    run(&mut st, us(5_000));
    check(
        ram16(&st[0], 0x200) == 0x0001 && rd(&mut st[0], 0x0B8) == 0x0001,
        "TXHDR 0001h, W_TXSTAT 0001h: ACKed",
        "",
    );
    check((rd(&mut st[0], 0x02C) & 0xFF) == 7, "no retry used", "");
    check((ram16(&st[1], 0xC00) & 0x800F) == 0x0008, "B stored a data frame (no BSSID match)", "");
    // to a station nobody is: 1 + 7 tries, then status 0003h
    write16(&mut st[0], 0x04808010u32, 0xFFFF);
    put_frame(&mut st[0], 0x200, 0x0108, MAC_X, MAC_A, MAC_X, &body, 0x14);
    let t0 = st[0].s.now;
    write16(&mut st[0], 0x048080A0u32, 0x8100);
    write16(&mut st[0], 0x048080AEu32, 1);
    let mut done_at = 0i64;
    while done_at == 0 && st[0].s.now < t0 + us(20_000) {
        let until = st[0].s.now + AIR_QUANTUM;
        run(&mut st, until);
        if (rd(&mut st[0], 0x0A0) & 0x8000) == 0 {
            done_at = st[0].s.now;
        }
    }
    let tries = 8i64;
    let per: i64 = 192 + (24 + 4 + 4) * 4 + 10 + 192 + 14 * 4; // frame + ACK timeout, us
    let took = (done_at - t0) * 1_000_000 / sched::MASTER_HZ as i64;
    check(
        ram16(&st[0], 0x200) == 0x0003 && (rd(&mut st[0], 0x0B8) & 3) == 3,
        "unanswered: TXHDR 0003h, W_TXSTAT failed",
        "",
    );
    check(
        (took - tries * per).abs() <= 70,
        "8 attempts of frame + ACK timeout",
        &format!("{} us vs {}", took, tries * per),
    );
    let c = rd(&mut st[0], 0x1C0) == 8;
    let d = format!("{}", rd(&mut st[0], 0x1C0));
    check(c, "W_TX_ERR_COUNT counts every missed ACK", &d);
}

fn rx_ring() {
    println!("RX ring");
    let air = Rc::new(RefCell::new(wifi::new_air()));
    let mut st = [new_station(Some(&air), MAC_A, vec![]), new_station(Some(&air), MAC_B, vec![])];
    // a small ring at 1000h..1040h: room for one 52-byte entry, not two
    write16(&mut st[1], 0x04808050u32, 0x5000);
    write16(&mut st[1], 0x04808052u32, 0x5040);
    write16(&mut st[1], 0x04808056u32, 0x0800);
    write16(&mut st[1], 0x0480805Au32, 0x0800);
    write16(&mut st[1], 0x04808030u32, 0x8001);
    let mut body = vec![0u8; 16];
    for i in 0..16usize {
        body[i] = (0xA0 + i) as u8;
    }
    for _n in 0..=1 {
        put_frame(&mut st[0], 0x200, 0x0108, MAC_B, MAC_A, MAC_B, &body, 0x14);
        write16(&mut st[0], 0x048080A0u32, 0x8100);
        write16(&mut st[0], 0x048080AEu32, 1);
        let until = st[0].s.now + us(6_000);
        run(&mut st, until);
    }
    check(rd(&mut st[1], 0x054) == 0x800 + (12 + 40) / 2, "first frame stored, WRCSR after it", "");
    // a dropped frame is not ACKed, so every try is dropped again
    check(
        (rd(&mut st[1], 0x1B4) & 0xFF) == 8 && ram16(&st[0], 0x200) == 3,
        "second dropped on all 8 tries (W_RXSTAT RXBUF-full count), sender fails",
        "",
    );
    // read it back through W_RXBUF_RD_DATA across the END -> BEGIN wrap
    write16(&mut st[1], 0x0480805Au32, 0x0800 + 26);
    put_frame(&mut st[0], 0x200, 0x0108, MAC_B, MAC_A, MAC_B, &body, 0x14);
    write16(&mut st[0], 0x048080A0u32, 0x8100);
    write16(&mut st[0], 0x048080AEu32, 1);
    let until = st[0].s.now + us(6_000);
    run(&mut st, until);
    write16(&mut st[1], 0x04808058u32, 0x1034); // second entry starts at 1034h
    let mut got: Vec<u16> = Vec::new();
    for _i in 0..6 {
        got.push(rd(&mut st[1], 0x060));
    }
    check(
        got[0] == 0x0018 && got[4] == 40,
        "RX header read through RD_DATA",
        &format!("@[{}]", got.iter().map(|v| v.to_string()).collect::<Vec<_>>().join(", ")),
    );
    let c = rd(&mut st[1], 0x058) == 0x1000;
    let d = hex(rd(&mut st[1], 0x058) as u64);
    check(c, "RD_ADDR wrapped END -> BEGIN", &d);
}

// ---------------------------------------------------------------------------
// The wifi_link ROM on whole machines

/// Nim's `/` (joinPath) for the two paths it builds here.
fn join(a: &str, b: &str) -> String {
    if a.is_empty() {
        b.to_string()
    } else if a.ends_with('/') {
        format!("{}{}", a, b)
    } else {
        format!("{}/{}", a, b)
    }
}

fn readbytes(p: &str) -> Vec<u8> {
    if p.len() == 0 || !std::path::Path::new(p).is_file() {
        return vec![];
    }
    std::fs::read(p).unwrap_or_default()
}

fn res(n: &Nds, i: isize) -> u32 {
    let o = (0x200000 + 4 * i) as usize;
    n.main_ram[o] as u32
        | ((n.main_ram[o + 1] as u32) << 8)
        | ((n.main_ram[o + 2] as u32) << 16)
        | ((n.main_ram[o + 3] as u32) << 24)
}

const RES_MAGIC: u32 = 0x49464957u32;

fn main() {
    beacon_and_filter();
    unicast_ack();
    rx_ring();

    let home = std::env::var("HOME").unwrap_or_default();
    let roms = std::env::var("DINGBAT_NDS_ROMS").unwrap_or_else(|_| join(&home, ".cache/dingbat-nds/roms"));
    let rom_path = join(&roms, "wifi_link.nds");
    let bios_dir = std::env::var("DINGBAT_NDS_BIOS").unwrap_or_default();

    if !std::path::Path::new(&rom_path).is_file() {
        println!("wifi_link ROM: missing ({}; tests/nds/tools/build_wifi.sh), skipped", rom_path);
    } else {
        let rom = readbytes(&rom_path);
        let b9 = readbytes(&if bios_dir.len() > 0 { join(&bios_dir, "bios9.bin") } else { String::new() });
        let b7 = readbytes(&if bios_dir.len() > 0 { join(&bios_dir, "bios7.bin") } else { String::new() });
        let mut fw = readbytes(&if bios_dir.len() > 0 { join(&bios_dir, "firmware.bin") } else { String::new() });
        if fw.len() == 0 {
            fw = boot::synth_firmware();
        }
        let mut mac2 = [0u8; 6];
        for i in 0..=5usize {
            mac2[i] = fw[0x36 + i];
        }
        mac2[5] = mac2[5] ^ 0x5A;

        let machine = |fw: Vec<u8>, host: bool| -> Box<Nds> {
            let mut result = nds::new_nds(rom.clone(), b9.clone(), b7.clone(), fw, false, nbDirect);
            if host {
                nds::set_button(&mut result, nbA, true);
            }
            result
        };

        // two_consoles
        {
            println!("wifi_link: host + client");
            let host = machine(fw.clone(), true);
            let client = machine(firmware_with_mac(&fw, mac2), false);
            // PORT: the link owns the machines: host = machines[0], client = machines[1]
            let mut link = new_air_link(vec![host, client]);
            const H: usize = 0;
            const C: usize = 1;
            let mut f = 0isize;
            while f < 900 && (res(&link.machines[H], 0) != RES_MAGIC || res(&link.machines[C], 0) != RES_MAGIC) {
                run_frames(&mut link, 1);
                f += 1;
                if f == 10 {
                    nds::set_button(&mut link.machines[H], nbA, false);
                }
            }
            println!(
                "  ({} frames, {} frames on the air, {} late)",
                f,
                link.air.borrow().frames,
                link.air.borrow().late
            );
            let host = &link.machines[H];
            let client = &link.machines[C];
            check(res(host, 0) == RES_MAGIC && res(client, 0) == RES_MAGIC, "both finished", "");
            check(res(host, 1) == 1 && res(client, 1) == 2, "roles from the A button", "");
            check(
                (res(host, 2) >> 24) == mac2[5] as u32 && (res(client, 2) >> 24) == fw[0x3B] as u32,
                "each learnt the other's MAC",
                &format!("{} {}", hex(res(host, 2) as u64), hex(res(client, 2) as u64)),
            );
            check(res(host, 3) >= 3, "host: beacon timeslots", &format!("{}", res(host, 3)));
            check(
                (res(host, 4) & 0xFFFF) == 0x0301 && (res(host, 4) >> 16) == 1,
                "host: beacon W_TXSTAT 0301h, TXHDR 0001h",
                &hex(res(host, 4) as u64),
            );
            check(
                (res(host, 5) as i64 - 0x40 * 1024).abs() <= 40,
                "host: beacons 64 x 1024 us apart",
                &format!("{}", res(host, 5)),
            );
            check(
                (res(host, 6) as i64 - 88 * 4).abs() <= 40,
                "host: beacon IRQ07 -> IRQ01 = 88 bytes at 2 Mbit/s",
                &format!("{}", res(host, 6)),
            );
            check(res(client, 3) >= 2, "client: beacons received", &format!("{}", res(client, 3)));
            check(
                (res(client, 4) & 0xFFFF) == 0x0011 && (res(client, 4) >> 16) == 0x14,
                "client: beacon RXHDR 0011h at 2 Mbit/s",
                &hex(res(client, 4) as u64),
            );
            check(res(client, 5) == 84, "client: beacon length 84 (88 less FCS)", &format!("{}", res(client, 5)));
            check(
                res(client, 6) == 0x40 * 1024,
                "client: timestamps 64 x 1024 us apart",
                &format!("{}", res(client, 6)),
            );
            check(
                res(client, 7) == 0x0040D1B5u32,
                "client: game ID from the Nintendo tag",
                &hex(res(client, 7) as u64),
            );
            check((res(client, 8) & 0xFFFF) == 0x000F, "client: 4 PINGs ACKed", &hex(res(client, 8) as u64));
            check(
                (res(host, 7) & 0xFFFF) == 4 && (res(host, 7) >> 16) == 0x8018,
                "host: 4 PINGs, RXHDR 8018h (data, own BSS)",
                &hex(res(host, 7) as u64),
            );
            check((res(host, 8) & 0xFFFF) == 0x000F, "host: 4 PONGs ACKed", &hex(res(host, 8) as u64));
            check(
                (res(client, 9) & 0xFFFF) == 4 && res(client, 10) == 3,
                "client: 4 PONGs, the last for PING 3",
                &format!("{} {}", hex(res(client, 9) as u64), hex(res(client, 10) as u64)),
            );
            check(
                (res(host, 9) & 0xFF) == 8 && ((res(host, 9) >> 16) & 0xFF) == 8,
                "host: 8 multiplay rounds okay, 8 REPLYs",
                &hex(res(host, 9) as u64),
            );
            check(
                (res(host, 10) & 0xFFFF) == 0x801E && (res(host, 10) >> 16) == 28,
                "host: REPLY RXHDR 801Eh, 28 bytes",
                &hex(res(host, 10) as u64),
            );
            check(
                res(host, 11) == 0x52504C07u32,
                "host: last REPLY carries the client's 8th payload",
                &hex(res(host, 11) as u64),
            );
            check(
                (res(host, 13) & 0xFFFF) == 0 && (res(host, 13) >> 16) == 0x0B01,
                "host: no slave missed, W_TXSTAT 0B01h after the ACK",
                &hex(res(host, 13) as u64),
            );
            check(
                (res(client, 11) & 0xFFFF) == 8 && (res(client, 11) >> 16) == 0x801C,
                "client: 8 CMDs, RXHDR 801Ch",
                &hex(res(client, 11) as u64),
            );
            check(res(client, 12) == 0x434D4407u32, "client: last CMD payload", &hex(res(client, 12) as u64));
            check(
                (res(client, 13) & 0xFFFF) == 8 && (res(client, 13) >> 16) == 0x801D,
                "client: 8 CMD ACKs, RXHDR 801Dh",
                &hex(res(client, 13) as u64),
            );
            check(link.air.borrow().late == 0, "no frame reached a receiver late", "");
            // the same run with the machines stepped in the other order inside each
            // quantum: identical results (docs/nds/wifi.md, Lockstep)
            let host2 = machine(fw.clone(), true);
            let client2 = machine(firmware_with_mac(&fw, mac2), false);
            // PORT: client2 = machines[0], host2 = machines[1]
            let mut link2 = new_air_link(vec![client2, host2]);
            const C2: usize = 0;
            const H2: usize = 1;
            for g in 0..f {
                run_frames(&mut link2, 1);
                if g + 1 == 10 {
                    nds::set_button(&mut link2.machines[H2], nbA, false);
                }
            }
            let mut same = link2.air.borrow().frames == link.air.borrow().frames;
            let host = &link.machines[H];
            let client = &link.machines[C];
            let host2 = &link2.machines[H2];
            let client2 = &link2.machines[C2];
            for i in 0..24isize {
                if res(host2, i) != res(host, i) || res(client2, i) != res(client, i) {
                    same = false;
                }
            }
            check(
                same && host2.main_ram == host.main_ram && client2.main_ram == client.main_ram,
                "machine order inside a quantum does not change anything",
                "",
            );
        }

        // host_alone
        {
            println!("wifi_link: host alone");
            let mut host = machine(fw.clone(), true);
            let mut f = 0isize;
            while f < 900 && res(&host, 0) != RES_MAGIC {
                nds::run_frame(&mut host);
                f += 1;
            }
            check(res(&host, 0) == RES_MAGIC, "finished", &format!("{} frames", f));
            check((res(&host, 4) & 0xFFFF) == 0x0301, "beacons still go out", &hex(res(&host, 4) as u64));
            check(
                ((res(&host, 9) >> 8) & 0xFF) == 8 && (res(&host, 13) & 0xFFFF) == 2,
                "every CMD round: TXHDR 0005h, slave 1 missing",
                &format!("{} {}", hex(res(&host, 9) as u64), hex(res(&host, 13) as u64)),
            );
        }

        // client_alone
        {
            println!("wifi_link: client alone");
            let mut client = machine(fw.clone(), false);
            let mut f = 0isize;
            while f < 900 && res(&client, 0) != RES_MAGIC {
                nds::run_frame(&mut client);
                f += 1;
            }
            check(res(&client, 0) == RES_MAGIC, "finished", &format!("{} frames", f));
            check(res(&client, 3) == 0, "no beacons", "");
            check(
                (res(&client, 8) & 0x1FF) == 0x100,
                "the PING fails (TXHDR 0003h)",
                &hex(res(&client, 8) as u64),
            );
            check(res(&client, 15) == 8, "W_TX_ERR_COUNT 8", &format!("{}", res(&client, 15)));
        }
    }

    let n = failures.with(|f| f.get());
    if n > 0 {
        println!("{} FAILED", n);
        std::process::exit(1);
    }
    println!("all passed");
}
