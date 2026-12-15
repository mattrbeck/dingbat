//! Port of src/dingbat/nds/air.nim.
//!
//! Nim's `Air.stations` holds every console's Wifi, and `post` (each
//! other station's `queue_rx`) and the ACK in `deliver` (the sender's
//! `got_ack`) act on the other consoles at once. A Rust machine cannot reach
//! the others, so io/wifi.rs leaves those calls in `air.mail` and
//! `deliver_mail` makes them, in the order they were posted, after each
//! machine's `run_until` returns (and before the first, for mail left by
//! register writes between steps). A console only changes while it runs and
//! the consoles run one after another, so each call finds its receiver as
//! Nim's direct call did.
//! Ownership: the AirLink owns its machines (`machines: Vec<Box<Nds>>`,
//! types.rs); callers reach them as `l.machines[i]`, machine i = station i.
//! `{.push quirky.}` dropped (knobs.rs says why).

use crate::nds::*;

// Every machine runs to the same master-cycle target before any goes further.
// A frame is posted when its carrier starts and first acts on a receiver after
// its preamble, 96 us at the least, so a shorter quantum keeps every delivery in
// the receiver's future: no rollback, no reordering, and no dependence on the
// order the machines run in (docs/nds/wifi.md "The model").
pub const AIR_QUANTUM: i64 = 4096; // master cycles per lockstep step: 61 us < 96 us

/// A console on an Air: its Wifi and the scheduler that Wifi runs on.
pub trait AirStation {
    fn radio(&mut self) -> (&mut Wifi, &mut NdsScheduler);
}

impl AirStation for Nds {
    fn radio(&mut self) -> (&mut Wifi, &mut NdsScheduler) {
        (&mut self.wifi, &mut self.sched)
    }
}

impl<T: AirStation> AirStation for Box<T> {
    fn radio(&mut self) -> (&mut Wifi, &mut NdsScheduler) {
        (**self).radio()
    }
}

/// Nim makes these calls inside `post` / `deliver`; `stations[k]` is
/// the console attached to `air` as station k.
pub fn deliver_mail<T: AirStation>(air: &Mutex<Air>, stations: &mut [T]) {
    let mail = std::mem::take(&mut wifi::lock_air(air).mail);
    if mail.is_empty() {
        return;
    }
    let order = wifi::lock_air(air).stations.clone();
    for m in mail {
        match m {
            AirMail::Frame(f) => {
                // wifi.nim `post`: `for s in air.stations: if s.station != f.sender: s.queue_rx(f)`
                for &s in order.iter() {
                    if s != f.sender {
                        let (w, sched) = stations[s as usize].radio();
                        debug_assert!(w.station == s);
                        w.queue_rx(sched, f.clone());
                    }
                }
            }
            AirMail::Ack { station, serial } => {
                // wifi.nim `deliver`: `w.air.stations[f.sender].got_ack(f.serial)`
                let (w, _) = stations[station as usize].radio();
                w.got_ack(serial);
            }
        }
    }
}

/// A copy of `fw` with another console MAC (firmware[036h]) and its wifi
/// settings CRC16 (firmware[02Ah], initial value 0, over 02Ch..02Ch+[02Ch]-1:
/// GBATEK "DS Firmware Header") made valid again, so two consoles in one
/// process can share one dump.
pub fn firmware_with_mac(fw: &[u8], mac: [u8; 6]) -> Vec<u8> {
    let mut result = fw.to_vec();
    if result.len() < 0x200 {
        return result;
    }
    result[0x36..0x3C].copy_from_slice(&mac);
    let n = result[0x2C] as isize | ((result[0x2D] as isize) << 8);
    if n > 0 && 0x2C + n <= result.len() as isize {
        let c = boot::crc16(&result[0x2C..(0x2C + n) as usize], 0);
        result[0x2A] = (c & 0xFF) as u8;
        result[0x2B] = (c >> 8) as u8;
    }
    result
}

pub fn new_air_link(machines: Vec<Box<Nds>>) -> AirLink {
    let mut result = AirLink { machines, air: Arc::new(Mutex::new(Air::default())), now: 0 };
    for m in result.machines.iter() {
        result.now = result.now.max(m.sched.now);
    }
    for m in result.machines.iter_mut() {
        let firmware = m.spi.firmware.clone();
        let offset = result.now - m.sched.now;
        m.wifi.attach(result.air.clone(), firmware, offset);
    }
    result
}

impl AirLink {
    pub fn step(&mut self, cycles: i64) {
        let target = self.now + cycles;
        deliver_mail(&self.air, &mut self.machines);
        while self.now < target {
            let q = target.min(self.now + AIR_QUANTUM);
            for i in 0..self.machines.len() {
                let m = &mut self.machines[i];
                let t = q - m.wifi.air_offset;
                m.run_until(t);
                deliver_mail(&self.air, &mut self.machines);
            }
            self.now = q;
        }
    }

    pub fn run_frames(&mut self, frames: isize) {
        for _ in 0..frames {
            for m in self.machines.iter_mut() {
                m.frame_done = false;
            }
            self.step(sched::FRAME_CYCLES);
        }
    }
}
