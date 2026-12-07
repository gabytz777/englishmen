/* Native `host` module for the C bootstrap VM.
 *
 * The module is an ordinary Englishmen object: each member is a native value
 * created with emv_native().  I/O failures and bad arguments are reported as
 * ordinary values of the shape
 *
 *     {__hostError: true, error: "<message>"}
 *
 * rather than raising a VM error or aborting the process.  `exit()` is the one
 * deliberately non-returning primitive.
 *
 * Program arguments are supplied by em_host_register(): argv is the process
 * argv of `emrun <image.emb> [program args...]`, so host.args() returns
 * argv[2..argc].  State is kept per VM (the CLI has a single VM, but tests may
 * create several), without touching the parent-owned headers.
 */

#define _GNU_SOURCE
#define _POSIX_C_SOURCE 200809L

#include "abi.h"
#include "host.h"
#include "vm.h"

#include <ctype.h>
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <math.h>
#include <netdb.h>
#include <netinet/in.h>
#include <poll.h>
#include <stdarg.h>
#include <stdbool.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <strings.h>
#include <sys/socket.h>
#include <sys/time.h>
#include <sys/wait.h>
#include <unistd.h>

typedef struct HostState {
    EmVm *vm;
    EmValue *module; /* borrowed: the `host` import this state belongs to */
    char **args;
    size_t argc;
    uint32_t abiVersion; /* negotiated ABI version for this registration */
    struct HostState *next;
} HostState;

static HostState *host_states;

/* Frozen host key set, shared with the Rust core through abi.h. */
const char *const em_host_functions[] = {EM_HOST_FUNCTIONS, NULL};

static char *host_strdup(const char *text)
{
    size_t len = strlen(text);
    char *copy = malloc(len + 1);
    if (copy == NULL) {
        return NULL;
    }
    memcpy(copy, text, len + 1);
    return copy;
}

static void host_set_err(char **err, const char *message)
{
    if (err != NULL) {
        *err = host_strdup(message);
    }
}

static HostState *host_state_find(EmVm *vm)
{
    HostState *state;
    if (vm == NULL) {
        return NULL;
    }
    for (state = host_states; state != NULL; state = state->next) {
        if (state->vm == vm) {
            return state;
        }
    }
    return NULL;
}

static HostState *host_state_get(EmVm *vm, bool create)
{
    HostState *state = host_state_find(vm);
    if (state != NULL || !create || vm == NULL) {
        return state;
    }
    state = calloc(1, sizeof(*state));
    if (state == NULL) {
        return NULL;
    }
    state->vm = vm;
    state->next = host_states;
    host_states = state;
    return state;
}

static void host_args_clear(HostState *state)
{
    size_t i;
    for (i = 0; i < state->argc; i++) {
        free(state->args[i]);
    }
    free(state->args);
    state->args = NULL;
    state->argc = 0;
}

/* argv[0] is emrun itself and argv[1] is the image path. */
static bool host_args_set(HostState *state, int argc, char **argv)
{
    size_t count = 0;
    char **copy = NULL;
    size_t i;

    if (argc > 2 && argv != NULL) {
        count = (size_t)(argc - 2);
    }
    if (count > 0) {
        copy = calloc(count, sizeof(*copy));
        if (copy == NULL) {
            return false;
        }
        for (i = 0; i < count; i++) {
            const char *arg = argv[i + 2] != NULL ? argv[i + 2] : "";
            copy[i] = host_strdup(arg);
            if (copy[i] == NULL) {
                for (i = 0; i < count; i++) {
                    free(copy[i]);
                }
                free(copy);
                return false;
            }
        }
    }

    host_args_clear(state);
    state->args = copy;
    state->argc = count;
    return true;
}

static EmValue *host_error(const char *message)
{
    EmValue *error = emv_object();
    EmValue *flag;
    EmValue *text;

    if (error == NULL) {
        return NULL;
    }
    flag = emv_bool(true);
    text = emv_string(message);
    if (flag == NULL || text == NULL) {
        emv_release(flag);
        emv_release(text);
        emv_release(error);
        return NULL;
    }
    emv_object_set(error, "__hostError", flag);
    emv_object_set(error, "error", text);
    emv_release(flag);
    emv_release(text);
    return error;
}

static EmValue *host_error_fmt(const char *format, ...)
{
    char buffer[512];
    va_list ap;

    va_start(ap, format);
    vsnprintf(buffer, sizeof(buffer), format, ap);
    va_end(ap);
    return host_error(buffer);
}

static EmValue *host_errno_error(const char *what, const char *path, int code)
{
    const char *reason = strerror(code != 0 ? code : EIO);
    if (path == NULL || path[0] == '\0') {
        return host_error_fmt("%s: %s", what, reason);
    }
    return host_error_fmt("%s '%s': %s", what, path, reason);
}

/* Growable byte buffer used by the spawn and HTTP primitives. */
typedef struct HostBuffer {
    char *data;
    size_t len;
    size_t cap;
} HostBuffer;

static void host_buffer_clear(HostBuffer *buffer)
{
    free(buffer->data);
    buffer->data = NULL;
    buffer->len = 0;
    buffer->cap = 0;
}

static bool host_buffer_reserve(HostBuffer *buffer, size_t extra)
{
    size_t needed;
    size_t cap;
    char *grown;

    if (extra > SIZE_MAX - buffer->len - 1) {
        return false;
    }
    needed = buffer->len + extra + 1;
    if (needed <= buffer->cap) {
        return true;
    }
    cap = buffer->cap != 0 ? buffer->cap : 128;
    while (cap < needed) {
        if (cap > SIZE_MAX / 2) {
            cap = needed;
            break;
        }
        cap *= 2;
    }
    grown = realloc(buffer->data, cap);
    if (grown == NULL) {
        return false;
    }
    buffer->data = grown;
    buffer->cap = cap;
    return true;
}

static bool host_buffer_append(HostBuffer *buffer, const char *bytes,
                               size_t length)
{
    if (!host_buffer_reserve(buffer, length)) {
        return false;
    }
    if (length > 0) {
        memcpy(buffer->data + buffer->len, bytes, length);
    }
    buffer->len += length;
    buffer->data[buffer->len] = '\0';
    return true;
}

static bool host_buffer_puts(HostBuffer *buffer, const char *text)
{
    return host_buffer_append(buffer, text, strlen(text));
}

static bool host_buffer_putc(HostBuffer *buffer, char c)
{
    return host_buffer_append(buffer, &c, 1);
}

static bool host_buffer_format(HostBuffer *buffer, const char *format, ...)
{
    char scratch[128];
    va_list ap;
    int length;

    va_start(ap, format);
    length = vsnprintf(scratch, sizeof(scratch), format, ap);
    va_end(ap);
    if (length < 0) {
        return false;
    }
    if ((size_t)length < sizeof(scratch)) {
        return host_buffer_append(buffer, scratch, (size_t)length);
    }
    {
        char *large = malloc((size_t)length + 1);
        bool ok;
        if (large == NULL) {
            return false;
        }
        va_start(ap, format);
        vsnprintf(large, (size_t)length + 1, format, ap);
        va_end(ap);
        ok = host_buffer_append(buffer, large, (size_t)length);
        free(large);
        return ok;
    }
}

static EmValue *host_buffer_value(const HostBuffer *buffer)
{
    if (buffer->data == NULL || buffer->len == 0) {
        return emv_string("");
    }
    return emv_string_len(buffer->data, buffer->len);
}

static char *host_dup_n(const char *text, size_t length)
{
    char *copy = malloc(length + 1);
    if (copy == NULL) {
        return NULL;
    }
    if (length > 0) {
        memcpy(copy, text, length);
    }
    copy[length] = '\0';
    return copy;
}

