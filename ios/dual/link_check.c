/* One online link session across the two cores of the dual library
 * (ios/dual/link_check.sh): "phone A" (host, player 0) wholly on one core,
 * "phone B" (guest, player 1) wholly on the other, in one process, driven
 * the way the app drives dingbat_rollback_* (GameSession.linkedFrames,
 * NetLink.swift): a solo run and its state (the HELLO's), init on both ROMs,
 * both states loaded, a tick per frame with this phone's buttons, the frame
 * and buttons fed to the other phone after a delay, the sync fingerprints
 * polled after every tick and feed and compared, a re-sync through
 * dingbat_rollback_dump_packed, and the way out (exit_to_single).
 *
 * Each phone writes the trace of its role (trace.txt in its directory):
 * every call it made, with its inputs and what came back (frames, heads,
 * fingerprints, state dumps' hashes, pictures' hashes, cable transfers).
 * Nothing in it names a core or a path, so the trace of a role is the same
 * whichever core plays it, or a core deviates. `replay` plays one role from
 * a recorded trace on one core (the other phone's inputs, states and re-sync
 * payload read from what the recording left) and compares the trace it
 * writes with the recorded one line by line: the same-core controls.
 *
 *   link_check live <coreA> <coreB> <dirA> <dirB> <frames> <latency>
 *   link_check replay <core> <player> <dir> <friend dir> <recorded trace>
 *   link_check link2p <core> <rom0> <rom1> <frames>
 *
 * Env: LINK_SOLO_FRAMES (live: the solo run's frames, default 300).
 *
 * core: nim | rust. latency: 0, 2, 5 (frames) or jitter (0-8 frames a
 * message, reordering, a spike of 14-20 now and then; fixed seed). A
 * phone's directory holds game.<ext> (its own game) and remote.<ext> (the
 * friend's); battery saves land beside them. */
#include "dingbat.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/time.h>
#include <time.h>
#include <dirent.h>

/* Wall clock pinned (host_check.c): carts' clocks and solo runs read it. */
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

#define EPOCH 1700000000.0 /* the host's session epoch, the same on both */
#define MAX_AHEAD 12       /* dingbat_rollback_init's window (rollback.nim) */
#define FEED_SLACK 600
#define SOLO_FRAMES 300    /* the solo run before the session (its state is the HELLO's) */
#define BARRIER 1000       /* frames between quiet points (dumps compared, re-sync) */
#define RESYNC_AT 2        /* the quiet point that re-syncs */
#define VIEW_EVERY 60
#define SINGLE_FRAMES 300

static uint64_t fnv(uint64_t h, const void *p, size_t n) {
  const unsigned char *b = p;
  for (size_t i = 0; i < n; i++) h = (h ^ b[i]) * 1099511628211ULL;
  return h;
}
#define FNV0 14695981039346656037ULL

static void die(const char *m) { fprintf(stderr, "link_check: %s\n", m); exit(2); }

/* The buttons a player presses at a frame (bit i = input id i): A in short
 * bursts, Start now and then, a direction held for half a second at a time,
 * B rarely. Never Select (no soft reset). Fixed seed: a hash of the frame. */
static uint32_t mix(uint32_t h) {
  h ^= h >> 16; h *= 0x7feb352dU; h ^= h >> 15; h *= 0x846ca68bU; h ^= h >> 16;
  return h;
}
static int script_bits(int player, long f) {
  int bits = 0;
  uint32_t seg = mix((uint32_t)(f / 30) * 2654435761U + (uint32_t)player * 40503U + 17);
  if (f % 97 < 3) bits |= 1 << 7;                    /* Start */
  if ((f + 5 * player) % 13 < 4) bits |= 1 << 4;     /* A */
  if ((seg & 7) < 4) bits |= 1 << (seg & 7);         /* one direction */
  if (((seg >> 3) & 15) == 0 && f % 30 < 5) bits |= 1 << 5; /* B */
  return bits;
}

/* ------------------------------------------------------------------ */
/* A phone. Every call into the library goes through a phone_* function, and
 * each begins with ON(p), which points the library at that phone's core. */

typedef struct {
  int head, conf, n;
  uint16_t *rin, *used;
  unsigned char *known;
  long rollbacks, stalls;
} Shadow; /* rollback.nim's prediction bookkeeping, to count rollbacks */

