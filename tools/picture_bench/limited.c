/* The SSH test binds this small launcher and the real editor separately.
 * Bound the launcher's address space before fork, so the same hard limit
 * also applies to the editor. The relay and SSH processes remain uncapped. */
#define FORMAT_TIMINGS
#define main measure
#include "../decoder_rss.c"
#undef main

int main(int argc, char **argv) {
    const rlim_t bytes = 40 * 1024 * 1024;
    struct rlimit cap = {bytes, bytes}, actual;
    if (setrlimit(RLIMIT_AS, &cap) || getrlimit(RLIMIT_AS, &actual)
        || actual.rlim_cur != bytes || actual.rlim_max != bytes) {
        fputs("could not verify the editor limit\n", stderr);
        return 1;
    }
    return measure(argc, argv);
}
