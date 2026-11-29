#ifndef EM_BOOTSTRAP_ABI_H
#define EM_BOOTSTRAP_ABI_H

/* Stable C ABI for Englishmen host programs and host modules.
 *
 * Version 1 is introduced with Englishmen 3.0.0. A host compiled against this
 * header exposes exactly one native module, `host`, with the twelve frozen keys
 * listed in EM_HOST_FUNCTIONS. Version negotiation is a C-level contract; the
 * Englishmen module object must not carry version keys or any other extra key.
 * See ABI.md for the full specification.
 */

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

#include "value.h"
#include "vm.h"

#define EM_ABI_VERSION 1u
#define EM_ABI_MIN_VERSION 1u
#define EM_HOST_ABI_VERSION 1u
#define EM_HOST_MODULE_NAME "host"

/* The complete, ordered key set of a conforming `host` module. */
#define EM_HOST_FUNCTIONS                                                      \
    "args", "env", "readFile", "writeFile", "readBytes", "writeBytes",         \
        "stdout", "stderr", "exit", "cwd", "tempDir", "pid"
#define EM_HOST_FUNCTION_COUNT 12u

extern const char *const em_host_functions[];

/* Result of a version negotiation. All fields are filled on success. */
typedef struct EmHostNegotiation {
    uint32_t requested;    /* version asked for */
    uint32_t agreed;       /* version both sides use */
    uint32_t minSupported; /* oldest version the implementation supports */
    uint32_t maxSupported; /* newest version the implementation supports */
    uint32_t moduleVersion; /* version of the `host` module contract */
} EmHostNegotiation;

/* Missing/extra/non-native keys found by em_host_conformance(). Each string
 * is an owned copy; release the report with em_host_conformance_free(). */
typedef struct EmHostConformance {
    char **missing;
    size_t missingCount;
    char **extra;
    size_t extraCount;
    char **nonFunctions;
    size_t nonFunctionCount;
} EmHostConformance;

#ifdef __cplusplus
extern "C" {
#endif

/* Version and capability entry points. */
uint32_t em_host_abi_version(void);
uint32_t em_host_min_abi_version(void);
uint32_t em_host_module_version(const char *name);
const char *em_host_module_name(void);
bool em_host_supports_version(uint32_t version);
int em_host_negotiate(uint32_t requested, EmHostNegotiation *out, char **err);

/* Registration entry points. em_host_register() requests EM_ABI_VERSION;
 * em_host_register_versioned() negotiates explicitly before importing the
 * module. */
int em_host_register(EmVm *vm, int argc, char **argv, char **err);
int em_host_register_versioned(EmVm *vm, uint32_t requested, int argc,
                               char **argv, EmHostNegotiation *out,
                               char **err);
EmValue *em_host_module(EmVm *vm);

/* Conformance checks on a host object. */
int em_host_conformance(const EmValue *module, EmHostConformance *out,
                        char **err);
void em_host_conformance_free(EmHostConformance *report);
char *em_host_conformance_summary(const EmValue *module); /* caller frees */

/* Exported host primitives: the direct C entry points behind the twelve keys.
 * Each takes the EmNativeFn shape so embedders can install them individually. */
EmValue *em_host_args(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_env(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_read_file(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_write_file(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_read_bytes(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_write_bytes(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_stdout(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_stderr(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_exit(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_cwd(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_temp_dir(EmVm *vm, EmValue **args, size_t argc, char **err);
EmValue *em_host_pid(EmVm *vm, EmValue **args, size_t argc, char **err);

#ifdef __cplusplus
}
#endif

#endif