typedef struct {
  const char *name;
  int rust, player;
  char dir[1024], friend_dir[1024];
  char own[1100], remote[1100];
  FILE *trace;
  long base;          /* frames before the current session (re-syncs restart at 0) */
  int head, conf;     /* the core's, after the last call */
  uint64_t fbrun;     /* every ticked frame's picture */
  /* fingerprints, by session frame + base */
  long *fp_frame; uint64_t *fp_hash; int fp_n, fp_cap;
  unsigned char *dump[2]; int dump_len[2];
  Shadow sh;
  long model_errors;
  long ticks, stalled_ticks, feeds;
  long xfer_before; /* cable transfers of the sessions before a re-sync */
} Phone;

#define ON(p) (dingbat_core_rust = (unsigned char)(p)->rust)

static void drain_audio(void) {
  static float pcm[4096 * 2];
  while (dingbat_audio_read(pcm, 4096) > 0) {}
}

static uint64_t fb_hash(void) {
  const uint16_t *fb = dingbat_game_fb();
  if (!fb) return 0;
  return fnv(FNV0, fb, (size_t)dingbat_fb_width() * dingbat_fb_height() * 2);
}

static void write_bmp(const char *path) {
  const uint16_t *fb = dingbat_game_fb();
  int w = dingbat_fb_width(), h = dingbat_fb_height();
  if (!fb || w <= 0 || h <= 0) return;
  FILE *f = fopen(path, "wb");
  if (!f) return;
  int row = (w * 3 + 3) & ~3, size = 54 + row * h;
  unsigned char hd[54] = {'B', 'M'};
  #define LE32(o, v) do { hd[o] = (v) & 255; hd[o+1] = ((v) >> 8) & 255; hd[o+2] = ((v) >> 16) & 255; hd[o+3] = ((v) >> 24) & 255; } while (0)
  LE32(2, size); LE32(10, 54); LE32(14, 40); LE32(18, w); LE32(22, h);
  hd[26] = 1; hd[28] = 24; LE32(34, row * h);
  fwrite(hd, 1, 54, f);
  unsigned char *line = calloc(1, (size_t)row);
  for (int y = h - 1; y >= 0; y--) {
    for (int x = 0; x < w; x++) {
      uint16_t c = fb[y * w + x];
      int r = c & 31, g = (c >> 5) & 31, b = (c >> 10) & 31;
      line[x * 3] = (unsigned char)(b << 3 | b >> 2);
      line[x * 3 + 1] = (unsigned char)(g << 3 | g >> 2);
      line[x * 3 + 2] = (unsigned char)(r << 3 | r >> 2);
    }
    fwrite(line, 1, (size_t)row, f);
  }
  free(line);
  fclose(f);
}

static unsigned char *read_file(const char *path, int *len) {
  FILE *f = fopen(path, "rb");
  if (!f) { *len = -1; return NULL; }
  fseek(f, 0, SEEK_END);
  long n = ftell(f);
  fseek(f, 0, SEEK_SET);
  unsigned char *b = malloc(n > 0 ? (size_t)n : 1);
  *len = (int)fread(b, 1, (size_t)n, f);
  fclose(f);
  return b;
}
static void write_file(const char *path, const void *d, int n) {
  FILE *f = fopen(path, "wb");
  if (!f) { perror(path); exit(2); }
  fwrite(d, 1, (size_t)n, f);
  fclose(f);
}

/* the file in dir named game.* or remote.* */
static void find_rom(const char *dir, const char *stem, char *out, size_t cap) {
  DIR *d = opendir(dir);
  if (!d) { perror(dir); exit(2); }
  struct dirent *e;
  size_t sl = strlen(stem);
  out[0] = 0;
  while ((e = readdir(d))) {
    const char *dot = strrchr(e->d_name, '.');
    if (strncmp(e->d_name, stem, sl) == 0 && e->d_name[sl] == '.' && dot && strcmp(dot, ".sav") != 0 &&
        strcmp(dot, ".state") != 0 && strcmp(dot, ".bin") != 0 && strcmp(dot, ".txt") != 0 &&
        strcmp(dot, ".bmp") != 0)
      snprintf(out, cap, "%s/%s", dir, e->d_name);
  }
  closedir(d);
  if (!out[0]) { fprintf(stderr, "no %s.* in %s\n", stem, dir); exit(2); }
}

