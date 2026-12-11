/*
 * Plays ROMs through the iOS C API (ios/include/dingbat.h) on the Mac, the
 * way the app calls it, for recording the profile ios/build-core.sh's PGO=
 * takes (ios/pgo/record.sh builds and runs it). Also times the frames.
 *
 *   drive [-f frames] <rom>...     each ROM a writable copy (its battery
 *                                  file goes beside it)
 *
 * The app's defaults: rewind on, a DS game's 3D to the GPU with the CPU's
 * skipped. Per ROM: the frames, a save state and back, thirty steps of
 * hold-to-rewind, the scrubber's strip and a commit.
 */
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <time.h>
#include "dingbat.h"

/* Menus confirmed, walking: the pattern rust/crates/dingbat-ios's ios_host plays. */
static unsigned buttons(int frame) {
  static const unsigned phase[8] = {1u << 7, 1u << 4, 1u << 3, (1u << 1) | (1u << 4),
                                    1u << 2, 1u << 4, 1u << 0, 1u << 5};
  return frame % 45 > 30 ? 0 : phase[(frame / 45) % 8];
}

static void set_buttons(unsigned m) {
  for (int i = 0; i < 10; i++) dingbat_set_input(i, (m >> i) & 1);
}

static float scratch[2 * 2048];

static double play(int from, int n) {
  struct timespec a, b;
  clock_gettime(CLOCK_MONOTONIC, &a);
  for (int f = from; f < from + n; f++) {
    set_buttons(buttons(f));
    dingbat_run_frame();
    /* the render thread's part */
    while (dingbat_audio_read(scratch, 2048) > 0) {}
  }
  clock_gettime(CLOCK_MONOTONIC, &b);
  return (b.tv_sec - a.tv_sec) + (b.tv_nsec - a.tv_nsec) / 1e9;
}

static int ends_with(const char *s, const char *ext) {
  size_t n = strlen(s), k = strlen(ext);
  return n >= k && strcasecmp(s + n - k, ext) == 0;
}

int main(int argc, char **argv) {
  int frames = 0;
  dingbat_init();
  dingbat_set_rewind(1, 0);
  for (int i = 1; i < argc; i++) {
    if (strcmp(argv[i], "-f") == 0 && i + 1 < argc) {
      frames = atoi(argv[++i]);
      continue;
    }
    const char *rom = argv[i];
    int ds = ends_with(rom, ".nds");
    dingbat_nds_set_gpu(1);
    dingbat_nds_set_gpu_skip(1);
    dingbat_nds_set_gpu_handback(1);
    int r = dingbat_load_rom(rom, NULL);
    if (r != 0) {
      fprintf(stderr, "%s: load gave %d\n", rom, r);
      return 1;
    }
    int n = frames > 0 ? frames : ds ? 900 : 2400;
    double s = play(0, n);
    int size = dingbat_state_size();
    void *image = size > 0 ? malloc(size) : NULL;
    if (image) memcpy(image, dingbat_state_data(), size);
    set_buttons(0);
    play(n, 30);
    if (image) dingbat_load_state(image, size, 1);
    play(n, 30);
    free(image);
    for (int k = 0; k < 30; k++) dingbat_rewind_pop();
    play(n + 30, 40);
    int samples = dingbat_rewind_scrub_generate(48);
    if (samples > 0) {
      dingbat_rewind_scrub_state_size(samples / 2);
      dingbat_rewind_commit(samples / 2);
    }
    dingbat_rewind_scrub_release();
    play(n + 70, 40);
    dingbat_unload(1);
    printf("%s: %d frames in %.2f s (%.3f ms a frame)\n", rom, n, s, s * 1e3 / n);
  }
  return 0;
}
