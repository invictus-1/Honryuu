/* Honryuu's small wall around libtorrent.
 *
 * Everything the Rust side knows about libtorrent goes through these few C
 * functions. No C++ exception ever crosses this wall, and no event text
 * contains another person's address: events only carry our own listen
 * address, torrent ids, counts and error messages.
 */
#ifndef HONRYUU_WALL_H
#define HONRYUU_WALL_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

typedef struct hr_session hr_session;

/* kind: short ASCII word. text: one line, fields separated by spaces.
 * blob: optional binary data (resume data), else NULL. */
typedef void (*hr_event_fn)(void* ctx, const char* kind, const char* text,
                            const uint8_t* blob, size_t blob_len);

/* settings: lines of "name=value" using libtorrent's setting names.
 * Returns NULL on error and writes the reason to err. */
hr_session* hr_session_new(const char* settings, char* err, size_t errlen);
int hr_apply_settings(hr_session* s, const char* settings, char* err, size_t errlen);

/* How a torrent behaves. Neither of the first two: it waits in the queue and
 * starts when it's its turn. */
#define HR_PAUSED 1     /* stopped by the user */
#define HR_FORCED 2     /* runs at once, past the queue */
#define HR_IN_ORDER 4   /* first pieces first */
#define HR_LOOK 8       /* looks at what's on the disk, then stops before it fetches
                         * or shares anything. Only for hr_add_torrent, and not with
                         * HR_PAUSED: a stopped torrent doesn't look. "flags" starts it
                         * afterwards; while it still looks, "flags" doesn't undo this.
                         * Missing files of 0 bytes are made while looking. */

/* Adds a torrent from .torrent bytes, with optional resume data.
 * save_path is UTF-8. prio: one byte per file, 0 = don't download, or NULL.
 * names: one line per file that has another name on the disk (relative, with
 * backslashes), empty = its own. NULL or "" = all their own.
 * id_out receives the torrent id (hex, 64+1 bytes). Every event names the
 * torrent by this id until it's removed. */
int hr_add_torrent(hr_session* s, const uint8_t* torrent, size_t len,
                   const uint8_t* resume, size_t resume_len, const char* save_path,
                   unsigned flags, const uint8_t* prio, size_t prio_len,
                   const char* names, char* id_out, char* err, size_t errlen);

/* Refuses every home-network, loopback and other special address
 * (peers and trackers alike). test_exception: NULL, or for test runs only
 * one single IPv4 address that stays allowed. */
int hr_block_special_addresses(hr_session* s, const char* test_exception);
/* The same, and also a block list: n4 IPv4 ranges (8 bytes each: first and last
 * address, big-endian) and n6 IPv6 ranges (32 bytes each). Replaces the last one. */
int hr_block_addresses(hr_session* s, const char* test_exception,
                       const uint8_t* v4, size_t n4, const uint8_t* v6, size_t n6);

/* Adds a torrent from a magnet link. Only what it is, its name, trackers and
 * web seeds are taken from the link; addresses of people in it are ignored.
 * It only fetches what's in the torrent and writes nothing: no file is chosen,
 * so it counts as "finished" right after "metadata". */
int hr_add_magnet(hr_session* s, const char* uri, const char* save_path, unsigned flags,
                  char* id_out, char* err, size_t errlen);

/* Looks into a .torrent without adding it: one "info" event whose blob has
 * the lines "id", "name", "total size", "private 0|1", then per file
 * "size path". The error is "too big" if that list is over 30 MB. */
int hr_inspect(const uint8_t* torrent, size_t len, hr_event_fn fn, void* ctx,
               char* err, size_t errlen);

/* The details of one torrent. Events with the id as text and a blob of lines:
 * "files": "size done prio path"; "trackers": "state people name-of-server message";
 * "people": "ppm down up flags app" (never an address). what = which of them.
 * "files" is empty if the list is over 30 MB. */
int hr_details(hr_session* s, const char* id, const char* what, hr_event_fn fn, void* ctx);

/* Where these files are now: one "paths" event whose blob has a line per
 * number, relative to the folder, empty if there's no such file. The numbers
 * are those of "file_done" events ("id number", a file is complete). */
int hr_paths(hr_session* s, const char* id, const uint32_t* files, size_t count,
             hr_event_fn fn, void* ctx);

/* what: "flags" (arg = HR_ flags), "recheck", "top", "up", "down", "bottom",
 * "ask" (trackers and DHT again),
 * "name" (arrived files lose another app's ending for unfinished ones), "torrent" (the .torrent of a magnet link,
 * arrives as a "torrent_file" event). */
int hr_command(hr_session* s, const char* id, const char* what, unsigned arg);
int hr_set_priorities(hr_session* s, const char* id, const uint8_t* prio, size_t len);

/* Names are never looked up through Windows. fn is called with a token and
 * the name, must return at once, and the answer is given later from any thread
 * with hr_finish_lookup (count 0 = not found; addresses as a.b.c.d in memory
 * order, 4 bytes each). Without fn every lookup fails. */
typedef void (*hr_lookup_fn)(uint64_t token, const char* host);
void hr_set_lookup(hr_lookup_fn fn);
void hr_finish_lookup(uint64_t token, const uint8_t* ipv4, size_t count);

void hr_pause(hr_session* s);
void hr_resume(hr_session* s);
/* Tell all trackers and the DHT about us again. */
void hr_reannounce(hr_session* s);
/* Ask every torrent for fresh resume data (arrives as "resume" events). */
void hr_save_resume(hr_session* s, int only_if_needed);
/* Asks for news: "torrent" events for those that changed, and the DHT's size.
 * They arrive with hr_poll. */
void hr_report(hr_session* s);
/* Waits up to wait_ms for events and hands them to fn. Returns count. */
int hr_poll(hr_session* s, int wait_ms, hr_event_fn fn, void* ctx);
/* Removes a torrent (files stay). */
int hr_remove_torrent(hr_session* s, const char* id);
/* Whether libtorrent refuses this address: 1 yes, 0 no, -1 not an address. */
int hr_blocked(hr_session* s, const char* addr);
/* Test tool only: connect a torrent to a given peer. */
int hr_connect_peer(hr_session* s, const char* id, const char* ip, int port);
/* Stops the session. Blocks until libtorrent has shut down. */
void hr_session_free(hr_session* s);

/* Makes a .torrent (no trackers) for a file or folder. */
int hr_make_torrent(const char* path, int piece_size, uint8_t** out, size_t* out_len,
                    char* err, size_t errlen);
void hr_free_buf(uint8_t* p);

/* Makes a .torrent to share a file or folder (v1 and v2 together). trackers and
 * web_seeds: one address per line, or NULL. Each tracker line gets a tier of its
 * own. progress is called after every piece with how many are done and how many
 * there are; it returns 0 to go on, anything else stops it ("stopped"). */
typedef int (*hr_progress_fn)(void* ctx, uint32_t done, uint32_t total);
int hr_make_torrent_for(const char* path, const char* trackers, const char* web_seeds,
                        int is_private, hr_progress_fn progress, void* ctx,
                        uint8_t** out, size_t* out_len, char* err, size_t errlen);

#ifdef __cplusplus
}
#endif

#endif