/* --- the prediction model --- */
static void sh_reset(Shadow *s) {
  s->head = 0; s->conf = -1;
  if (s->n) { memset(s->known, 0, (size_t)s->n); memset(s->rin, 0, (size_t)s->n * 2); memset(s->used, 0, (size_t)s->n * 2); }
}
static void sh_grow(Shadow *s, int f) {
  if (f < s->n) return;
  int n = (f + 1) * 2;
  s->rin = realloc(s->rin, (size_t)n * 2); s->used = realloc(s->used, (size_t)n * 2);
  s->known = realloc(s->known, (size_t)n);
  memset(s->rin + s->n, 0, (size_t)(n - s->n) * 2); memset(s->used + s->n, 0, (size_t)(n - s->n) * 2);
  memset(s->known + s->n, 0, (size_t)(n - s->n));
  s->n = n;
}
static uint16_t sh_pred(Shadow *s, int f) {
  return s->known[f] ? s->rin[f] : s->conf >= 0 ? s->rin[s->conf] : 0;
}
static void sh_reconcile(Shadow *s) {
  int g = s->conf;
  while (g + 1 < s->head && g + 1 < s->n && s->known[g + 1]) g++;
  if (g <= s->conf) return;
  int mis = 0;
  for (int k = s->conf + 1; k <= g; k++) if (s->used[k] != s->rin[k]) { mis = 1; break; }
  int base = s->conf;
  s->conf = g;
  if (mis) {
    s->rollbacks++;
    for (int k = base + 1; k < s->head; k++) s->used[k] = sh_pred(s, k);
  }
}
static int sh_tick(Shadow *s) {
  if (s->head - s->conf > MAX_AHEAD) { s->stalls++; return -1; }
  sh_grow(s, s->head);
  s->used[s->head] = sh_pred(s, s->head);
  s->head++;
  sh_reconcile(s);
  return s->head - 1;
}
static void sh_feed(Shadow *s, int f, int bits) {
  if (f < 0 || f > s->head + MAX_AHEAD + FEED_SLACK) return;
  sh_grow(s, f);
  if (s->known[f]) return;
  s->rin[f] = (uint16_t)bits;
  s->known[f] = 1;
  sh_reconcile(s);
}

static void model_check(Phone *p, const char *what) {
  if (p->head != p->sh.head || p->conf != p->sh.conf) {
    if (p->model_errors++ < 5)
      fprintf(stderr, "%s: %s: core head/confirmed %d/%d, rollback.nim's rules give %d/%d\n", p->name, what,
              p->head, p->conf, p->sh.head, p->sh.conf);
  }
}

static void read_hc(Phone *p) {
  p->head = dingbat_rollback_head();
  p->conf = dingbat_rollback_confirmed();
}

/* after every tick and feed, as NetLink.syncPoll: every final fingerprint */
static void poll(Phone *p) {
  uint32_t o[3];
  while (dingbat_rollback_sync_poll(o) == 1) {
    fprintf(p->trace, " P%u:%08x%08x", o[0], o[1], o[2]);
    if (p->fp_n == p->fp_cap) {
      p->fp_cap = p->fp_cap ? p->fp_cap * 2 : 64;
      p->fp_frame = realloc(p->fp_frame, sizeof(long) * (size_t)p->fp_cap);
      p->fp_hash = realloc(p->fp_hash, sizeof(uint64_t) * (size_t)p->fp_cap);
    }
    p->fp_frame[p->fp_n] = p->base + (long)o[0];
    p->fp_hash[p->fp_n++] = (uint64_t)o[1] << 32 | o[2];
  }
}

static void phone_setup(Phone *p, const char *name, int rust, int player, const char *dir, const char *friend_dir) {
  memset(p, 0, sizeof *p);
  p->name = name; p->rust = rust; p->player = player;
  snprintf(p->dir, sizeof p->dir, "%s", dir);
  snprintf(p->friend_dir, sizeof p->friend_dir, "%s", friend_dir);
  find_rom(dir, "game", p->own, sizeof p->own);
  find_rom(dir, "remote", p->remote, sizeof p->remote);
  char t[1100];
  snprintf(t, sizeof t, "%s/trace.txt", dir);
  p->trace = fopen(t, "w");
  if (!p->trace) { perror(t); exit(2); }
  p->head = 0; p->conf = -1;
  sh_reset(&p->sh);
  ON(p);
  dingbat_init();
}