static bool host_has_crlf(const char *text, size_t length)
{
    size_t i;
    for (i = 0; i < length; i++) {
        if (text[i] == '\r' || text[i] == '\n') {
            return true;
        }
    }
    return false;
}

/* Header values come from an ordinary Englishmen object. */
static bool host_header_lines(EmValue *headers, const char *function,
                              HostBuffer *out, EmValue **error)
{
    char **keys;
    size_t count = 0;
    size_t i;

    if (headers == NULL || emv_is_null(headers)) {
        return true;
    }
    if (!emv_is_object(headers)) {
        *error = host_error_fmt("%s expects headers as an object", function);
        return false;
    }
    keys = emv_object_keys(headers, &count);
    if (keys == NULL && count > 0) {
        *error = host_error_fmt("%s could not read the headers", function);
        return false;
    }
    for (i = 0; i < count; i++) {
        EmValue *value = emv_object_get(headers, keys[i]);
        const char *text;
        size_t length;
        bool ok;

        if (host_has_crlf(keys[i], strlen(keys[i])) ||
            keys[i][0] == '\0') {
            *error = host_error_fmt("%s received an invalid header name",
                                    function);
            break;
        }
        if (value == NULL || !emv_is_string(value)) {
            *error = host_error_fmt("%s expects header '%s' as a string",
                                    function, keys[i]);
            break;
        }
        text = emv_as_cstr(value);
        length = emv_strlen(value);
        if (host_has_crlf(text, length)) {
            *error = host_error_fmt("%s received an invalid value for header '%s'",
                                    function, keys[i]);
            break;
        }
        ok = host_buffer_puts(out, keys[i]) &&
             host_buffer_puts(out, ": ") &&
             host_buffer_append(out, text, length) &&
             host_buffer_puts(out, "\r\n");
        if (!ok) {
            *error = host_error_fmt("%s could not build the headers", function);
            break;
        }
    }
    for (i = 0; i < count; i++) {
        free(keys[i]);
    }
    free(keys);
    return count == 0 || *error == NULL;
}

/* Keep inherited descriptors away from 0/1/2 so dup2() cannot clobber them. */
static int host_fd_above_stdio(int fd)
{
    if (fd < 0 || fd > 2) {
        return fd;
    }
    return fcntl(fd, F_DUPFD, 3);
}

static bool host_make_pipe(int fds[2])
{
    int temporary[2];

    if (pipe(temporary) != 0) {
        return false;
    }
    fds[0] = host_fd_above_stdio(temporary[0]);
    fds[1] = host_fd_above_stdio(temporary[1]);
    if (fds[0] < 0 || fds[1] < 0) {
        if (fds[0] >= 0 && fds[0] != temporary[0]) {
            close(fds[0]);
        }
        if (fds[1] >= 0 && fds[1] != temporary[1]) {
            close(fds[1]);
        }
        close(temporary[0]);
        close(temporary[1]);
        return false;
    }
    if (fds[0] != temporary[0]) {
        close(temporary[0]);
    }
    if (fds[1] != temporary[1]) {
        close(temporary[1]);
    }
    return true;
}

/* Insert a fresh value into an object and drop the caller's reference. */
static bool host_object_set_owned(EmValue *object, const char *key,
                                  EmValue *value)
{
    if (value == NULL) {
        return false;
    }
    emv_object_set(object, key, value);
    emv_release(value);
    return true;
}

/* Decode UTF-8 like Rust's String::from_utf8_lossy: valid subsequences are
 * copied verbatim and each invalid subsequence becomes one U+FFFD. A truncated
 * sequence at end of input is one invalid subsequence, not one per byte. */
static char *host_lossy_utf8(const unsigned char *bytes, size_t length,
                             size_t *out_length)
{
    char *text;
    size_t written = 0;
    size_t i = 0;

    if (length > (SIZE_MAX - 1) / 3) {
        return NULL;
    }
    text = malloc(length * 3 + 1);
    if (text == NULL) {
        return NULL;
    }

    while (i < length) {
        unsigned char first = bytes[i];
        unsigned char low = 0x80;
        unsigned char high = 0xbf;
        size_t need;
        size_t invalid = 1;
        bool valid = true;
        size_t j;

        if (first < 0x80) {
            text[written++] = (char)first;
            i++;
            continue;
        }
        if (first >= 0xc2 && first <= 0xdf) {
            need = 2;
        } else if (first >= 0xe0 && first <= 0xef) {
            need = 3;
            if (first == 0xe0) {
                low = 0xa0; /* reject overlong encodings */
            } else if (first == 0xed) {
                high = 0x9f; /* reject surrogates */
            }
        } else if (first >= 0xf0 && first <= 0xf4) {
            need = 4;
            if (first == 0xf0) {
                low = 0x90; /* reject overlong encodings */
            } else if (first == 0xf4) {
                high = 0x8f; /* reject values above U+10FFFF */
            }
        } else {
            text[written++] = (char)0xef;
            text[written++] = (char)0xbf;
            text[written++] = (char)0xbd;
            i++;
            continue;
        }

        if (i + need > length) {
            valid = false;
            invalid = length - i; /* one replacement for the truncated tail */
        } else if (bytes[i + 1] < low || bytes[i + 1] > high) {
            valid = false;
        } else {
            for (j = 2; j < need; j++) {
                if ((bytes[i + j] & 0xc0) != 0x80) {
                    valid = false;
                    invalid = j;
                    break;
                }
            }
        }

        if (valid) {
            for (j = 0; j < need; j++) {
                text[written++] = (char)bytes[i + j];
            }
            i += need;
            continue;
        }
        text[written++] = (char)0xef;
        text[written++] = (char)0xbf;
        text[written++] = (char)0xbd;
        i += invalid;
    }
    text[written] = '\0';
    *out_length = written;
    return text;
}

/* Fetch a required string argument; *error receives a host error value. */
static bool host_string_arg(EmValue **args, size_t argc, size_t index,
                            const char *function, const char *description,
                            const char **out, EmValue **error)
{
    if (index >= argc || !emv_is_string(args[index])) {
        *error = host_error_fmt("%s expects argument %zu (%s) as a string",
                                function, index + 1, description);
        return false;
    }
    *out = emv_as_cstr(args[index]);
    return true;
}

/* Read a whole file into a fresh byte buffer. */
static bool host_read_file(const char *path, unsigned char **out,
                           size_t *out_len, int *out_errno)
{
    FILE *file = fopen(path, "rb");
    unsigned char *buffer;
    size_t length = 0;
    size_t capacity = 4096;

    if (file == NULL) {
        *out_errno = errno;
        return false;
    }
    buffer = malloc(capacity);
    if (buffer == NULL) {
        *out_errno = ENOMEM;
        fclose(file);
        return false;
    }

    for (;;) {
        size_t got;
        if (length == capacity) {
            size_t next;
            unsigned char *grown;
            if (capacity > SIZE_MAX / 2) {
                *out_errno = ENOMEM;
                free(buffer);
                fclose(file);
                return false;
            }
            next = capacity * 2;
            grown = realloc(buffer, next);
            if (grown == NULL) {
                *out_errno = ENOMEM;
                free(buffer);
                fclose(file);
                return false;
            }
            buffer = grown;
            capacity = next;
        }
        got = fread(buffer + length, 1, capacity - length, file);
        length += got;
        if (got == 0) {
            if (ferror(file)) {
                *out_errno = errno != 0 ? errno : EIO;
                free(buffer);
                fclose(file);
                return false;
            }
            break; /* EOF */
        }
    }

    if (fclose(file) != 0) {
        *out_errno = errno != 0 ? errno : EIO;
        free(buffer);
        return false;
    }
    *out = buffer;
    *out_len = length;
    return true;
}

