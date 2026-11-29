/*
 * Conformance test for the versioned Stable C ABI (bootstrap-c/abi.h, v1).
 *
 * Build and run from the repository root:
 *
 *   cc -std=c11 -Wall -Wextra -Werror -Ibootstrap-c \
 *      bootstrap-c/value.c bootstrap-c/emb.c bootstrap-c/vm.c \
 *      bootstrap-c/vm_call.c bootstrap-c/vm_method.c bootstrap-c/builtins.c \
 *      bootstrap-c/host.c bootstrap-c/tests/test_abi.c -lm -o /tmp/em_test_abi &&
 *      /tmp/em_test_abi
 *
 * `make test-abi` in bootstrap-c does the same thing.
 */

#include "abi.h"

#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static int failures = 0;

#define CHECK(cond)                                                            \
    do {                                                                       \
        if (!(cond)) {                                                         \
            fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond);    \
            failures++;                                                        \
        }                                                                      \
    } while (0)

static EmValue *call_member(EmVm *vm, EmValue *module, const char *key,
                            EmValue **args, size_t argc)
{
    EmValue *function = emv_object_get(module, key);
    EmNativeFn native;
    char *err = NULL;
    EmValue *result;

    if (function == NULL) {
        fprintf(stderr, "FAIL: missing host member '%s'\n", key);
        failures++;
        return NULL;
    }
    native = emv_native_fn(function);
    if (native == NULL) {
        fprintf(stderr, "FAIL: host member '%s' is not a native function\n", key);
        failures++;
        return NULL;
    }
    result = native(vm, args, argc, &err);
    if (err != NULL && err[0] != '\0') {
        fprintf(stderr, "FAIL: host.%s reported '%s'\n", key, err);
        failures++;
    }
    free(err);
    return result;
}

static void check_version_constants(void)
{
    size_t i;

    CHECK(EM_ABI_VERSION == 1u);
    CHECK(EM_ABI_MIN_VERSION == 1u);
    CHECK(EM_HOST_ABI_VERSION == 1u);
    CHECK(EM_HOST_FUNCTION_COUNT == 12u);
    CHECK(strcmp(EM_HOST_MODULE_NAME, "host") == 0);
    CHECK(em_host_functions[EM_HOST_FUNCTION_COUNT] == NULL);

    CHECK(em_host_abi_version() == EM_ABI_VERSION);
    CHECK(em_host_min_abi_version() == EM_ABI_MIN_VERSION);
    CHECK(em_host_module_version("host") == EM_HOST_ABI_VERSION);
    CHECK(em_host_module_version("fs") == 0u);
    CHECK(em_host_module_version(NULL) == 0u);
    CHECK(strcmp(em_host_module_name(), EM_HOST_MODULE_NAME) == 0);
    CHECK(em_host_supports_version(0u) == false);
    CHECK(em_host_supports_version(1u) == true);
    CHECK(em_host_supports_version(2u) == false);

    for (i = 0; i < EM_HOST_FUNCTION_COUNT; i++) {
        CHECK(em_host_functions[i] != NULL && em_host_functions[i][0] != '\0');
    }
}

static void check_negotiation(void)
{
    EmHostNegotiation negotiation;
    char *err = (char *)1;

    memset(&negotiation, 0xff, sizeof(negotiation));
    CHECK(em_host_negotiate(1u, &negotiation, &err) == 0);
    CHECK(err == NULL);
    CHECK(negotiation.requested == 1u);
    CHECK(negotiation.agreed == EM_ABI_VERSION);
    CHECK(negotiation.minSupported == EM_ABI_MIN_VERSION);
    CHECK(negotiation.maxSupported == EM_ABI_VERSION);
    CHECK(negotiation.moduleVersion == EM_HOST_ABI_VERSION);

    CHECK(em_host_negotiate(0u, &negotiation, &err) != 0);
    CHECK(err != NULL && err[0] != '\0');
    free(err);
    err = NULL;
    CHECK(em_host_negotiate(2u, NULL, NULL) != 0);
}

static void check_exact_module_surface(void)
{
    EmHostConformance report;
    EmValue *module = em_host_module(NULL);
    char *summary;
    size_t key_count = 0;
    char **keys;
    size_t i;

    CHECK(module != NULL);
    if (module == NULL) {
        return;
    }
    keys = emv_object_keys(module, &key_count);
    CHECK(key_count == EM_HOST_FUNCTION_COUNT);
    for (i = 0; i < key_count; i++) {
        free(keys[i]);
    }
    free(keys);

    CHECK(em_host_conformance(module, &report, NULL) == 0);
    CHECK(report.missingCount == 0);
    CHECK(report.extraCount == 0);
    CHECK(report.nonFunctionCount == 0);
    em_host_conformance_free(&report);

    summary = em_host_conformance_summary(module);
    CHECK(summary != NULL);
    if (summary != NULL) {
        CHECK(strcmp(summary, "host module conforms to C ABI v1 (12 functions)") == 0);
        free(summary);
    }

    /* An extra key, a missing key and a non-native key are all rejected. */
    {
        EmValue *broken = emv_object();
        EmValue *flag = emv_bool(true);
        CHECK(broken != NULL);
        for (i = 0; i < EM_HOST_FUNCTION_COUNT; i++) {
            if (i == 1) {
                emv_object_set(broken, em_host_functions[i], flag);
            } else if (i != 2) {
                EmValue *native = emv_native(em_host_functions[i], em_host_args);
                emv_object_set(broken, em_host_functions[i], native);
                emv_release(native);
            }
        }
        emv_object_set(broken, "version", flag);
        emv_release(flag);
        CHECK(em_host_conformance(broken, &report, NULL) == 0);
        CHECK(report.missingCount == 1);
        CHECK(report.extraCount == 1);
        CHECK(report.nonFunctionCount == 1);
        em_host_conformance_free(&report);
        summary = em_host_conformance_summary(broken);
        CHECK(summary != NULL && strstr(summary, "does not conform") != NULL &&
              strstr(summary, "not native") != NULL);
        free(summary);
        emv_release(broken);
    }
    CHECK(em_host_conformance(NULL, &report, NULL) == 0);
    CHECK(report.missingCount == EM_HOST_FUNCTION_COUNT);
    em_host_conformance_free(&report);
    emv_release(module);
}