static void phone_ident(Phone *p) {
  ON(p);
  uint32_t id[2] = {0, 0}, bios[2] = {0, 0};
  dingbat_core_id(id);
  dingbat_rollback_bios_identity(bios);
  fprintf(p->trace, "I core_id=%08x%08x bios=%u:%08x\n", id[0], id[1], bios[0], bios[1]);
}

/* The solo game before the session: its state is what the HELLO sends. */
static void phone_solo(Phone *p, int frames) {
  ON(p);
  int rc = dingbat_load_rom(p->own, NULL);
  uint64_t all = FNV0;
  for (int f = 0; f < frames && rc == 0; f++) {
    int b = script_bits(p->player, f);
    for (int i = 0; i < 10; i++) dingbat_set_input(i, (b >> i) & 1);
    dingbat_run_frame();
    drain_audio();
    all = fnv(all, dingbat_game_fb(), (size_t)dingbat_fb_width() * dingbat_fb_height() * 2);
  }
  for (int i = 0; i < 10; i++) dingbat_set_input(i, 0);
  int n = rc == 0 ? dingbat_state_size() : 0;
  char path[1200];
  snprintf(path, sizeof path, "%s/own.state", p->dir);
  if (n > 0) write_file(path, dingbat_state_data(), n);
  fprintf(p->trace, "solo %d load=%d frames=%016llx state=%s\n", frames, rc, (unsigned long long)all, n > 0 ? "yes" : "no");
}

static void phone_init(Phone *p) {
  ON(p);
  const char *r0 = p->player == 0 ? p->own : p->remote;
  const char *r1 = p->player == 0 ? p->remote : p->own;
  dingbat_rollback_set_bios_hle(0);
  int ok = dingbat_rollback_init(r0, r1, p->player, EPOCH);
  read_hc(p);
  sh_reset(&p->sh);
  fprintf(p->trace, "N init=%d active=%d head=%d conf=%d fb=%016llx\n", ok, dingbat_rollback_active(), p->head,
          p->conf, (unsigned long long)fb_hash());
}

static void dump_line(Phone *p) {
  for (int q = 0; q < 2; q++) {
    int n = dingbat_rollback_dump_size(q);
    const void *d = dingbat_rollback_dump_data();
    free(p->dump[q]);
    p->dump[q] = malloc(n > 0 ? (size_t)n : 1);
    if (n > 0 && d) memcpy(p->dump[q], d, (size_t)n);
    p->dump_len[q] = n;
    fprintf(p->trace, " p%d=%d:%016llx", q, n, (unsigned long long)fnv(FNV0, p->dump[q], n > 0 ? (size_t)n : 0));
  }
}

/* The HELLO's states: the host's into core 0, the guest's into core 1, each
 * phone's own from its solo run, the friend's from the friend's (written by
 * the other core in a crossed session). */
static void phone_load(Phone *p, int q) {
  ON(p);
  char path[1200];
  snprintf(path, sizeof path, "%s/own.state", q == p->player ? p->dir : p->friend_dir);
  int n;
  unsigned char *d = read_file(path, &n);
  int ok = d && n > 0 ? dingbat_rollback_load_state(q, d, n) : -1;
  free(d);
  fprintf(p->trace, "L %d ok=%d fb=%016llx", q, ok, (unsigned long long)fb_hash());
  dump_line(p);
  fputc('\n', p->trace);
}

static int phone_tick(Phone *p, int bits) {
  ON(p);
  int f = dingbat_rollback_tick(bits);
  drain_audio();
  read_hc(p);
  int want = sh_tick(&p->sh);
  if (want != f && p->model_errors++ < 5)
    fprintf(stderr, "%s: tick returned %d, rollback.nim's rules give %d\n", p->name, f, want);
  model_check(p, "tick");
  p->ticks++;
  if (f < 0) p->stalled_ticks++;
  else p->fbrun = fnv(p->fbrun, dingbat_game_fb(), (size_t)dingbat_fb_width() * dingbat_fb_height() * 2);
  fprintf(p->trace, "T %d -> %d h=%d c=%d", bits, f, p->head, p->conf);
  poll(p);
  fputc('\n', p->trace);
  return f;
}