/* Write a validated byte buffer, creating or truncating the file. */
static bool host_write_file(const char *path, const unsigned char *bytes,
                            size_t length, int *out_errno)
{
    FILE *file = fopen(path, "wb");
    if (file == NULL) {
        *out_errno = errno;
        return false;
    }
    if (length > 0 && fwrite(bytes, 1, length, file) != length) {
        *out_errno = errno != 0 ? errno : EIO;
        fclose(file);
        return false;
    }
    if (fclose(file) != 0) {
        *out_errno = errno != 0 ? errno : EIO;
        return false;
    }
    return true;
}

EmValue *em_host_args(EmVm *vm, EmValue **args, size_t argc,
                      char **err)
{
    HostState *state = host_state_get(vm, false);
    EmValue *array = emv_array();
    size_t i;

    (void)args;
    (void)argc;
    (void)err;
    if (array == NULL) {
        return NULL;
    }
    /* A VM pointer can be reused after em_vm_free(), so only use arguments
     * belonging to the host module actually registered on this VM. */
    if (state != NULL && state->module != NULL &&
        em_vm_lookup_import(vm, "host") == state->module) {
        for (i = 0; i < state->argc; i++) {
            EmValue *item = emv_string(state->args[i]);
            if (item == NULL) {
                emv_release(array);
                return NULL;
            }
            emv_array_push(array, item);
            emv_release(item);
        }
    }
    return array;
}

EmValue *em_host_env(EmVm *vm, EmValue **args, size_t argc,
                     char **err)
{
    const char *name;
    EmValue *error = NULL;
    const char *value;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.env", "variable name", &name,
                         &error)) {
        return error;
    }
    value = getenv(name);
    if (value != NULL) {
        return emv_string(value);
    }
    if (argc > 1) {
        emv_retain(args[1]); /* the fallback is returned as a strong reference */
        return args[1];
    }
    return emv_null();
}

static EmValue *em_host_env_all(EmVm *vm, EmValue **args, size_t argc,
                                char **err)
{
    EmValue *variables = emv_object();
    char **entry;

    (void)vm;
    (void)args;
    (void)argc;
    (void)err;
    if (variables == NULL) {
        return NULL;
    }
    for (entry = environ; entry != NULL && *entry != NULL; entry++) {
        const char *equal = strchr(*entry, '=');
        const char *key;
        size_t key_len;
        char *name;
        EmValue *value;

        if (equal == NULL) {
            continue;
        }
        key = *entry;
        key_len = (size_t)(equal - key);
        if (key_len == 0) {
            continue;
        }
        name = host_dup_n(key, key_len);
        if (name == NULL) {
            emv_release(variables);
            return NULL;
        }
        value = emv_string(equal + 1);
        if (value == NULL) {
            free(name);
            emv_release(variables);
            return NULL;
        }
        emv_object_set(variables, name, value);
        emv_release(value);
        free(name);
    }
    return variables;
}

static EmValue *host_do_read_file(const char *path, bool as_bytes)
{
    unsigned char *bytes = NULL;
    size_t length = 0;
    int code = 0;

    if (!host_read_file(path, &bytes, &length, &code)) {
        return host_errno_error("Could not read", path, code);
    }
    if (as_bytes) {
        EmValue *array = emv_array();
        size_t i;
        if (array == NULL) {
            free(bytes);
            return NULL;
        }
        for (i = 0; i < length; i++) {
            EmValue *item = emv_number((double)bytes[i]);
            if (item == NULL) {
                emv_release(array);
                free(bytes);
                return NULL;
            }
            emv_array_push(array, item);
            emv_release(item);
        }
        free(bytes);
        return array;
    }
    {
        size_t text_length = 0;
        char *text = host_lossy_utf8(bytes, length, &text_length);
        EmValue *result;
        free(bytes);
        if (text == NULL) {
            return NULL;
        }
        result = emv_string_len(text, text_length);
        free(text);
        return result;
    }
}

EmValue *em_host_read_file(EmVm *vm, EmValue **args, size_t argc,
                           char **err)
{
    const char *path;
    EmValue *error = NULL;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.readFile", "path", &path,
                         &error)) {
        return error;
    }
    return host_do_read_file(path, false);
}

EmValue *em_host_read_bytes(EmVm *vm, EmValue **args, size_t argc,
                            char **err)
{
    const char *path;
    EmValue *error = NULL;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.readBytes", "path", &path,
                         &error)) {
        return error;
    }
    return host_do_read_file(path, true);
}

EmValue *em_host_write_file(EmVm *vm, EmValue **args, size_t argc,
                            char **err)
{
    const char *path;
    const char *text;
    size_t length;
    EmValue *error = NULL;
    int code = 0;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.writeFile", "path", &path,
                         &error)) {
        return error;
    }
    if (argc < 2 || !emv_is_string(args[1])) {
        return host_error("host.writeFile expects argument 2 (text) as a string");
    }
    text = emv_as_cstr(args[1]);
    length = emv_strlen(args[1]);
    if (!host_write_file(path, (const unsigned char *)text, length, &code)) {
        return host_errno_error("Could not write", path, code);
    }
    return emv_bool(true);
}

EmValue *em_host_write_bytes(EmVm *vm, EmValue **args, size_t argc,
                             char **err)
{
    const char *path;
    EmValue *error = NULL;
    size_t length;
    size_t i;
    unsigned char *bytes;
    int code = 0;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.writeBytes", "path", &path,
                         &error)) {
        return error;
    }
    if (argc < 2 || !emv_is_array(args[1])) {
        return host_error("host.writeBytes expects argument 2 (bytes) as an array");
    }

    /* Validate everything before touching the file: bad input must not leave
     * a truncated file behind. */
    length = emv_array_len(args[1]);
    bytes = malloc(length > 0 ? length : 1);
    if (bytes == NULL) {
        return host_error("host.writeBytes could not allocate the byte buffer");
    }
    for (i = 0; i < length; i++) {
        EmValue *item = emv_array_get(args[1], i);
        double number;
        if (item == NULL || !emv_is_number(item)) {
            free(bytes);
            return host_error_fmt("host.writeBytes expects a whole number "
                                  "from 0 to 255 at index %zu, found %s",
                                  i, item == NULL ? "null" : emv_debug(item));
        }
        number = emv_as_number(item);
        if (!isfinite(number) || number < 0.0 || number > 255.0 ||
            number != (double)(unsigned char)number) {
            free(bytes);
            return host_error_fmt("Expected a whole number from 0 to 255 at "
                                  "index %zu for host.writeBytes, found %.17g",
                                  i, number);
        }
        bytes[i] = (unsigned char)number;
    }

    if (!host_write_file(path, bytes, length, &code)) {
        free(bytes);
        return host_errno_error("Could not write", path, code);
    }
    free(bytes);
    return emv_bool(true);
}

static EmValue *host_write_stream(EmValue **args, size_t argc,
                                  const char *function, FILE *stream)
{
    const char *text;
    size_t length;
    EmValue *error = NULL;

    if (!host_string_arg(args, argc, 0, function, "text", &text, &error)) {
        return error;
    }
    length = emv_strlen(args[0]);
    if (length > 0 && fwrite(text, 1, length, stream) != length) {
        return host_error_fmt("Could not write to %s: %s", function + 5,
                              strerror(errno != 0 ? errno : EIO));
    }
    if (fflush(stream) != 0) {
        return host_error_fmt("Could not flush %s: %s", function + 5,
                              strerror(errno != 0 ? errno : EIO));
    }
    return emv_bool(true);
}

EmValue *em_host_stdout(EmVm *vm, EmValue **args, size_t argc,
                        char **err)
{
    (void)vm;
    (void)err;
    return host_write_stream(args, argc, "host.stdout", stdout);
}

EmValue *em_host_stderr(EmVm *vm, EmValue **args, size_t argc,
                        char **err)
{
    (void)vm;
    (void)err;
    return host_write_stream(args, argc, "host.stderr", stderr);
}

