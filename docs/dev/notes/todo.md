# TODOs and known gaps

## Deliberate HLE BIOS gaps

A real BIOS avoids all of these. The full list is `docs/dev/hle-bios-shortcomings.md`.

- **MultiBoot (SWI 0x25)** returns failure — multiboot cable download is not emulated
  (link-cable play is).
- **MusicPlayer SWIs (0x20–0x24)** are stubs; no game in the library census calls them.
  The rest of the BIOS sound driver is modelled (`hle_sound.nim`).

## Cart peripherals

- Solar sensor (Boktai) is not wired; GPIO drives RTC, rumble, tilt and gyro.

## Decode fallbacks

Two `raise newException` arms remain in `arm/arm.nim` for decode cases correct decoding
never produces. They are cheap invariant asserts and stay.

## Open

- GBA save-type database for carts that misreport their type (Classic NES series).
- Debugger with breakpoints and stepping.
- Web audio dropouts under main-thread hitches (`docs/dev/web_audio_pacing.md`).
