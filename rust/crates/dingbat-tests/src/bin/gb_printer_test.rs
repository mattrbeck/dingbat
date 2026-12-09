//! Game Boy Printer protocol unit tests: drive GbPrinter.feed directly with
//! hand-built packets and assert the byte-exact replies, image assembly, RLE,
//! checksum handling, and resync.
#![forbid(unsafe_code)]
#![allow(non_snake_case, non_upper_case_globals, unused)]

use std::cell::Cell;

use dingbat_core::gb::printer::*;

thread_local! {
    static failures: Cell<isize> = const { Cell::new(0) };
}

fn check(cond: bool, label: &str) {
    if cond {
        println!("  ok: {}", label);
    } else {
        println!("  FAIL: {}", label);
        failures.set(failures.get() + 1);
    }
}

fn build_packet(cmd: u8, payload: &[u8], compressed: bool, corrupt_chk: bool) -> Vec<u8> {
    let mut result: Vec<u8> = vec![
        0x88u8,
        0x33,
        cmd,
        if compressed { 1u8 } else { 0u8 },
        (payload.len() & 0xFF) as u8,
        (payload.len() >> 8) as u8,
    ];
    result.extend_from_slice(payload);
    let mut chk: u16 = cmd as u16
        + (if compressed { 1u16 } else { 0u16 })
        + (payload.len() & 0xFF) as u16
        + (payload.len() >> 8) as u16;
    for b in payload {
        chk += *b as u16;
    }
    if corrupt_chk {
        chk += 1;
    }
    result.push((chk & 0xFF) as u8);
    result.push((chk >> 8) as u8);
    result.push(0); // ack slot
    result.push(0); // status slot
    result
}

/// `build_packet` with its Nim defaults (compressed = false, corrupt_chk = false).
fn pkt(cmd: u8, payload: &[u8]) -> Vec<u8> {
    build_packet(cmd, payload, false, false)
}

fn send(prn: &mut GbPrinter, packet: &[u8]) -> Vec<u8> {
    let mut result: Vec<u8> = Vec::new();
    for b in packet {
        result.push(feed(prn, *b));
    }
    result
}

fn last(s: &[u8]) -> u8 {
    s[s.len() - 1]
}
fn ack(s: &[u8]) -> u8 {
    s[s.len() - 2]
}

// One full 20x2-tile band of a given per-tile (lo, hi) row byte pair
fn band(lo: u8, hi: u8) -> Vec<u8> {
    let mut result = vec![0u8; 40 * 16];
    for t in 0..40 {
        for row in 0..8 {
            result[t * 16 + row * 2] = lo;
            result[t * 16 + row * 2 + 1] = hi;
        }
    }
    result
}

/// Nim's `$` on a `seq[uint8]`: `@[6, 4]`.
fn seq_str(s: &[u8]) -> String {
    let parts: Vec<String> = s.iter().map(|v| v.to_string()).collect();
    format!("@[{}]", parts.join(", "))
}