static void phone_feed(Phone *p, int frame, int bits) {
  ON(p);
  dingbat_rollback_feed(frame, bits);
  read_hc(p);
  sh_feed(&p->sh, frame, bits);
  model_check(p, "feed");
  p->feeds++;
  fprintf(p->trace, "F %d %d h=%d c=%d", frame, bits, p->head, p->conf);
  poll(p);
  fputc('\n', p->trace);
}

static void phone_view(Phone *p) {
  ON(p);
  fprintf(p->trace, "V %ld fbrun=%016llx fb=%016llx transfers=%d fault=%d\n", p->base + p->head,
          (unsigned long long)p->fbrun, (unsigned long long)fb_hash(), dingbat_rollback_transfers(), dingbat_fault());
}

/* a quiet point: every input in, both players' whole states */
static void phone_dump(Phone *p, int k) {
  ON(p);
  read_hc(p);
  fprintf(p->trace, "D %d h=%d c=%d", k, p->head, p->conf);
  dump_line(p);
  fputc('\n', p->trace);
}

/* the re-sync: this phone's own game packed (NetLink.resyncStep) */
static void phone_pack(Phone *p, int k) {
  ON(p);
  int raw = dingbat_rollback_dump_size(p->player);
  uint64_t rh = fnv(FNV0, dingbat_rollback_dump_data(), raw > 0 ? (size_t)raw : 0);
  int n = dingbat_rollback_dump_packed(p->player);
  const void *d = dingbat_rollback_dump_data();
  char path[1200];
  snprintf(path, sizeof path, "%s/packed_%d.bin", p->dir, k);
  if (n > 0 && d) write_file(path, d, n);
  /* the packed bytes are each core's own deflate: not in the trace */
  printf("  %s (%s) packed its game at quiet point %d: %d raw -> %d bytes, %016llx\n", p->name,
         p->rust ? "rust" : "nim", k, raw, n, (unsigned long long)fnv(FNV0, d, n > 0 ? (size_t)n : 0));
  fprintf(p->trace, "K %d raw=%d:%016llx packed=%s\n", k, raw, (unsigned long long)rh, n > 0 ? "yes" : "no");
}

/* NetLink.resyncApply: the session again from the two packed games, own first */
static void phone_resync(Phone *p, int k) {
  ON(p);
  long total = p->base + p->head;
  const char *r0 = p->player == 0 ? p->own : p->remote;
  const char *r1 = p->player == 0 ? p->remote : p->own;
  p->xfer_before += dingbat_rollback_transfers();
  dingbat_rollback_set_bios_hle(0);
  int ok = dingbat_rollback_init(r0, r1, p->player, EPOCH);
  char path[1200];
  int n, ok_own = -1, ok_friend = -1;
  snprintf(path, sizeof path, "%s/packed_%d.bin", p->dir, k);
  unsigned char *d = read_file(path, &n);
  if (d && n > 0) ok_own = dingbat_rollback_load_state(p->player, d, n);
  free(d);
  snprintf(path, sizeof path, "%s/packed_%d.bin", p->friend_dir, k);
  d = read_file(path, &n);
  if (d && n > 0) ok_friend = dingbat_rollback_load_state(1 - p->player, d, n);
  free(d);
  p->base = total;
  read_hc(p);
  sh_reset(&p->sh);
  fprintf(p->trace, "R %d init=%d own=%d friend=%d h=%d c=%d fb=%016llx", k, ok, ok_own, ok_friend, p->head, p->conf,
          (unsigned long long)fb_hash());
  dump_line(p);
  fputc('\n', p->trace);
}

static void phone_final(Phone *p) {
  ON(p);
  read_hc(p);
  char path[1200];
  snprintf(path, sizeof path, "%s/session.bmp", p->dir);
  write_bmp(path);
  fprintf(p->trace, "E total=%ld h=%d c=%d transfers=%d fault=%d fb=%016llx fbrun=%016llx\n", p->base + p->head,
          p->head, p->conf, dingbat_rollback_transfers(), dingbat_fault(), (unsigned long long)fb_hash(),
          (unsigned long long)p->fbrun);
}