EmValue *em_host_exit(EmVm *vm, EmValue **args, size_t argc,
                      char **err)
{
    double code;
    int status = 0;

    (void)vm;
    (void)err;
    if (argc < 1 || !emv_is_number(args[0])) {
        return host_error("host.exit expects argument 1 (code) as a number");
    }
    code = emv_as_number(args[0]);
    if (isfinite(code)) {
        if (code > (double)INT_MAX) {
            status = INT_MAX;
        } else if (code < (double)INT_MIN) {
            status = INT_MIN;
        } else {
            status = (int)code;
        }
    }
    fflush(NULL);
    exit(status);
}

EmValue *em_host_cwd(EmVm *vm, EmValue **args, size_t argc,
                     char **err)
{
    size_t capacity = 256;
    (void)vm;
    (void)args;
    (void)argc;
    (void)err;

    for (;;) {
        char *buffer = malloc(capacity);
        int code;
        EmValue *result;
        if (buffer == NULL) {
            return host_error("host.cwd could not allocate a buffer");
        }
        if (getcwd(buffer, capacity) != NULL) {
            result = emv_string(buffer);
            free(buffer);
            return result;
        }
        code = errno;
        free(buffer);
        if (code == ERANGE && capacity <= SIZE_MAX / 2) {
            capacity *= 2;
            continue;
        }
        return host_errno_error("Could not determine the current directory",
                                "", code);
    }
}

EmValue *em_host_temp_dir(EmVm *vm, EmValue **args, size_t argc,
                          char **err)
{
    const char *directory;
    (void)vm;
    (void)args;
    (void)argc;
    (void)err;

    directory = getenv("TMPDIR");
    if (directory != NULL && directory[0] != '\0') {
        return emv_string(directory);
    }
    return emv_string("/tmp");
}

EmValue *em_host_pid(EmVm *vm, EmValue **args, size_t argc,
                     char **err)
{
    (void)vm;
    (void)args;
    (void)argc;
    (void)err;
    return emv_number((double)getpid());
}

/* Drain a child pipe without blocking on a full buffer. */
static bool host_read_available(int fd, HostBuffer *out, bool *closed)
{
    char chunk[8192];
    ssize_t got = read(fd, chunk, sizeof(chunk));

    if (got > 0) {
        return host_buffer_append(out, chunk, (size_t)got);
    }
    if (got == 0 || errno != EINTR) {
        *closed = false; /* the caller's flag means "still open" */
    }
    return true;
}

/* Run a command and capture its output. */
static EmValue *em_host_spawn(EmVm *vm, EmValue **args, size_t argc,
                              char **err)
{
    const char *command;
    EmValue *error = NULL;
    EmValue *arguments = argc > 1 ? args[1] : NULL;
    size_t count = 0;
    size_t i;
    char **argv = NULL;
    int out_pipe[2] = {-1, -1};
    int err_pipe[2] = {-1, -1};
    int exec_pipe[2] = {-1, -1};
    pid_t pid;
    HostBuffer stdout_data = {0};
    HostBuffer stderr_data = {0};
    bool out_open = true;
    bool err_open = true;
    int poll_error = 0;
    int exec_error = 0;
    int wait_status = 0;
    int status = 1;
    ssize_t got;
    EmValue *result;
    EmValue *value;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.spawn", "command", &command,
                         &error)) {
        return error;
    }
    if (arguments != NULL && !emv_is_null(arguments) &&
        !emv_is_array(arguments)) {
        return host_error("host.spawn expects argument 2 (arguments) as an array");
    }
    if (arguments != NULL && emv_is_array(arguments)) {
        count = emv_array_len(arguments);
    }
    if (count > (SIZE_MAX / sizeof(*argv)) - 2) {
        return host_error("host.spawn received too many arguments");
    }
    argv = calloc(count + 2, sizeof(*argv));
    if (argv == NULL) {
        return host_error("host.spawn could not allocate the argument array");
    }
    argv[0] = (char *)command;
    for (i = 0; i < count; i++) {
        EmValue *item = emv_array_get(arguments, i);
        if (item == NULL || !emv_is_string(item)) {
            free(argv);
            return host_error_fmt("host.spawn expects argument %zu as a string",
                                  i + 2);
        }
        argv[i + 1] = (char *)emv_as_cstr(item);
    }

    if (!host_make_pipe(out_pipe) || !host_make_pipe(err_pipe) ||
        !host_make_pipe(exec_pipe)) {
        poll_error = errno != 0 ? errno : EIO;
        goto fail_before_fork;
    }
    if (fcntl(exec_pipe[1], F_SETFD, FD_CLOEXEC) != 0) {
        poll_error = errno != 0 ? errno : EIO;
        goto fail_before_fork;
    }

    pid = fork();
    if (pid < 0) {
        poll_error = errno != 0 ? errno : EIO;
        goto fail_before_fork;
    }
    if (pid == 0) {
        close(out_pipe[0]);
        close(err_pipe[0]);
        close(exec_pipe[0]);
        if (dup2(out_pipe[1], STDOUT_FILENO) < 0 ||
            dup2(err_pipe[1], STDERR_FILENO) < 0) {
            int code = errno != 0 ? errno : EIO;
            ssize_t written = write(exec_pipe[1], &code, sizeof(code));
            (void)written; /* nothing more the child can do on failure */
            _exit(127);
        }
        if (out_pipe[1] != STDOUT_FILENO) {
            close(out_pipe[1]);
        }
        if (err_pipe[1] != STDERR_FILENO) {
            close(err_pipe[1]);
        }
        execvp(command, argv);
        {
            int code = errno != 0 ? errno : EIO;
            ssize_t written = write(exec_pipe[1], &code, sizeof(code));
            (void)written;
        }
        _exit(127);
    }

    close(out_pipe[1]);
    close(err_pipe[1]);
    close(exec_pipe[1]);
    out_pipe[1] = -1;
    err_pipe[1] = -1;
    exec_pipe[1] = -1;

    while (out_open || err_open) {
        struct pollfd fds[2];
        int map[2];
        size_t nfds = 0;
        int ready;
        size_t j;

        if (out_open) {
            fds[nfds].fd = out_pipe[0];
            fds[nfds].events = POLLIN;
            fds[nfds].revents = 0;
            map[nfds] = 0;
            nfds++;
        }
        if (err_open) {
            fds[nfds].fd = err_pipe[0];
            fds[nfds].events = POLLIN;
            fds[nfds].revents = 0;
            map[nfds] = 1;
            nfds++;
        }
        ready = poll(fds, nfds, -1);
        if (ready < 0) {
            if (errno == EINTR) {
                continue;
            }
            poll_error = errno != 0 ? errno : EIO;
            break;
        }
        for (j = 0; j < nfds; j++) {
            if (fds[j].revents == 0) {
                continue;
            }
            if (map[j] == 0) {
                if (!host_read_available(out_pipe[0], &stdout_data, &out_open)) {
                    poll_error = EIO;
                }
            } else if (!host_read_available(err_pipe[0], &stderr_data,
                                             &err_open)) {
                poll_error = EIO;
            }
        }
    }

    if (out_pipe[0] >= 0) {
        close(out_pipe[0]);
    }
    if (err_pipe[0] >= 0) {
        close(err_pipe[0]);
    }
    got = read(exec_pipe[0], &exec_error, sizeof(exec_error));
    if (got < 0 && errno == EINTR) {
        got = read(exec_pipe[0], &exec_error, sizeof(exec_error));
    }
    close(exec_pipe[0]);
    if (got < 0) {
        exec_error = 0;
    }
    while (waitpid(pid, &wait_status, 0) < 0 && errno == EINTR) {
        /* retry */
    }

    free(argv);
    if (exec_error != 0) {
        host_buffer_clear(&stdout_data);
        host_buffer_clear(&stderr_data);
        return host_errno_error("Could not spawn", command, exec_error);
    }
    if (poll_error != 0) {
        host_buffer_clear(&stdout_data);
        host_buffer_clear(&stderr_data);
        return host_errno_error("Could not spawn", command, poll_error);
    }
    if (WIFEXITED(wait_status)) {
        status = WEXITSTATUS(wait_status);
    } else if (WIFSIGNALED(wait_status)) {
        status = 128 + WTERMSIG(wait_status);
    }

    result = emv_object();
    value = emv_number((double)status);
    if (result != NULL && value != NULL) {
        emv_object_set(result, "code", value);
    }
    emv_release(value);
    value = host_buffer_value(&stdout_data);
    if (result != NULL && value != NULL) {
        emv_object_set(result, "stdout", value);
    }
    emv_release(value);
    value = host_buffer_value(&stderr_data);
    if (result != NULL && value != NULL) {
        emv_object_set(result, "stderr", value);
    }
    emv_release(value);
    host_buffer_clear(&stdout_data);
    host_buffer_clear(&stderr_data);
    if (result == NULL) {
        return NULL;
    }
    return result;

