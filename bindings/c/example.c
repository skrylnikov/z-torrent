#include "ztorrent_rust.h"
#include <stdio.h>
#include <string.h>

/* Pass a session configuration and optionally a resolve command as JSON.
 * Keep binary metainfo intact when passing it from resolve to add. */
int main(int argc, char **argv) {
    if (argc != 2 && argc != 3) {
        fprintf(stderr, "usage: %s CONFIG_JSON [RESOLVE_JSON]\n", argv[0]);
        return 2;
    }
    zt_session *session = NULL;
    zt_buffer out = {0};
    int status = zt_session_open((const uint8_t *)argv[1], strlen(argv[1]), &session, &out);
    if (!status) {
        const char *request = argc == 3 ? argv[2] : "{\"op\":\"info\"}";
        zt_buffer_free(&out);
        status = zt_session_call(session, (const uint8_t *)request, strlen(request),
                                 NULL, 0, 30000, &out);
        if (!status && argc == 3) {
            const uint8_t add[] = "{\"op\":\"add\"}";
            zt_buffer meta = out;
            out = (zt_buffer){0};
            status = zt_session_call(session, add, sizeof(add) - 1, meta.data, meta.len, 30000, &out);
            zt_buffer_free(&meta);
        }
    }
    FILE *stream = status ? stderr : stdout;
    if (out.len) fwrite(out.data, 1, out.len, stream);
    fputc('\n', stream);
    zt_buffer_free(&out);
    zt_session_close(session);
    return status != 0;
}