/* the cable unplugged, this phone's game played on alone */
static void phone_single(Phone *p, int frames) {
  ON(p);
  long total = p->base + p->head;
  int ok = dingbat_rollback_exit_to_single();
  int act = dingbat_rollback_active(), loaded = dingbat_loaded();
  uint64_t all = FNV0;
  for (int f = 0; f < frames; f++) {
    int b = script_bits(p->player, total + f);
    for (int i = 0; i < 10; i++) dingbat_set_input(i, (b >> i) & 1);
    dingbat_run_frame();
    drain_audio();
    all = fnv(all, dingbat_game_fb(), (size_t)dingbat_fb_width() * dingbat_fb_height() * 2);
  }
  char path[1200];
  snprintf(path, sizeof path, "%s/single.bmp", p->dir);
  write_bmp(path);
  fprintf(p->trace, "Q %d exit=%d active=%d loaded=%d frames=%016llx fault=%d\n", frames, ok, act, loaded,
          (unsigned long long)all, dingbat_fault());
  dingbat_unload(1);
}

/* ------------------------------------------------------------------ */
/* The network between the phones. */

typedef struct { int dest, frame, bits; long at; } Msg;
static Msg *q; static int qn, qcap;
static uint64_t rng = 0x9E3779B97F4A7C15ULL;
static uint32_t rnd(void) {
  rng ^= rng << 13; rng ^= rng >> 7; rng ^= rng << 17;
  return (uint32_t)(rng >> 16);
}
static int latency_fixed = 0, jitter = 0;
static long send_delay(void) {
  if (!jitter) return latency_fixed;
  if (rnd() % 60 == 0) return 14 + rnd() % 7; /* a spike: the window stalls */
  return rnd() % 9;
}
static void send_msg(int dest, int frame, int bits, long now) {
  if (qn == qcap) { qcap = qcap ? qcap * 2 : 256; q = realloc(q, sizeof(Msg) * (size_t)qcap); }
  q[qn++] = (Msg){dest, frame, bits, now + send_delay()};
}

static int fp_compare(Phone *a, Phone *b, long *checked) {
  int bad = 0;
  for (int i = 0; i < a->fp_n; i++)
    for (int j = 0; j < b->fp_n; j++)
      if (a->fp_frame[i] == b->fp_frame[j]) {
        (*checked)++;
        if (a->fp_hash[i] != b->fp_hash[j]) {
          if (bad++ < 3)
            printf("  FINGERPRINT DIFFERS at frame %ld: A %016llx, B %016llx\n", a->fp_frame[i],
                   (unsigned long long)a->fp_hash[i], (unsigned long long)b->fp_hash[j]);
        }
      }
  return bad;
}

static int dumps_compare(Phone *a, Phone *b, int k) {
  int bad = 0;
  for (int qq = 0; qq < 2; qq++) {
    int na = a->dump_len[qq], nb = b->dump_len[qq];
    if (na == nb && na > 0 && memcmp(a->dump[qq], b->dump[qq], (size_t)na) == 0) continue;
    int off = -1;
    for (int i = 0; i < na && i < nb; i++) if (a->dump[qq][i] != b->dump[qq][i]) { off = i; break; }
    printf("  DUMP DIFFERS at quiet point %d, player %d: A %d bytes, B %d, first difference at byte %d\n", k, qq, na,
           nb, off);
    char path[1200];
    snprintf(path, sizeof path, "%s/dump%d_p%d.bin", a->dir, k, qq);
    write_file(path, a->dump[qq], na);
    snprintf(path, sizeof path, "%s/dump%d_p%d.bin", b->dir, k, qq);
    write_file(path, b->dump[qq], nb);
    bad++;
  }
  return bad;
}