fail_before_fork:
    if (out_pipe[0] >= 0) {
        close(out_pipe[0]);
    }
    if (out_pipe[1] >= 0) {
        close(out_pipe[1]);
    }
    if (err_pipe[0] >= 0) {
        close(err_pipe[0]);
    }
    if (err_pipe[1] >= 0) {
        close(err_pipe[1]);
    }
    if (exec_pipe[0] >= 0) {
        close(exec_pipe[0]);
    }
    if (exec_pipe[1] >= 0) {
        close(exec_pipe[1]);
    }
    free(argv);
    return host_errno_error("Could not spawn", command, poll_error);
}

/* A deliberately small http:// URL parser. */
typedef struct HostUrl {
    char *host;
    char *path;
    uint16_t port;
} HostUrl;

static void host_url_clear(HostUrl *url)
{
    free(url->host);
    free(url->path);
    url->host = NULL;
    url->path = NULL;
    url->port = 0;
}

static bool host_parse_port(const char *text, size_t length, uint16_t *out)
{
    unsigned long value = 0;
    size_t i;

    if (length == 0 || length > 5) {
        return false;
    }
    for (i = 0; i < length; i++) {
        if (text[i] < '0' || text[i] > '9') {
            return false;
        }
        value = value * 10 + (unsigned long)(text[i] - '0');
    }
    if (value == 0 || value > 65535) {
        return false;
    }
    *out = (uint16_t)value;
    return true;
}

static bool host_valid_host(const char *host, size_t length)
{
    size_t i;
    if (length == 0) {
        return false;
    }
    for (i = 0; i < length; i++) {
        unsigned char c = (unsigned char)host[i];
        if (c <= ' ' || c == '@' || c == '/' || c == '\\' || c == '[' ||
            c == ']') {
            return false;
        }
    }
    return true;
}

static bool host_url_parse(const char *url, HostUrl *out, EmValue **error)
{
    static const char prefix[] = "http://";
    const char *rest;
    const char *authority_end;
    size_t authority_len;
    const char *path;
    size_t path_len;
    const char *hash;
    HostBuffer path_buffer = {0};

    if (strlen(url) < sizeof(prefix) - 1 ||
        strncasecmp(url, prefix, sizeof(prefix) - 1) != 0) {
        *error = host_error("net only supports http:// URLs");
        return false;
    }
    rest = url + sizeof(prefix) - 1;
    authority_end = rest + strcspn(rest, "/?#");
    authority_len = (size_t)(authority_end - rest);
    if (!host_valid_host(rest, authority_len)) {
        *error = host_error("net received an invalid URL host");
        return false;
    }

    if (rest[0] == '[') {
        const char *close = memchr(rest + 1, ']', authority_len - 1);
        size_t tail_len;
        if (close == NULL || close == rest + 1 ||
            !host_valid_host(rest + 1, (size_t)(close - rest - 1))) {
            *error = host_error("net received an invalid IPv6 URL host");
            return false;
        }
        out->host = host_dup_n(rest + 1, (size_t)(close - rest - 1));
        tail_len = authority_len - (size_t)(close + 1 - rest);
        if (tail_len == 0) {
            out->port = 80;
        } else if (close[1] == ':' &&
                   host_parse_port(close + 2, tail_len - 1, &out->port)) {
            /* parsed */
        } else {
            *error = host_error("net received an invalid URL port");
            goto fail;
        }
    } else {
        const char *colon = memchr(rest, ':', authority_len);
        size_t host_len = colon != NULL ? (size_t)(colon - rest) : authority_len;
        if (!host_valid_host(rest, host_len)) {
            *error = host_error("net received an invalid URL host");
            goto fail;
        }
        out->host = host_dup_n(rest, host_len);
        if (colon == NULL) {
            out->port = 80;
        } else if (!host_parse_port(colon + 1,
                                    authority_len - host_len - 1,
                                    &out->port)) {
            *error = host_error("net received an invalid URL port");
            goto fail;
        }
    }
    if (out->host == NULL) {
        *error = host_error("net could not allocate the URL host");
        goto fail;
    }

    path = authority_end;
    hash = strchr(path, '#');
    path_len = hash != NULL ? (size_t)(hash - path) : strlen(path);
    if (path_len == 0 || path[0] != '/') {
        if (!host_buffer_putc(&path_buffer, '/')) {
            *error = host_error("net could not allocate the URL path");
            goto fail;
        }
    }
    if (!host_buffer_append(&path_buffer, path, path_len)) {
        *error = host_error("net could not allocate the URL path");
        goto fail;
    }
    out->path = host_dup_n(path_buffer.data, path_buffer.len);
    if (out->path == NULL) {
        *error = host_error("net could not allocate the URL path");
        goto fail;
    }
    host_buffer_clear(&path_buffer);
    return true;

fail:
    host_buffer_clear(&path_buffer);
    host_url_clear(out);
    return false;
}

static size_t host_find_crlf(const char *text, size_t length, size_t from)
{
    size_t i;
    if (from >= length) {
        return SIZE_MAX;
    }
    for (i = from; i + 1 < length; i++) {
        if (text[i] == '\r' && text[i + 1] == '\n') {
            return i;
        }
    }
    return SIZE_MAX;
}

static void host_trim(const char **text, size_t *length)
{
    while (*length > 0 && isspace((unsigned char)**text)) {
        (*text)++;
        (*length)--;
    }
    while (*length > 0 && isspace((unsigned char)(*text)[*length - 1])) {
        (*length)--;
    }
}

static bool host_contains_ci(const char *haystack, const char *needle)
{
    size_t needle_len = strlen(needle);
    const char *p = haystack;

    if (needle_len == 0) {
        return true;
    }
    while (*p != '\0') {
        if (strncasecmp(p, needle, needle_len) == 0) {
            return true;
        }
        p++;
    }
    return false;
}

