/* Linux benchmark helper. Start with a tiny parent so wait4's child
 * high-water mark isn't inflated by the Python fixture generator. */
#define _DEFAULT_SOURCE
#include <errno.h>
#include <stdio.h>
#include <sys/resource.h>
#include <sys/wait.h>
#include <time.h>
#include <unistd.h>

int main(int argc, char **argv) {
    if (argc < 2) return 2;
#ifdef FORMAT_TIMINGS
    struct timespec start, end;
    if (clock_gettime(CLOCK_MONOTONIC, &start) < 0) return 1;
#endif
    pid_t child = fork();
    if (child < 0) { perror("fork"); return 1; }
    if (child == 0) {
        execvp(argv[1], argv + 1);
        perror("execvp");
        _exit(127);
    }
    int status;
    struct rusage usage;
    while (wait4(child, &status, 0, &usage) < 0) {
        if (errno == EINTR) continue;
        perror("wait4");
        return 1;
    }
    if (!WIFEXITED(status)) return 1;
#ifdef FORMAT_TIMINGS
    if (clock_gettime(CLOCK_MONOTONIC, &end) < 0) return 1;
    long long wall = (end.tv_sec - start.tv_sec) * 1000000000LL
                   + end.tv_nsec - start.tv_nsec;
    long long cpu = (usage.ru_utime.tv_sec + usage.ru_stime.tv_sec) * 1000000LL
                  + usage.ru_utime.tv_usec + usage.ru_stime.tv_usec;
    fprintf(stderr, "wall_ns=%lld cpu_us=%lld ", wall, cpu);
#endif
    fprintf(stderr, "peak_rss_kib=%ld\n", usage.ru_maxrss);
    return WEXITSTATUS(status);
}