static int live(int ra, int rb, const char *dirA, const char *dirB, long frames, const char *lat) {
  if (ra == rb) die("one process holds one session per core: the two phones need different cores");
  if (strcmp(lat, "jitter") == 0) jitter = 1; else latency_fixed = atoi(lat);
  static Phone A, B;
  phone_setup(&A, "A", ra, 0, dirA, dirB);
  phone_setup(&B, "B", rb, 1, dirB, dirA);
  Phone *ph[2] = {&A, &B};
  for (int i = 0; i < 2; i++) phone_ident(ph[i]);
  /* LINK_SOLO_FRAMES=0 for a link test ROM: its solo run would find no
   * partner and give up before the cable is plugged in */
  const char *sf = getenv("LINK_SOLO_FRAMES");
  int solo = sf ? atoi(sf) : SOLO_FRAMES;
  for (int i = 0; i < 2; i++) phone_solo(ph[i], solo);
  for (int i = 0; i < 2; i++) phone_init(ph[i]);
  for (int i = 0; i < 2; i++) { phone_load(ph[i], 0); phone_load(ph[i], 1); }
  int bad = 0, quiet = 0;
  long step = 0, checked = 0;
  for (;;) {
    long stop = (long)(quiet + 1) * BARRIER;
    if (stop > frames) stop = frames;
    int ran[2] = {0, 0};
    for (int i = 0; i < 2; i++) {
      Phone *p = ph[i];
      if (p->base + p->head >= stop) continue;
      int bits = script_bits(p->player, p->base + p->head);
      int f = phone_tick(p, bits);
      if (f >= 0) { send_msg(1 - i, f, bits, step); ran[i] = 1; }
    }
    int w = 0;
    for (int m = 0; m < qn; m++) {
      if (q[m].at <= step) phone_feed(ph[q[m].dest], q[m].frame, q[m].bits);
      else q[w++] = q[m];
    }
    qn = w;
    for (int i = 0; i < 2; i++)
      if (ran[i] && (ph[i]->base + ph[i]->head) % VIEW_EVERY == 0) phone_view(ph[i]);
    step++;
    int done = qn == 0;
    for (int i = 0; i < 2; i++) done = done && ph[i]->base + ph[i]->head == stop && ph[i]->conf == ph[i]->head - 1;
    if (!done) {
      if (step > frames * 20) { printf("  STUCK at step %ld\n", step); bad++; break; }
      continue;
    }
    quiet++;
    for (int i = 0; i < 2; i++) phone_dump(ph[i], quiet);
    bad += dumps_compare(&A, &B, quiet);
    if (stop >= frames) break;
    if (quiet == RESYNC_AT) {
      for (int i = 0; i < 2; i++) phone_pack(ph[i], quiet);
      for (int i = 0; i < 2; i++) phone_resync(ph[i], quiet);
      bad += dumps_compare(&A, &B, quiet * 100); /* both games as both phones loaded them */
    }
  }
  for (int i = 0; i < 2; i++) phone_final(ph[i]);
  int fpbad = fp_compare(&A, &B, &checked);
  bad += fpbad;
  int ta, tb;
  ON(&A); ta = dingbat_rollback_transfers() + (int)A.xfer_before;
  ON(&B); tb = dingbat_rollback_transfers() + (int)B.xfer_before;
  /* (not compared between the phones: the GBA link's counter is not in its
   * rollback snapshot, gba/link.nim capture_state, so each replayed transfer
   * counts again and each phone's count follows its own rollbacks; the
   * traces hold it per role) */
  for (int i = 0; i < 2; i++) phone_single(ph[i], SINGLE_FRAMES);
  for (int i = 0; i < 2; i++) {
    Phone *p = ph[i];
    if (p->model_errors) { printf("  %s: %ld calls where head/confirmed left rollback.nim's rules\n", p->name, p->model_errors); bad++; }
    fclose(p->trace);
  }
  printf("  frames %ld, steps %ld, fingerprints compared %ld (%d differ), quiet points %d, transfers A %d B %d\n",
         A.base + A.head, step, checked, fpbad, quiet, ta, tb);
  printf("  A: %ld ticks (%ld stalled), %ld feeds, %ld rollbacks; B: %ld ticks (%ld stalled), %ld feeds, %ld rollbacks\n",
         A.ticks, A.stalled_ticks, A.feeds, A.sh.rollbacks, B.ticks, B.stalled_ticks, B.feeds, B.sh.rollbacks);
  return bad ? 1 : 0;
}

/* ------------------------------------------------------------------ */
/* One role from a recorded trace, on one core. */