static bool host_decode_chunked(const char *body, size_t length,
                                HostBuffer *out)
{
    size_t pos = 0;

    for (;;) {
        size_t line_end = host_find_crlf(body, length, pos);
        const char *line;
        size_t line_len;
        size_t hex_len = 0;
        size_t size = 0;
        size_t i;

        if (line_end == SIZE_MAX) {
            return false;
        }
        line = body + pos;
        line_len = line_end - pos;
        while (hex_len < line_len && isspace((unsigned char)line[hex_len])) {
            hex_len++;
        }
        i = hex_len;
        while (i < line_len) {
            unsigned char c = (unsigned char)line[i];
            unsigned digit;
            if (c >= '0' && c <= '9') {
                digit = (unsigned)(c - '0');
            } else if (c >= 'a' && c <= 'f') {
                digit = (unsigned)(c - 'a' + 10);
            } else if (c >= 'A' && c <= 'F') {
                digit = (unsigned)(c - 'A' + 10);
            } else {
                break;
            }
            if (size > (SIZE_MAX - digit) / 16) {
                return false;
            }
            size = size * 16 + digit;
            i++;
        }
        if (i == hex_len) {
            return false;
        }
        while (i < line_len && line[i] != ';' &&
               isspace((unsigned char)line[i])) {
            i++;
        }
        if (i < line_len && line[i] != ';') {
            return false;
        }
        pos = line_end + 2;
        if (size == 0) {
            return true;
        }
        if (size > length - pos || length - pos - size < 2) {
            return false;
        }
        if (!host_buffer_append(out, body + pos, size)) {
            return false;
        }
        pos += size;
        if (body[pos] != '\r' || body[pos + 1] != '\n') {
            return false;
        }
        pos += 2;
    }
}

static EmValue *host_response(const char *data, size_t length,
                              EmValue **error)
{
    size_t first_line = host_find_crlf(data, length, 0);
    size_t header_end;
    size_t pos;
    int status = -1;
    EmValue *headers;
    EmValue *result;
    EmValue *value;
    const char *body;
    size_t body_len;
    EmValue *transfer;
    EmValue *content_length;
    HostBuffer decoded = {0};

    if (first_line == SIZE_MAX) {
        *error = host_error("net received an incomplete HTTP response");
        return NULL;
    }
    {
        const char *line = data;
        size_t line_len = first_line;
        const char *space = memchr(line, ' ', line_len);
        size_t code_len;
        size_t i;
        if (space == NULL ||
            (size_t)(space - line) + 1 >= line_len) {
            *error = host_error("net received a malformed HTTP status line");
            return NULL;
        }
        code_len = 0;
        for (i = (size_t)(space - line) + 1;
             i < line_len && line[i] >= '0' && line[i] <= '9'; i++) {
            if (status > (INT_MAX - (line[i] - '0')) / 10) {
                status = -1;
                break;
            }
            status = status < 0 ? (line[i] - '0') : status * 10 + (line[i] - '0');
            code_len++;
        }
        if (status < 100 || status > 999 || code_len == 0) {
            *error = host_error("net received a malformed HTTP status code");
            return NULL;
        }
    }

    header_end = SIZE_MAX;
    for (pos = first_line + 2; pos + 3 < length; pos++) {
        if (data[pos] == '\r' && data[pos + 1] == '\n' &&
            data[pos + 2] == '\r' && data[pos + 3] == '\n') {
            header_end = pos;
            break;
        }
    }
    if (header_end == SIZE_MAX) {
        *error = host_error("net received incomplete HTTP headers");
        return NULL;
    }

    headers = emv_object();
    if (headers == NULL) {
        return NULL;
    }
    pos = first_line + 2;
    while (pos < header_end) {
        size_t line_end = host_find_crlf(data, header_end - pos, pos);
        const char *line;
        size_t line_len;
        const char *colon;
        const char *key;
        size_t key_len;
        const char *val;
        size_t val_len;
        char *lower;
        size_t i;
        EmValue *text;

        if (line_end == SIZE_MAX) {
            line_end = header_end;
        }
        line = data + pos;
        line_len = line_end - pos;
        colon = memchr(line, ':', line_len);
        if (colon == NULL) {
            emv_release(headers);
            *error = host_error("net received a malformed HTTP header");
            return NULL;
        }
        key = line;
        key_len = (size_t)(colon - line);
        val = colon + 1;
        val_len = line_len - key_len - 1;
        host_trim(&key, &key_len);
        host_trim(&val, &val_len);
        if (key_len == 0) {
            emv_release(headers);
            *error = host_error("net received an empty HTTP header name");
            return NULL;
        }
        lower = host_dup_n(key, key_len);
        if (lower == NULL) {
            emv_release(headers);
            return NULL;
        }
        for (i = 0; i < key_len; i++) {
            lower[i] = (char)tolower((unsigned char)lower[i]);
        }
        text = emv_string_len(val, val_len);
        if (text == NULL) {
            free(lower);
            emv_release(headers);
            return NULL;
        }
        emv_object_set(headers, lower, text);
        emv_release(text);
        free(lower);
        pos = line_end + 2;
    }

    body = data + header_end + 4;
    body_len = length - (header_end + 4);
    transfer = emv_object_get(headers, "transfer-encoding");
    if (transfer != NULL && emv_is_string(transfer) &&
        host_contains_ci(emv_as_cstr(transfer), "chunked")) {
        if (!host_decode_chunked(body, body_len, &decoded)) {
            host_buffer_clear(&decoded);
            emv_release(headers);
            *error = host_error("net received a malformed chunked body");
            return NULL;
        }
        body = decoded.data != NULL ? decoded.data : "";
        body_len = decoded.len;
    } else {
        content_length = emv_object_get(headers, "content-length");
        if (content_length != NULL && emv_is_string(content_length)) {
            const char *text = emv_as_cstr(content_length);
            size_t wanted = 0;
            size_t i;
            for (i = 0; i < emv_strlen(content_length); i++) {
                if (text[i] < '0' || text[i] > '9') {
                    wanted = SIZE_MAX;
                    break;
                }
                if (wanted > (SIZE_MAX - (size_t)(text[i] - '0')) / 10) {
                    wanted = SIZE_MAX;
                    break;
                }
                wanted = wanted * 10 + (size_t)(text[i] - '0');
            }
            if (wanted == SIZE_MAX || wanted > body_len) {
                host_buffer_clear(&decoded);
                emv_release(headers);
                *error = host_error("net received an invalid Content-Length");
                return NULL;
            }
            body_len = wanted;
        }
    }

    result = emv_object();
    value = emv_number((double)status);
    if (result != NULL && value != NULL) {
        emv_object_set(result, "status", value);
    }
    emv_release(value);
    if (result != NULL) {
        emv_object_set(result, "headers", headers);
    }
    emv_release(headers);
    value = emv_string_len(body, body_len);
    if (result != NULL && value != NULL) {
        emv_object_set(result, "body", value);
    }
    emv_release(value);
    host_buffer_clear(&decoded);
    if (result == NULL) {
        return NULL;
    }
    return result;
}

static bool host_send_all(int fd, const char *data, size_t length,
                          EmValue **error)
{
    size_t offset = 0;
    while (offset < length) {
        ssize_t sent = send(fd, data + offset, length - offset,
#ifdef MSG_NOSIGNAL
                            MSG_NOSIGNAL
#else
                            0
#endif
        );
        if (sent > 0) {
            offset += (size_t)sent;
        } else if (sent < 0 && errno == EINTR) {
            continue;
        } else {
            *error = host_errno_error("Could not send the HTTP request", "",
                                      errno != 0 ? errno : EIO);
            return false;
        }
    }
    return true;
}

static bool host_recv_all(int fd, HostBuffer *out, EmValue **error)
{
    const size_t limit = 8u * 1024u * 1024u;
    char chunk[8192];

    for (;;) {
        ssize_t got = recv(fd, chunk, sizeof(chunk), 0);
        if (got > 0) {
            if (out->len > limit - (size_t)got) {
                *error = host_error("net response is larger than 8 MiB");
                return false;
            }
            if (!host_buffer_append(out, chunk, (size_t)got)) {
                *error = host_error("net could not allocate the response buffer");
                return false;
            }
        } else if (got == 0) {
            return true;
        } else if (errno == EINTR) {
            continue;
        } else {
            *error = host_errno_error("Could not read the HTTP response", "",
                                      errno);
            return false;
        }
    }
}