static void check_lossy_utf8_read(void)
{
    char path[256];
    unsigned char bytes[] = {'a', 0xff, 'b', 0xe2, 0x82, 0xac, 0xc3, 0xa9};
    EmValue *array = emv_array();
    EmValue *write_args[2];
    EmValue *read_args[1];
    EmValue *result;
    EmValue *written;
    size_t i;

    snprintf(path, sizeof(path), "/tmp/em_abi_lossy_%ld.bin", (long)getpid());
    for (i = 0; i < sizeof(bytes); i++) {
        EmValue *item = emv_number((double)bytes[i]);
        emv_array_push(array, item);
        emv_release(item);
    }
    write_args[0] = emv_string(path);
    write_args[1] = array;
    written = em_host_write_bytes(NULL, write_args, 2, NULL);
    CHECK(written != NULL && emv_is_bool(written) && emv_as_bool(written));
    emv_release(written);
    emv_release(write_args[0]);
    emv_release(array);

    read_args[0] = emv_string(path);
    result = em_host_read_file(NULL, read_args, 1, NULL);
    CHECK(result != NULL && emv_is_string(result));
    if (result != NULL && emv_is_string(result)) {
        /* 'a', U+FFFD, 'b', U+20AC, U+00E9. */
        const unsigned char expected[] = {
            'a', 0xef, 0xbf, 0xbd, 'b', 0xe2, 0x82, 0xac, 0xc3, 0xa9
        };
        CHECK(emv_strlen(result) == sizeof(expected));
        CHECK(memcmp(emv_as_cstr(result), expected, sizeof(expected)) == 0);
    }
    emv_release(result);
    emv_release(read_args[0]);
    unlink(path);
}

static void check_versioned_registration(void)
{
    char *argv[] = {"emrun", "image.emb", "one", "two"};
    EmHostNegotiation negotiation;
    EmValue *module;
    EmValue *args_value;
    EmValue *item;
    EmVm *vm = em_vm_new();
    char *err = NULL;

    CHECK(vm != NULL);
    if (vm == NULL) {
        return;
    }
    CHECK(em_host_register_versioned(vm, EM_ABI_VERSION, 4, argv,
                                     &negotiation, &err) == 0);
    CHECK(err == NULL);
    CHECK(negotiation.agreed == EM_ABI_VERSION);
    free(err);
    err = NULL;

    module = em_vm_lookup_import(vm, EM_HOST_MODULE_NAME);
    CHECK(module != NULL);
    if (module != NULL) {
        EmHostConformance report;
        CHECK(em_host_conformance(module, &report, NULL) == 0);
        CHECK(report.missingCount == 0 && report.extraCount == 0 &&
              report.nonFunctionCount == 0);
        em_host_conformance_free(&report);
        args_value = call_member(vm, module, "args", NULL, 0);
        CHECK(args_value != NULL && emv_is_array(args_value));
        if (args_value != NULL && emv_is_array(args_value)) {
            CHECK(emv_array_len(args_value) == 2);
            item = emv_array_get(args_value, 0);
            CHECK(item != NULL && strcmp(emv_as_cstr(item), "one") == 0);
            item = emv_array_get(args_value, 1);
            CHECK(item != NULL && strcmp(emv_as_cstr(item), "two") == 0);
        }
        emv_release(args_value);
    }

    CHECK(em_host_register_versioned(vm, 99u, 4, argv, NULL, &err) != 0);
    CHECK(err != NULL && err[0] != '\0');
    free(err);
    em_vm_free(vm);

    /* The legacy entry point still requests the newest known ABI. */
    vm = em_vm_new();
    CHECK(vm != NULL);
    if (vm != NULL) {
        CHECK(em_host_register(vm, 2, argv, NULL) == 0);
        CHECK(em_vm_lookup_import(vm, EM_HOST_MODULE_NAME) != NULL);
        em_vm_free(vm);
    }
}

int main(void)
{
    check_version_constants();
    check_negotiation();
    check_exact_module_surface();
    check_lossy_utf8_read();
    check_versioned_registration();

    if (failures != 0) {
        fprintf(stderr, "test_abi: %d check(s) failed\n", failures);
        return 1;
    }
    printf("ok: Stable C ABI v%d conformance\n", (int)EM_ABI_VERSION);
    return 0;
}