fn main() {
    println!("init/status basics");
    {
        let mut prn = new_gb_printer();
        let r = send(&mut prn, &pkt(0x01, &[]));
        check(r.len() == 10, "INIT packet is 10 reply slots");
        for i in 0..8 {
            check(r[i] == 0, &format!("pre-ack slot {} replies 0", i));
        }
        check(ack(&r) == 0x81, "ack slot replies 0x81");
        check(last(&r) == 0x00, "status after INIT is idle");
    }

    println!("data + print lifecycle");
    {
        let mut prn = new_gb_printer();
        let _ = send(&mut prn, &pkt(0x01, &[]));
        for _ in 0..3 {
            // 3 bands = 48 rows, a real (if small) photo
            let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00)));
        }
        let _ = send(&mut prn, &pkt(0x04, &[])); // conventional flush
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0x13, 0xE4, 0x40]));
        check(printing(&prn), "PRINT starts printing");
        let mut frames = 0;
        while printing(&prn) && frames < 1000 {
            tick_frame(&mut prn);
            frames += 1;
        }
        check(frames >= 30, &format!("print takes hardware-ish time, took {}", frames));
        check(prn.outbox.len() == 1, "sheets=1 emitted a strip");
        check(prn.outbox[0].len() == 160 * 48, "three bands = 160x48 pixels");
        let mut all_white = true;
        for px in prn.outbox[0].iter() {
            if *px != 0 {
                all_white = false;
            }
        }
        check(all_white, "zero tile data maps to shade 0 via palette 0xE4");
    }

    // Pan Docs, "Game Boy Printer", Example: INIT $00; DATA $00, then $08; the
    // empty DATA $08; PRINT $08; STATUS $06 until the print ends, then $04.
    println!("status sequence (Pan Docs example)");
    {
        let mut prn = new_gb_printer();
        let status_pkt = pkt(0x0F, &[]);
        check(last(&send(&mut prn, &pkt(0x01, &[]))) == 0x00, "INIT replies $00");
        check(last(&send(&mut prn, &pkt(0x04, &band(0x00, 0x00)))) == 0x00, "DATA's own reply is still $00");
        check(last(&send(&mut prn, &status_pkt)) == 0x08, "STATUS after DATA: $08, ready to print");
        check(last(&send(&mut prn, &pkt(0x04, &band(0x00, 0x00)))) == 0x08, "a second DATA replies $08");
        check(last(&send(&mut prn, &pkt(0x04, &[]))) == 0x08, "the empty DATA replies $08");
        check(last(&send(&mut prn, &status_pkt)) == 0x08, "the empty DATA changes nothing");
        check(
            last(&send(&mut prn, &pkt(0x02, &[1u8, 0x13, 0xE4, 0x40]))) == 0x08,
            "PRINT's own reply is still $08",
        );
        check(printing(&prn), "PRINT starts the print");
        let mut polls = 0;
        let mut busy = 0;
        while printing(&prn) && polls < 1000 {
            if last(&send(&mut prn, &status_pkt)) == 0x06 {
                busy += 1;
            }
            polls += 1;
            tick_frame(&mut prn);
        }
        check(
            polls >= 30 && busy == polls,
            &format!("every STATUS during the print reads $06 ({} of {})", busy, polls),
        );
        check(last(&send(&mut prn, &status_pkt)) == 0x04, "STATUS after the print: $04, done");
        check(last(&send(&mut prn, &status_pkt)) == 0x04, "$04 holds while the game keeps talking");
        check(
            last(&send(&mut prn, &pkt(0x01, &[]))) == 0x00,
            "INIT straight after a print replies $00, not the old $04",
        );
        check(last(&send(&mut prn, &status_pkt)) == 0x00, "and leaves $00");
    }

    println!("a slow poller still reads the end of the print");
    {
        // One STATUS every 10 frames, past the 100 ms (6-frame) packet timeout: the
        // timeout neither aborts the print nor takes the $04 away. Hello Kitty
        // Pocket Camera is reported to send PRINT again for ever if a poll after
        // the print reads $00, so done stays until the game starts something new.
        let mut prn = new_gb_printer();
        let status_pkt = pkt(0x0F, &[]);
        let _ = send(&mut prn, &pkt(0x01, &[]));
        for _ in 0..3 {
            let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00)));
        }
        let _ = send(&mut prn, &pkt(0x04, &[]));
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0x13, 0xE4, 0x40]));
        let mut seen: Vec<u8> = Vec::new();
        for _ in 0..60 {
            for _ in 0..10 {
                tick_frame(&mut prn);
            }
            let s = last(&send(&mut prn, &status_pkt));
            if seen.len() == 0 || seen[seen.len() - 1] != s {
                seen.push(s);
            }
        }
        check(
            seen == vec![0x06u8, 0x04],
            &format!("polls 10 frames apart read $06, then $04 and nothing after (got {})", seq_str(&seen)),
        );
        check(
            prn.outbox.len() == 1 && prn.outbox[0].len() == 160 * 48,
            "the print ran to its end under slow polls",
        );
        for _ in 0..600 {
            tick_frame(&mut prn);
        }
        check(last(&send(&mut prn, &status_pkt)) == 0x04, "ten seconds of silence later: still $04");
        check(!printing(&prn) && prn.outbox.len() == 1, "and nothing printed twice");
        for _ in 0..10 {
            tick_frame(&mut prn);
        }
        check(last(&send(&mut prn, &pkt(0x01, &[]))) == 0x00, "INIT ends it: $00");
        for _ in 0..10 {
            tick_frame(&mut prn);
        }
        check(last(&send(&mut prn, &status_pkt)) == 0x00, "and it stays $00");
    }

    println!("a new transfer without INIT ends the done state");
    {
        let mut prn = new_gb_printer();
        let status_pkt = pkt(0x0F, &[]);
        for _ in 0..3 {
            let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00)));
        }
        let _ = send(&mut prn, &pkt(0x04, &[]));
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0x13, 0xE4, 0x40]));
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(last(&send(&mut prn, &status_pkt)) == 0x04, "print done: $04");
        check(last(&send(&mut prn, &pkt(0x04, &[]))) == 0x04, "an empty DATA leaves $04");
        let mut replies: Vec<u8> = Vec::new();
        for _ in 0..3 {
            replies.push(last(&send(&mut prn, &pkt(0x04, &band(0xFF, 0xFF)))));
        }
        replies.push(last(&send(&mut prn, &pkt(0x04, &[]))));
        replies.push(last(&send(&mut prn, &status_pkt)));
        check(
            replies == vec![0x04u8, 0x08, 0x08, 0x08, 0x08],
            &format!("DATA after done replies $04 then $08, never $0C (got {})", seq_str(&replies)),
        );
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0x13, 0xE4, 0x40]));
        check(last(&send(&mut prn, &status_pkt)) == 0x06, "the second print runs: $06");
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(
            last(&send(&mut prn, &status_pkt)) == 0x04 && prn.outbox.len() == 2 && prn.outbox[1].len() == 160 * 48,
            "and ends $04 with its own 48 rows",
        );
        // A DATA while a print is still running does not take its $06 away.
        let mut prn2 = new_gb_printer();
        for _ in 0..3 {
            let _ = send(&mut prn2, &pkt(0x04, &band(0x00, 0x00)));
        }
        let _ = send(&mut prn2, &pkt(0x02, &[1u8, 0x13, 0xE4, 0x40]));
        let _ = send(&mut prn2, &pkt(0x04, &band(0x00, 0x00)));
        check((last(&send(&mut prn2, &status_pkt)) & 0x06) == 0x06, "DATA during a print keeps bits 2 and 1");
    }

    println!("idle timeout returns the printer to $00");
    {
        let mut prn = new_gb_printer();
        let status_pkt = pkt(0x0F, &[]);
        let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00)));
        check(last(&send(&mut prn, &status_pkt)) == 0x08, "data waiting");
        for _ in 0..6 {
            tick_frame(&mut prn);
        }
        check(last(&send(&mut prn, &status_pkt)) == 0x00, "100 ms of silence drops the buffer and its $08");
        let _ = send(&mut prn, &pkt(0x07, &[]));
        check(last(&send(&mut prn, &status_pkt)) == 0x10, "packet error set");
        for _ in 0..6 {
            tick_frame(&mut prn);
        }
        check(last(&send(&mut prn, &status_pkt)) == 0x00, "and the timeout clears that too");
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0, 0xE4, 0x40]));
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(prn.outbox.len() == 0, "nothing was left to print");
    }

    println!("break and error bits");
    {
        let mut prn = new_gb_printer();
        let status_pkt = pkt(0x0F, &[]);
        for _ in 0..3 {
            let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00)));
        }
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0, 0xE4, 0x40]));
        check(last(&send(&mut prn, &status_pkt)) == 0x06, "printing");
        let _ = send(&mut prn, &pkt(0x08, &[]));
        check(
            !printing(&prn) && last(&send(&mut prn, &status_pkt)) == 0x00,
            "BREAK stops the print: $00",
        );
        let bad = send(&mut prn, &build_packet(0x04, &band(0, 0), false, true));
        check(last(&bad) == 0x01, "a bad checksum reports bit 0 alone");
        check(last(&send(&mut prn, &status_pkt)) == 0x00, "and the rejected DATA is not waiting");
        let _ = send(&mut prn, &pkt(0x07, &[]));
        check(last(&send(&mut prn, &status_pkt)) == 0x10, "an unknown command sets the packet-error bit");
        check(last(&send(&mut prn, &pkt(0x01, &[]))) == 0x00, "INIT clears it");
    }

    println!("paper-feed strips stay out of the gallery");
    {
        let mut prn = new_gb_printer();
        let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00))); // 16 rows only
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0x03, 0xE4, 0x40]));
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(prn.outbox.len() == 0, "a 16-row feed is not a photograph");
    }

    println!("pixel decode + palette");
    {
        let mut prn = new_gb_printer();
        for _ in 0..3 {
            let _ = send(&mut prn, &pkt(0x04, &band(0xFF, 0x00))); // shade 1
        }
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0, 0xE4, 0x40]));
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        let _ = send(&mut prn, &pkt(0x0F, &[]));
        check(
            prn.outbox.len() == 1 && prn.outbox[0][0] == 1,
            "lo-plane bits decode to shade 1 under identity palette",
        );
        let mut prn2 = new_gb_printer();
        for _ in 0..3 {
            let _ = send(&mut prn2, &pkt(0x04, &band(0xFF, 0xFF))); // shade 3
        }
        let _ = send(&mut prn2, &pkt(0x02, &[1u8, 0, 0x1B, 0x40])); // inverted pal
        while printing(&prn2) {
            tick_frame(&mut prn2);
        }
        check(
            prn2.outbox.len() == 1 && prn2.outbox[0][0] == 0,
            "shade 3 under inverted palette 0x1B maps to 0",
        );
    }

    println!("multi-print strips (sheets=0 appends)");
    {
        let mut prn = new_gb_printer();
        for _ in 0..2 {
            let _ = send(&mut prn, &pkt(0x04, &band(0x00, 0x00)));
        }
        let _ = send(&mut prn, &pkt(0x02, &[0u8, 0, 0xE4, 0x40])); // no feed
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(prn.outbox.len() == 0, "sheets=0 holds the strip open");
        let _ = send(&mut prn, &pkt(0x01, &[])); // INIT between segments
        for _ in 0..2 {
            let _ = send(&mut prn, &pkt(0x04, &band(0xFF, 0xFF)));
        }
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0, 0xE4, 0x40])); // feed
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(
            prn.outbox.len() == 1 && prn.outbox[0].len() == 160 * 64,
            "second print with feed emits the combined 64-row strip",
        );
    }

    println!("checksum failure");
    {
        let mut prn = new_gb_printer();
        let r = send(&mut prn, &build_packet(0x04, &band(0, 0), false, true));
        check((last(&r) & 0x01) != 0, "bad checksum reports the error in its own ack");
        let p = send(&mut prn, &pkt(0x02, &[1u8, 0, 0xE4, 0x40]));
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        let _ = send(&mut prn, &pkt(0x0F, &[]));
        check(
            prn.outbox.len() == 0 || prn.outbox[0].len() == 0,
            "rejected DATA never reached the buffer",
        );
    }

    println!("rle compression");
    {
        // 640 zero bytes: 4 runs of 129 + one run of 124
        let mut comp: Vec<u8> = Vec::new();
        for _ in 0..4 {
            comp.push(0xFF); // 0x80 | 0x7F -> 129 copies
            comp.push(0x00);
        }
        comp.push(0x80u8 | 122); // 124 copies
        comp.push(0x00);
        let mut prn = new_gb_printer();
        let r = send(&mut prn, &build_packet(0x04, &comp, true, false));
        check(last(&r) == 0x00, "compressed DATA accepted");
        for _ in 0..2 {
            let _ = send(&mut prn, &build_packet(0x04, &comp, true, false));
        }
        let _ = send(&mut prn, &pkt(0x02, &[1u8, 0, 0xE4, 0x40]));
        while printing(&prn) {
            tick_frame(&mut prn);
        }
        check(
            prn.outbox.len() == 1 && prn.outbox[0].len() == 160 * 48,
            "three decompressed bands = a 48-row strip",
        );
    }

    println!("resync after garbage");
    {
        let mut prn = new_gb_printer();
        for b in [0x12u8, 0x88, 0x21, 0xFF, 0x33] {
            let _ = feed(&mut prn, b);
        }
        let r = send(&mut prn, &pkt(0x01, &[]));
        check(ack(&r) == 0x81 && last(&r) == 0x00, "parser resyncs on the next magic");
    }

    if failures.get() == 0 {
        println!("ALL PRINTER TESTS PASSED");
    } else {
        println!("{} PRINTER TEST(S) FAILED", failures.get());
        std::process::exit(1);
    }
}