static EmValue *host_http_request(const char *function, const char *method,
                                  const char *url, const char *body,
                                  size_t body_len, EmValue *headers)
{
    HostUrl parsed = {0};
    HostBuffer request = {0};
    HostBuffer response = {0};
    EmValue *error = NULL;
    EmValue *result = NULL;
    struct addrinfo hints;
    struct addrinfo *addresses = NULL;
    struct addrinfo *address;
    struct timeval timeout;
    char port_text[16];
    int fd = -1;
    int saved_errno = 0;

    if (!host_url_parse(url, &parsed, &error)) {
        return error;
    }
    if (!host_buffer_puts(&request, method) ||
        !host_buffer_putc(&request, ' ') ||
        !host_buffer_puts(&request, parsed.path) ||
        !host_buffer_puts(&request, " HTTP/1.1\r\nHost: ") ||
        !host_buffer_puts(&request, parsed.host)) {
        error = host_error_fmt("%s could not build the request", function);
        goto done;
    }
    if (parsed.port != 80 &&
        (!host_buffer_putc(&request, ':') ||
         !host_buffer_format(&request, "%u", (unsigned)parsed.port))) {
        error = host_error_fmt("%s could not build the request", function);
        goto done;
    }
    if (!host_buffer_puts(&request, "\r\nUser-Agent: Englishmen/3.0\r\nConnection: close\r\n") ||
        !host_header_lines(headers, function, &request, &error)) {
        if (error == NULL) {
            error = host_error_fmt("%s could not build the request", function);
        }
        goto done;
    }
    if (body != NULL &&
        (!host_buffer_puts(&request, "Content-Length: ") ||
         !host_buffer_format(&request, "%zu", body_len) ||
         !host_buffer_puts(&request, "\r\nContent-Type: text/plain; charset=utf-8\r\n"))) {
        error = host_error_fmt("%s could not build the request", function);
        goto done;
    }
    if (!host_buffer_puts(&request, "\r\n") ||
        (body != NULL && !host_buffer_append(&request, body, body_len))) {
        error = host_error_fmt("%s could not build the request", function);
        goto done;
    }

    snprintf(port_text, sizeof(port_text), "%u", (unsigned)parsed.port);
    memset(&hints, 0, sizeof(hints));
    hints.ai_family = AF_UNSPEC;
    hints.ai_socktype = SOCK_STREAM;
    if (getaddrinfo(parsed.host, port_text, &hints, &addresses) != 0) {
        error = host_error_fmt("%s could not resolve '%s'", function,
                               parsed.host);
        goto done;
    }
    timeout.tv_sec = 10;
    timeout.tv_usec = 0;
    for (address = addresses; address != NULL; address = address->ai_next) {
        fd = socket(address->ai_family, address->ai_socktype,
                    address->ai_protocol);
        if (fd < 0) {
            saved_errno = errno;
            continue;
        }
        (void)setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &timeout,
                         sizeof(timeout));
        (void)setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &timeout,
                         sizeof(timeout));
        if (connect(fd, address->ai_addr, address->ai_addrlen) == 0) {
            saved_errno = 0;
            break;
        }
        saved_errno = errno != 0 ? errno : ECONNREFUSED;
        close(fd);
        fd = -1;
    }
    freeaddrinfo(addresses);
    addresses = NULL;
    if (fd < 0) {
        error = host_errno_error("Could not connect to", parsed.host,
                                 saved_errno);
        goto done;
    }

    if (!host_send_all(fd, request.data, request.len, &error) ||
        !host_recv_all(fd, &response, &error)) {
        goto done;
    }
    result = host_response(response.data != NULL ? response.data : "",
                           response.len, &error);

done:
    if (fd >= 0) {
        close(fd);
    }
    if (addresses != NULL) {
        freeaddrinfo(addresses);
    }
    host_url_clear(&parsed);
    host_buffer_clear(&request);
    host_buffer_clear(&response);
    return result != NULL ? result : error;
}

static EmValue *em_host_http_get(EmVm *vm, EmValue **args, size_t argc,
                                 char **err)
{
    const char *url;
    EmValue *error = NULL;
    EmValue *headers = argc > 1 ? args[1] : NULL;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.httpGet", "url", &url,
                         &error)) {
        return error;
    }
    return host_http_request("host.httpGet", "GET", url, NULL, 0, headers);
}

static EmValue *em_host_http_post(EmVm *vm, EmValue **args, size_t argc,
                                  char **err)
{
    const char *url;
    const char *body;
    EmValue *error = NULL;
    EmValue *headers = argc > 2 ? args[2] : NULL;

    (void)vm;
    (void)err;
    if (!host_string_arg(args, argc, 0, "host.httpPost", "url", &url,
                         &error)) {
        return error;
    }
    if (!host_string_arg(args, argc, 1, "host.httpPost", "body", &body,
                         &error)) {
        return error;
    }
    return host_http_request("host.httpPost", "POST", url, body,
                             emv_strlen(args[1]), headers);
}


/* Non-ABI OS helpers used only by the pure standard library. These are a
 * separate import so the frozen 12-key `host` module stays ABI-compatible. */
EmValue *em_stdlib_os_module(EmVm *vm)
{
    static const struct {
        const char *key;
        const char *native_name;
        EmNativeFn fn;
    } members[] = {
        {"envAll", "os.envAll", em_host_env_all},
        {"spawn", "os.spawn", em_host_spawn},
        {"httpGet", "os.httpGet", em_host_http_get},
        {"httpPost", "os.httpPost", em_host_http_post}
    };
    EmValue *module = emv_object();
    size_t i;

    (void)vm;
    if (module == NULL) {
        return NULL;
    }
    for (i = 0; i < sizeof(members) / sizeof(members[0]); i++) {
        if (!host_object_set_owned(module, members[i].key,
                                   emv_native(members[i].native_name,
                                              members[i].fn))) {
            emv_release(module);
            return NULL;
        }
    }
    return module;
}

/* ---- Stable C ABI v1: version entry points and negotiation -------------- */

uint32_t em_host_abi_version(void)
{
    return EM_ABI_VERSION;
}

uint32_t em_host_min_abi_version(void)
{
    return EM_ABI_MIN_VERSION;
}

uint32_t em_host_module_version(const char *name)
{
    if (name != NULL && strcmp(name, EM_HOST_MODULE_NAME) == 0) {
        return EM_HOST_ABI_VERSION;
    }
    return 0; /* unknown modules are not part of the stable ABI */
}

const char *em_host_module_name(void)
{
    return EM_HOST_MODULE_NAME;
}

bool em_host_supports_version(uint32_t version)
{
    return version >= EM_ABI_MIN_VERSION && version <= EM_ABI_VERSION;
}

int em_host_negotiate(uint32_t requested, EmHostNegotiation *out, char **err)
{
    EmHostNegotiation result;

    if (err != NULL) {
        *err = NULL;
    }
    memset(&result, 0, sizeof(result));
    result.requested = requested;
    result.minSupported = EM_ABI_MIN_VERSION;
    result.maxSupported = EM_ABI_VERSION;
    result.moduleVersion = EM_HOST_ABI_VERSION;

    /* Older-than-minimum versions are rejected instead of silently upcast. */
    if (!em_host_supports_version(requested)) {
        host_set_err(err, "unsupported host ABI version");
        return -1;
    }
    result.agreed = requested;
    if (out != NULL) {
        *out = result;
    }
    return 0;
}

static bool host_report_push(char ***items, size_t *count, const char *text)
{
    char *copy = host_strdup(text);
    char **grown;

    if (copy == NULL) {
        return false;
    }
    grown = realloc(*items, (*count + 1) * sizeof(*grown));
    if (grown == NULL) {
        free(copy);
        return false;
    }
    *items = grown;
    (*items)[*count] = copy;
    (*count)++;
    return true;
}

