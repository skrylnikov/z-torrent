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

#ifdef __cplusplus
}
#endif

#endif /* ZTORRENT_H */
