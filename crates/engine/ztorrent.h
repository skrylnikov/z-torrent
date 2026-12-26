#ifndef ZTORRENT_H
#define ZTORRENT_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

/* Managed sessions. JSON strings are UTF-8 byte spans, without a trailing NUL.
 * See native/SESSION.md for commands. Free each output, including errors. */
typedef struct zt_session zt_session;
typedef struct zt_buffer {
    uint8_t *data;
    size_t len;
} zt_buffer;
extern int32_t zt_session_open(const uint8_t *config, size_t config_len, zt_session **session,
                               zt_buffer *out);
/* Optional piece store. The table is copied at open. Context and callbacks must
 * remain live through close, be thread-safe and never reenter this session.
 * Pointers are valid only during the call. hash is the 20-byte primary swarm ID.
 * Return 0 for a full read/write, 1 for a missing read, or -1 on failure. */
typedef struct zt_piece_store {
    void *context;
    int32_t (*read)(void *context, const uint8_t *hash, size_t piece, size_t offset,
                    uint8_t *dst, size_t len);
    int32_t (*write)(void *context, const uint8_t *hash, size_t piece,
                     const uint8_t *src, size_t len);
} zt_piece_store;
extern int32_t zt_session_open_with_store(const uint8_t *config, size_t config_len,
                                         const zt_piece_store *store, zt_session **session,
                                         zt_buffer *out);
extern int32_t zt_session_call(const zt_session *session, const uint8_t *command, size_t command_len,
                               const uint8_t *payload, size_t payload_len, uint32_t timeout_ms,
                               zt_buffer *out);
/* Native engine only. A single nonblocking wakeup for events and traffic.
 * Read events/list separately. Never reenter the session from wake.
 * Passing NULL unregisters and waits for any running callback to return. */
extern int32_t zt_session_subscribe(const zt_session *session, void (*wake)(uintptr_t),
                                    uintptr_t context);
extern void zt_buffer_free(zt_buffer *buffer);
/* Cancel is permanent and may run concurrently. Close only after all calls have returned. */
extern void zt_session_cancel(const zt_session *session);
extern void zt_session_close(zt_session *session);

extern void zt_close(uint64_t handle);
extern int32_t zt_download(uint64_t h, const uint8_t *src_ptr, size_t src_len,
                           const uint8_t *id_ptr, size_t id_len, uint8_t *data_ptr,
                           size_t data_len);
extern uint64_t zt_inspect(const uint8_t *src_ptr, size_t src_len, uint8_t *hash_ptr,
                           size_t hash_len);
extern uint64_t zt_rtc_create(int32_t initiator);
extern int32_t zt_rtc_local(uint64_t handle, uint8_t *sdp_ptr, size_t sdp_len);
extern int32_t zt_rtc_remote(uint64_t handle, const uint8_t *sdp_ptr, size_t sdp_len,
                             int32_t offer);
extern int32_t zt_seed(uint64_t h, const uint8_t *src_ptr, size_t src_len, const uint8_t *id_ptr,
                       size_t id_len, const uint8_t *data_ptr, size_t data_len);

/* Rust extension. Snapshot and verify a regular file in torrent order.
 * The path has no trailing NUL. max_bytes limits the payload. On failure *out is NULL. */
typedef struct zt_prepared_seed zt_prepared_seed;
extern int32_t zt_seed_open(const uint8_t *src, size_t src_len, const uint8_t *path,
                            size_t path_len, size_t max_bytes, zt_prepared_seed **out);
/* May run concurrently on separate connections sharing the same immutable seed. */
extern int32_t zt_seed_serve(uint64_t h, const zt_prepared_seed *seed, const uint8_t *id,
                             size_t id_len);
/* Call exactly once after all serve calls return. NULL is allowed. */
extern void zt_seed_free(zt_prepared_seed *seed);
extern uint64_t zt_tcp_accept(uint64_t listener);
extern uint64_t zt_tcp_connect(const uint8_t *ip_ptr, size_t ip_len, uint16_t port);
extern uint64_t zt_tcp_listen(const uint8_t *ip_ptr, size_t ip_len, uint16_t port);
extern uint16_t zt_tcp_port(uint64_t listener);
extern uint64_t zt_tracker_accept(const uint8_t *url_ptr, size_t url_len, const uint8_t *src_ptr,
                                  size_t src_len, const uint8_t *id_ptr, size_t id_len,
                                  int32_t seed);
extern uint64_t zt_tracker_connect(const uint8_t *url_ptr, size_t url_len, const uint8_t *src_ptr,
                                   size_t src_len, const uint8_t *id_ptr, size_t id_len,
                                   int32_t seed);

#ifdef __cplusplus
}
#endif

#endif /* ZTORRENT_H */