static int replay(int rust, int player, const char *dir, const char *friend_dir, const char *recorded) {
  FILE *in = fopen(recorded, "r");
  if (!in) { perror(recorded); return 2; }
  static Phone P;
  phone_setup(&P, player ? "B" : "A", rust, player, dir, friend_dir);
  static char line[1 << 16];
  while (fgets(line, sizeof line, in)) {
    int a, b;
    switch (line[0]) {
      case 'I': phone_ident(&P); break;
      case 's': if (sscanf(line, "solo %d", &a) == 1) phone_solo(&P, a); break;
      case 'N': phone_init(&P); break;
      case 'L': if (sscanf(line, "L %d", &a) == 1) phone_load(&P, a); break;
      case 'T': if (sscanf(line, "T %d", &a) == 1) phone_tick(&P, a); break;
      case 'F': if (sscanf(line, "F %d %d", &a, &b) == 2) phone_feed(&P, a, b); break;
      case 'V': phone_view(&P); break;
      case 'D': if (sscanf(line, "D %d", &a) == 1) phone_dump(&P, a); break;
      case 'K': if (sscanf(line, "K %d", &a) == 1) phone_pack(&P, a); break;
      case 'R': if (sscanf(line, "R %d", &a) == 1) phone_resync(&P, a); break;
      case 'E': phone_final(&P); break;
      case 'Q': if (sscanf(line, "Q %d", &a) == 1) phone_single(&P, a); break;
      default: fprintf(stderr, "replay: unknown line: %s", line); return 2;
    }
  }
  fclose(in);
  fclose(P.trace);
  /* the trace this core wrote against the recorded one */
  char mine[1200];
  snprintf(mine, sizeof mine, "%s/trace.txt", dir);
  FILE *x = fopen(recorded, "r"), *y = fopen(mine, "r");
  static char l2[1 << 16];
  long n = 0;
  int bad = 0;
  for (;;) {
    char *s1 = fgets(line, sizeof line, x), *s2 = fgets(l2, sizeof l2, y);
    if (!s1 && !s2) break;
    n++;
    if (!s1 || !s2 || strcmp(line, l2) != 0) {
      printf("  REPLAY DIFFERS at line %ld\n    recorded: %s    replayed: %s", n, s1 ? line : "(end)\n", s2 ? l2 : "(end)\n");
      bad = 1;
      break;
    }
  }
  fclose(x); fclose(y);
  if (P.model_errors) bad = 1;
  if (!bad) printf("  replay of player %d's role on %s: %ld lines, identical\n", player, rust ? "rust" : "nim", n);
  return bad;
}

/* ------------------------------------------------------------------ */
/* Local 2P: both players on one core, the pictures every 30 frames. */

static int link2p(int rust, const char *rom0, const char *rom1, int frames) {
  dingbat_core_rust = (unsigned char)rust;
  dingbat_init();
  if (dingbat_link_init(rom0, rom1) != 1) { printf("link_init failed\n"); return 1; }
  uint64_t h[2] = {FNV0, FNV0};
  size_t px = (size_t)dingbat_fb_width() * dingbat_fb_height();
  for (int f = 0; f < frames; f++) {
    for (int pl = 0; pl < 2; pl++) {
      int b = script_bits(pl, f);
      for (int i = 0; i < 10; i++) dingbat_link_input(pl, i, (b >> i) & 1);
    }
    dingbat_link_tick();
    drain_audio();
    for (int pl = 0; pl < 2; pl++) h[pl] = fnv(h[pl], dingbat_link_fb(pl), px * 2);
    if (f % 30 == 29 || f == frames - 1)
      printf("frame %d: p1 %016llx p2 %016llx mono %d %d fault %d\n", f + 1, (unsigned long long)h[0],
             (unsigned long long)h[1], dingbat_link_mono(0), dingbat_link_mono(1), dingbat_fault());
  }
  dingbat_link_exit();
  return 0;
}

static int core_arg(const char *s) {
  if (strcmp(s, "nim") == 0) return 0;
  if (strcmp(s, "rust") == 0) return 1;
  die("core is nim or rust");
  return 0;
}

int main(int argc, char **argv) {
  setvbuf(stdout, NULL, _IOLBF, 0);
  if (argc == 8 && strcmp(argv[1], "live") == 0)
    return live(core_arg(argv[2]), core_arg(argv[3]), argv[4], argv[5], atol(argv[6]), argv[7]);
  if (argc == 7 && strcmp(argv[1], "replay") == 0)
    return replay(core_arg(argv[2]), atoi(argv[3]), argv[4], argv[5], argv[6]);
  if (argc == 6 && strcmp(argv[1], "link2p") == 0)
    return link2p(core_arg(argv[2]), argv[3], argv[4], atoi(argv[5]));
  fprintf(stderr,
          "usage: link_check live <nim|rust> <nim|rust> <dirA> <dirB> <frames> <0|2|5|jitter>\n"
          "       link_check replay <nim|rust> <player> <dir> <friend dir> <recorded trace>\n"
          "       link_check link2p <nim|rust> <rom0> <rom1> <frames>\n");
  return 2;
}
