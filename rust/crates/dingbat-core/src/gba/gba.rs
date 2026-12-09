use super::*;

// PORT: TEMPORARY stubs so the crate builds before the glue is ported. The
// glue translator replaces both with the ports of gba.nim's `gba_dispatch`
// closure (the event switch) and post_init's pump closure.
pub fn gba_dispatch(gba: &mut Gba, kind: EventType) {
    let _ = (gba, kind);
    todo!("gba_dispatch: port of gba.nim gba_dispatch")
}

pub fn gba_pump(gba: &mut Gba) {
    let _ = gba;
    todo!("gba_pump: port of gba.nim post_init's pump closure")
}
