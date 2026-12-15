//! Port of src/dingbat/nds/rewinding.nim: the DS core's rewind ring as the
//! web and iOS front ends keep it (aligned payloads every REWIND_INTERVAL
//! frames, a thumbnail of both screens, no keyframes). The thumbnail, once a
//! second, feeds the scrubber and Report a Bug's timeline. A keyframe would be
//! a ~2 MB zlib of the whole payload, a visible stall every few seconds, so a
//! seek inflates its way back from the newest snapshot instead
//! (docs/nds/savestate.md "Rewind's aligned payloads").
//!
//! Nim's nilable `Rewind` ref is `Option<&mut Rewind>` here.

use crate::common::rewind::{REWIND_INTERVAL, Rewind, RewindThumb, new_rewind};
use crate::nds::*;

pub const NDS_RW_THUMB_W: isize = 256; // both screens whole, top above bottom
pub const NDS_RW_THUMB_H: isize = 384;

impl Nds {
    pub fn nds_rewind_thumb(&self) -> RewindThumb {
        let mut both = vec![0u16; 256 * 384];
        both[0..256 * 192].copy_from_slice(&self.gpu.top[0..256 * 192]);
        both[256 * 192..256 * 384].copy_from_slice(&self.gpu.bottom[0..256 * 192]);
        RewindThumb { w: NDS_RW_THUMB_W, h: NDS_RW_THUMB_H, pixels: bgr555_bytes(&both) }
    }
}

pub fn new_nds_rewind(cap: isize) -> Rewind {
    new_rewind(cap, REWIND_INTERVAL, 0)
}

/// Before running a frame: a snapshot nds_rewind_tick takes after it (and
/// its thumbnail) needs the 1x screens whole, since a rewind hold or a
/// scrub shows the snapshot's own screens; so a frame the host GPU would
/// draw alone (gpu3d.nim, the skip) is rasterised on the CPU too. One
/// frame in REWIND_INTERVAL.
pub fn nds_rewind_frame(rw: Option<&mut Rewind>, n: &mut Nds) {
    n.gpu.want_dots = match rw {
        Some(rw) => rw.push_next(),
        None => false,
    };
}

/// Once per emulated frame (a powered-off DS is not recorded: there is
/// nothing to come back to).
pub fn nds_rewind_tick(rw: Option<&mut Rewind>, n: &mut Nds) {
    let Some(rw) = rw else { return };
    if n.powered_off() {
        return;
    }
    let _ = rw.maybe_push(n, &mut |n: &mut Nds| n.state_payload(true), Some(&mut |n: &mut Nds| n.nds_rewind_thumb()));
}

impl Nds {
    /// What reaches the game's battery file: the cart's save chip. A scrubber
    /// commit that would change it asks first, as for GB/GBA.
    pub fn nds_save_chip(&self) -> Vec<u8> {
        self.cart.backup.data.clone()
    }
}
