#include "ztorrent.h"
#include <dlfcn.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/resource.h>
#include <time.h>

#define REQUIRE(x) do { if (!(x)) { fprintf(stderr, "Failed: %s\n", #x); exit(1); } } while (0)
#define LOAD(name) __typeof__(&zt_##name) name = dlsym(lib, "zt_" #name); REQUIRE(name)

static double ms(clockid_t clock) {
    struct timespec t;
    REQUIRE(clock_gettime(clock, &t) == 0);
    return 1000.0 * t.tv_sec + t.tv_nsec / 1e6;
}

static void check(int status, zt_buffer *out) {
    if (status) {
        fprintf(stderr, "Session error %d: %.*s\n", status, (int)out->len, out->data);
        exit(1);
    }
}

static int number(zt_buffer out, const char *prefix) {
    char *text = calloc(out.len + 1, 1);
    REQUIRE(text);
    memcpy(text, out.data, out.len);
    char *field = strstr(text, prefix);
    int value;
    REQUIRE(field && sscanf(field + strlen(prefix), "%d", &value) == 1);
    free(text);
    return value;
}

int main(int argc, char **argv) {
    REQUIRE(argc == 5);
    setbuf(stdout, NULL);
    void *lib = dlopen(argv[1], RTLD_NOW);
    if (!lib) { fprintf(stderr, "%s\n", dlerror()); return 1; }
    LOAD(session_open);
    LOAD(session_call);
    LOAD(session_close);
    LOAD(buffer_free);
    FILE *file = fopen(argv[2], "rb");
    REQUIRE(file && !fseek(file, 0, SEEK_END));
    long len = ftell(file);
    REQUIRE(len > 0);
    rewind(file);
    uint8_t *meta = malloc(len);
    REQUIRE(meta && fread(meta, 1, len, file) == (size_t)len);
    fclose(file);

    zt_session *session = NULL;
    zt_buffer out = {0};
    char cmd[4096];
    REQUIRE(!strpbrk(argv[3], "\"\\"));
    int n = snprintf(cmd, sizeof(cmd), "{\"root\":\"%s\",\"engine\":\"native\","
        "\"listen\":\"127.0.0.1:0\",\"ipv4_only\":true,\"ut_pex\":false,"
        "\"dht\":false,\"trackers\":false}", argv[3]);
    REQUIRE(n > 0 && n < (int)sizeof(cmd));
    check(session_open((uint8_t *)cmd, n, &session, &out), &out);
    buffer_free(&out);
    int port = atoi(argv[4]);
    char go[8];
    if (port) {
        puts("ready");
        REQUIRE(fgets(go, sizeof(go), stdin));
    }
    double cpu = ms(CLOCK_PROCESS_CPUTIME_ID), start = ms(CLOCK_MONOTONIC);
    if (port)
        snprintf(cmd, sizeof(cmd), "{\"op\":\"add\",\"peers\":[\"127.0.0.1:%d\"]}", port);
    else
        strcpy(cmd, "{\"op\":\"add\",\"overwrite\":true}");
    check(session_call(session, (uint8_t *)cmd, strlen(cmd), meta, len, 30000, &out), &out);
    int id = number(out, "\"id\":");
    buffer_free(&out);
    snprintf(cmd, sizeof(cmd), "{\"op\":\"wait\",\"id\":%d}", id);
    check(session_call(session, (uint8_t *)cmd, strlen(cmd), NULL, 0, 30000, &out), &out);
    buffer_free(&out);
    if (!port) {
        strcpy(cmd, "{\"op\":\"info\"}");
        check(session_call(session, (uint8_t *)cmd, strlen(cmd), NULL, 0, 30000, &out), &out);
        printf("%d\n", number(out, "\"listen\":\"127.0.0.1:"));
        buffer_free(&out);
        REQUIRE(fgets(go, sizeof(go), stdin));
        cpu = ms(CLOCK_PROCESS_CPUTIME_ID);
        start = ms(CLOCK_MONOTONIC);
        puts("ok");
        REQUIRE(getchar() == EOF);
    }
    double elapsed = ms(CLOCK_MONOTONIC) - start;
    struct rusage usage;
    REQUIRE(!getrusage(RUSAGE_SELF, &usage));
    double rss = usage.ru_maxrss / 1024.0;
#ifdef __APPLE__
    rss /= 1024;
#endif
    printf("{\"ms\":%f,\"cpuMs\":%f,\"rssMiB\":%f}\n", elapsed,
           ms(CLOCK_PROCESS_CPUTIME_ID) - cpu, rss);
    session_close(session);
    free(meta);
    return 0;
}
