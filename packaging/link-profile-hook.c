/* Linked into the pass-1 (profiling) binary of `make static` only; never into
 * a binary that ships. See packaging/link-order.py.
 *
 * Marks the executable's text mapping MADV_RANDOM before anything runs, so
 * that a page fault maps the one page that was touched and nothing around it.
 * Started from a cold page cache, the pages then resident in the text mapping
 * are the pages the program really executed or read, which is what the
 * section-ordering profile needs to know.
 */
#define _GNU_SOURCE
#include <stdint.h>
#include <sys/mman.h>

extern char __executable_start[], etext[];

__attribute__((constructor)) static void cmedit_link_profile_hook(void) {
  uintptr_t lo = (uintptr_t)__executable_start & ~(uintptr_t)4095;
  uintptr_t hi = ((uintptr_t)etext + 4095) & ~(uintptr_t)4095;
  madvise((void *)lo, hi - lo, MADV_RANDOM);
}
