/* The dual core library on the Mac (ios/dual/check.sh): one ROM through the
 * app's C API on the core argv[1] names, hashes on stdout. Both cores must
 * print the same lines.
 *
 *   host_check <nim|rust> <rom copy> <frames> [state-out] [state-in]
 *
 * state-out: the state after the last frame, written there. state-in: a
 * state loaded before the first frame (one the other core wrote). */
#include "dingbat.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>

/* The carts' clocks and the DS's read the wall clock, to a fraction of a
 * second: pinned, so two runs are the same run. The library is linked into
 * this program, so its calls come here. */
#define PINNED_NOW 1700000000
int gettimeofday(struct timeval *restrict tv, void *restrict tz) {
  (void)tz;
  if (tv) { tv->tv_sec = PINNED_NOW; tv->tv_usec = 0; }
  return 0;
}
int clock_gettime(clockid_t id, struct timespec *ts) {
  static int (*real)(clockid_t, struct timespec *);
  if (id == CLOCK_REALTIME) { ts->tv_sec = PINNED_NOW; ts->tv_nsec = 0; return 0; }
  if (!real) real = (int (*)(clockid_t, struct timespec *))dlsym(RTLD_NEXT, "clock_gettime");
  return real(id, ts);
}

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const unsigned char *b = p;
  for (size_t i = 0; i < n; i++) h = (h ^ b[i]) * 1099511628211ULL;
  return h;
}

/* A core that fails is stopped, not crashed: its own exit code (3). */
static int faulted(const char *when) {
  fprintf(stderr, "core fault (%s), frame %d: %s\n", when, dingbat_fault_frame(), dingbat_fault_message());
  return 3;
}

int main(int argc, char **argv) {
  if (argc < 4) {
    fprintf(stderr, "usage: host_check <nim|rust> <rom> <frames> [state-out] [state-in]\n");
    return 2;
  }
  dingbat_core_rust = strcmp(argv[1], "rust") == 0;
  int frames = atoi(argv[3]);
  dingbat_init();
  /* a function only the Rust core has: its stub on the Nim side */
  dingbat_nds_set_raster_threads(0);
  int rc = dingbat_load_rom(argv[2], NULL);
  if (dingbat_fault()) return faulted("load");
  if (rc != 0) { fprintf(stderr, "load failed: %d\n", rc); return 1; }
  if (argc > 5) {
    FILE *f = fopen(argv[5], "rb");
    if (!f) { perror(argv[5]); return 1; }
    static unsigned char buf[32 << 20];
    size_t n = fread(buf, 1, sizeof buf, f);
    fclose(f);
    int lr = dingbat_load_state(buf, (int)n, 0);
    if (lr != 1) { fprintf(stderr, "state load failed: %s\n", dingbat_state_error()); return 1; }
    printf("state-in: loaded\n");
  }
  uint64_t all = 14695981039346656037ULL, audio = all;
  long audio_frames = 0;
  static float pcm[4096 * 2];
  for (int f = 0; f < frames; f++) {
    /* Start every two seconds, A a second later */
    dingbat_set_input(7, f % 120 < 4);
    dingbat_set_input(4, f % 120 >= 60 && f % 120 < 64);
    dingbat_run_frame();
    if (dingbat_fault()) return faulted("play");
    size_t px = (size_t)dingbat_fb_width() * dingbat_fb_height();
    all = fnv(all, dingbat_framebuffer(), px * 2);
    /* drained as the render thread does, so the ring never fills */
    for (int got; (got = dingbat_audio_read(pcm, 4096)) > 0;) {
      audio = fnv(audio, pcm, (size_t)got * 2 * sizeof(float));
      audio_frames += got;
    }
    if (f % 100 == 99 || f == frames - 1) printf("frame %d: screens %016llx\n", f + 1, (unsigned long long)all);
  }
  int sn = dingbat_state_size();
  if (dingbat_fault()) return faulted("state");
  const void *sd = dingbat_state_data();
  printf("state: %d bytes %016llx\n", sn, (unsigned long long)fnv(14695981039346656037ULL, sd, sn > 0 ? (size_t)sn : 0));
  printf("audio: %ld frames\n", audio_frames);
  /* (the samples are not compared: they differ in their last bits,
   * PORT_NOTES.md "Floats") */
  fprintf(stderr, "%s: %dx%d, raster threads %d, state %d bytes, audio %016llx\n", argv[1], dingbat_fb_width(),
          dingbat_fb_height(), dingbat_nds_raster_threads(), sn, (unsigned long long)audio);
  if (argc > 4 && sn > 0) {
    FILE *f = fopen(argv[4], "wb");
    if (!f) { perror(argv[4]); return 1; }
    fwrite(sd, 1, (size_t)sn, f);
    fclose(f);
  }
  dingbat_unload(0);
  return 0;
}
