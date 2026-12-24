#ifdef ZT_RUST
#include "ztorrent_rust.h"
static int trapped(void) { return 0; }
#else
#include "ztorrent.h"
static int trapped(void) { return blood_last_trap_code(); }
#endif
#include <string.h>

#ifdef ZT_RUST
// The caller supplies a trusted JSON resolve command and the IP and port of a complete seed.
int download_resolved(zt_session *session, const char *request, const char *ip, uint16_t port,
                      const uint8_t peer_id[20], uint8_t *output, size_t capacity) {
    zt_buffer meta = {0};
    int status = zt_session_call(session, (const uint8_t *)request, strlen(request),
                                 NULL, 0, 30000, &meta);
    if (!status) {
        uint8_t hash[20];
        uint64_t size = zt_inspect(meta.data, meta.len, hash, sizeof(hash));
        status = -1;
        if (size && size == capacity) {
            uint64_t peer = zt_tcp_connect((const uint8_t *)ip, strlen(ip), port);
            if (peer) {
                status = zt_download(peer, meta.data, meta.len, peer_id, 20, output, capacity);
                zt_close(peer);
            } else {
                status = -2;
            }
        }
    }
    zt_buffer_free(&meta);
    return status;
}

// The caller owns the listener. All peers share one verified copy of the file.
int serve_file(uint64_t listener, const uint8_t *torrent, size_t size, const char *path,
               size_t max_bytes, const uint8_t peer_id[20], size_t peers) {
    zt_prepared_seed *seed = NULL;
    int status = zt_seed_open(torrent, size, (const uint8_t *)path, strlen(path), max_bytes, &seed);
    if (status)
        return status;
    for (size_t i = 0; i < peers; ++i) {
        uint64_t peer = zt_tcp_accept(listener);
        if (!peer) {
            status = -2;
            break;
        }
        status = zt_seed_serve(peer, seed, peer_id, 20);
        zt_close(peer);
        if (status)
            break;
    }
    zt_seed_free(seed);
    return status;
}
#endif

// The host supplies the trusted tracker URL and a unique, random 20-byte peer ID.
// Call from a worker thread. Publish the output only on success.
int download_from_tracker(const char *url, const uint8_t *torrent, size_t size,
                          const uint8_t peer_id[20], uint8_t *output, size_t capacity) {
#ifndef ZT_RUST
    if (blood_thread_enter() != 0)
        return -1;
#endif

    int status = -1;
    uint8_t hash[20];
    uint64_t length = zt_inspect(torrent, size, hash, sizeof(hash));
    if (trapped() || !length || length != capacity)
        goto done;

    uint64_t peer = zt_tracker_connect((const uint8_t *)url, strlen(url), torrent, size,
                                       peer_id, 20, 0);
    if (trapped() || !peer) {
        status = -2;
        goto done;
    }
    status = zt_download(peer, torrent, size, peer_id, 20, output, capacity);
    if (trapped())
        status = -2;
    zt_close(peer);

done:
#ifndef ZT_RUST
    blood_thread_leave();
#endif
    return status;
}