int em_host_conformance(const EmValue *module, EmHostConformance *out,
                        char **err)
{
    size_t i;
    size_t j;
    char **keys;
    size_t key_count = 0;

    if (err != NULL) {
        *err = NULL;
    }
    if (out == NULL) {
        host_set_err(err, "em_host_conformance requires a report");
        return -1;
    }
    memset(out, 0, sizeof(*out));
    if (module == NULL || !emv_is_object(module)) {
        for (i = 0; i < EM_HOST_FUNCTION_COUNT; i++) {
            if (!host_report_push(&out->missing, &out->missingCount,
                                  em_host_functions[i])) {
                goto alloc_failure;
            }
        }
        return 0;
    }

    for (i = 0; i < EM_HOST_FUNCTION_COUNT; i++) {
        EmValue *value = emv_object_get(module, em_host_functions[i]);
        if (value == NULL) {
            if (!host_report_push(&out->missing, &out->missingCount,
                                  em_host_functions[i])) {
                goto alloc_failure;
            }
        } else if (!emv_is_native(value)) {
            if (!host_report_push(&out->nonFunctions, &out->nonFunctionCount,
                                  em_host_functions[i])) {
                goto alloc_failure;
            }
        }
    }

    keys = emv_object_keys(module, &key_count);
    for (i = 0; i < key_count; i++) {
        bool required = false;
        for (j = 0; j < EM_HOST_FUNCTION_COUNT; j++) {
            if (strcmp(keys[i], em_host_functions[j]) == 0) {
                required = true;
                break;
            }
        }
        if (!required && !host_report_push(&out->extra, &out->extraCount,
                                           keys[i])) {
            for (j = 0; j < key_count; j++) {
                free(keys[j]);
            }
            free(keys);
            goto alloc_failure;
        }
    }
    for (i = 0; i < key_count; i++) {
        free(keys[i]);
    }
    free(keys);
    return 0;

alloc_failure:
    em_host_conformance_free(out);
    host_set_err(err, "em_host_conformance could not allocate its report");
    return -1;
}

void em_host_conformance_free(EmHostConformance *report)
{
    size_t i;

    if (report == NULL) {
        return;
    }
    for (i = 0; i < report->missingCount; i++) {
        free(report->missing[i]);
    }
    for (i = 0; i < report->extraCount; i++) {
        free(report->extra[i]);
    }
    for (i = 0; i < report->nonFunctionCount; i++) {
        free(report->nonFunctions[i]);
    }
    free(report->missing);
    free(report->extra);
    free(report->nonFunctions);
    memset(report, 0, sizeof(*report));
}

#define HOST_APPEND(...)                                                       \
    do {                                                                       \
        int written_ = snprintf(buffer + used, sizeof(buffer) - used,           \
                                __VA_ARGS__);                                  \
        if (written_ > 0) {                                                    \
            used += (size_t)written_;                                          \
            if (used >= sizeof(buffer)) {                                      \
                used = sizeof(buffer) - 1;                                     \
            }                                                                  \
        }                                                                      \
    } while (0)

char *em_host_conformance_summary(const EmValue *module)
{
    EmHostConformance report;
    char buffer[1024];
    size_t used = 0;
    size_t i;

    if (em_host_conformance(module, &report, NULL) != 0) {
        return NULL;
    }
    if (report.missingCount == 0 && report.extraCount == 0 &&
        report.nonFunctionCount == 0) {
        snprintf(buffer, sizeof(buffer),
                 "host module conforms to C ABI v%u (%u functions)",
                 EM_ABI_VERSION, EM_HOST_FUNCTION_COUNT);
        em_host_conformance_free(&report);
        return host_strdup(buffer);
    }

    HOST_APPEND("%s", "host module does not conform");
    if (report.missingCount > 0) {
        HOST_APPEND("%s", "; missing: ");
        for (i = 0; i < report.missingCount; i++) {
            HOST_APPEND("%s%s", i == 0 ? "" : ", ", report.missing[i]);
        }
    }
    if (report.extraCount > 0) {
        HOST_APPEND("%s", "; extra: ");
        for (i = 0; i < report.extraCount; i++) {
            HOST_APPEND("%s%s", i == 0 ? "" : ", ", report.extra[i]);
        }
    }
    if (report.nonFunctionCount > 0) {
        HOST_APPEND("%s", "; not native: ");
        for (i = 0; i < report.nonFunctionCount; i++) {
            HOST_APPEND("%s%s", i == 0 ? "" : ", ", report.nonFunctions[i]);
        }
    }
    em_host_conformance_free(&report);
    return host_strdup(buffer);
}

#undef HOST_APPEND

int em_host_register_versioned(EmVm *vm, uint32_t requested, int argc,
                               char **argv, EmHostNegotiation *out,
                               char **err)
{
    EmHostNegotiation negotiation;
    HostState *state;
    EmValue *module;
    int result;

    if (err != NULL) {
        *err = NULL;
    }
    if (em_host_negotiate(requested, &negotiation, err) != 0) {
        return -1;
    }
    if (out != NULL) {
        *out = negotiation;
    }
    if (vm == NULL) {
        host_set_err(err, "em_host_register requires a VM");
        return -1;
    }
    state = host_state_get(vm, true);
    if (state == NULL) {
        host_set_err(err, "em_host_register could not allocate host state");
        return -1;
    }
    if (!host_args_set(state, argc, argv)) {
        host_set_err(err, "em_host_register could not copy program arguments");
        return -1;
    }
    module = em_host_module(vm);
    if (module == NULL) {
        host_set_err(err, "em_host_register could not create the host module");
        return -1;
    }
    result = em_vm_register_import(vm, EM_HOST_MODULE_NAME, module);
    emv_release(module); /* the VM retains registered imports */
    if (result != 0) {
        host_set_err(err, "em_host_register could not register the host module");
        return -1;
    }
    state->module = em_vm_lookup_import(vm, EM_HOST_MODULE_NAME);
    state->abiVersion = negotiation.agreed;
    {
        EmValue *os_module = em_stdlib_os_module(vm);
        if (os_module == NULL ||
            em_vm_register_import(vm, "os", os_module) != 0) {
            if (os_module != NULL) {
                emv_release(os_module);
            }
            host_set_err(err, "em_host_register could not register the 'os' import");
            return -1;
        }
        emv_release(os_module); /* the VM retains registered imports */
    }
    return 0;
}

int em_host_register(EmVm *vm, int argc, char **argv, char **err)
{
    return em_host_register_versioned(vm, EM_ABI_VERSION, argc, argv, NULL, err);
}

EmValue *em_host_module(EmVm *vm)
{
    static const struct {
        const char *key;
        const char *native_name;
        EmNativeFn fn;
    } members[] = {
        {"args", "host.args", em_host_args},
        {"env", "host.env", em_host_env},
        {"readFile", "host.readFile", em_host_read_file},
        {"writeFile", "host.writeFile", em_host_write_file},
        {"readBytes", "host.readBytes", em_host_read_bytes},
        {"writeBytes", "host.writeBytes", em_host_write_bytes},
        {"stdout", "host.stdout", em_host_stdout},
        {"stderr", "host.stderr", em_host_stderr},
        {"exit", "host.exit", em_host_exit},
        {"cwd", "host.cwd", em_host_cwd},
        {"tempDir", "host.tempDir", em_host_temp_dir},
        {"pid", "host.pid", em_host_pid}
    };
    EmValue *module = emv_object();
    size_t i;

    (void)vm;
    if (module == NULL) {
        return NULL;
    }
    for (i = 0; i < sizeof(members) / sizeof(members[0]); i++) {
        if (!host_object_set_owned(module, members[i].key,
                                   emv_native(members[i].native_name,
                                              members[i].fn))) {
            emv_release(module);
            return NULL;
        }
    }
    return module;
}
