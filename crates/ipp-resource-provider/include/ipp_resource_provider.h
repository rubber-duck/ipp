#ifndef IPP_RESOURCE_PROVIDER_H
#define IPP_RESOURCE_PROVIDER_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define IPP_RESOURCE_PROVIDER_ABI_VERSION 1u
#define IPP_RESOURCE_PROVIDER_STATUS_OK 0u
#define IPP_RESOURCE_PROVIDER_STATUS_INVALID_INPUT 1u
#define IPP_RESOURCE_PROVIDER_STATUS_GENERATION_FAILED 2u
#define IPP_RESOURCE_PROVIDER_STATUS_OUTPUT_REJECTED 3u
#define IPP_RESOURCE_PROVIDER_STATUS_PANICKED 4u

#if defined(_WIN32)
#define IPP_RESOURCE_PROVIDER_EXPORT __declspec(dllexport)
#elif defined(__GNUC__)
#define IPP_RESOURCE_PROVIDER_EXPORT __attribute__((visibility("default")))
#else
#define IPP_RESOURCE_PROVIDER_EXPORT
#endif

/* Names are UTF-8 relative paths with no empty, '.' or '..' segments.
 * The Host copies both ranges before returning. Empty name is UTF-8 error
 * detail. Return zero to accept; any other value cancels generation. Never
 * unwind, retain these borrowed pointers or reenter the provider. Callbacks
 * run serially on the thread calling generate, with no concurrent, overlapping
 * or reentrant invocation. The Host may exclusively borrow its context. */
typedef uint32_t (*IppResourceOutputCallback)(
    void *context,
    const uint8_t *name,
    size_t name_len,
    const uint8_t *bytes,
    size_t bytes_len);

/* Immutable borrowed input ranges live through this synchronous call. Null
 * ranges are allowed only when their length is zero. Only final status zero
 * commits the complete output family; the Host discards all outputs otherwise. */
typedef uint32_t (*IppGenerateResourcesFn)(
    const uint8_t *request,
    size_t request_len,
    const uint8_t *input,
    size_t input_len,
    IppResourceOutputCallback output,
    void *context);

typedef struct IppResourceProviderV1 {
    uint32_t abi_version;
    uint32_t struct_size;
    IppGenerateResourcesFn generate;
} IppResourceProviderV1;

/* The table is immutable and remains live while its library is loaded. The
 * Host checks both version and sizeof(IppResourceProviderV1) before calling. */
typedef const IppResourceProviderV1 *(*IppResourceProviderEntry)(void);

IPP_RESOURCE_PROVIDER_EXPORT const IppResourceProviderV1 *ipp_resource_provider_v1(void);

#ifdef __cplusplus
}
#endif

#endif
