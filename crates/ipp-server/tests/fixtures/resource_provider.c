#include "ipp_resource_provider.h"
#include <string.h>

#ifndef MARKER
#define MARKER "first"
#endif
#ifndef PROVIDER_VERSION
#define PROVIDER_VERSION IPP_RESOURCE_PROVIDER_ABI_VERSION
#endif
#ifndef NULL_GENERATE
#define NULL_GENERATE 0
#endif

static uint32_t generate(const uint8_t *request, size_t request_len,
                         const uint8_t *input, size_t input_len,
                         IppResourceOutputCallback output, void *context) {
    uint32_t result = output(context, (const uint8_t *)"mesh", 4,
                             (const uint8_t *)MARKER, sizeof(MARKER) - 1);
    if (result) return 3;
    result = output(context, (const uint8_t *)"input", 5, input, input_len);
    if (result) return 3;
    const char *name = "textures/肌+normal";
    result = output(context, (const uint8_t *)name, strlen(name), input, input_len);
    if (result) return 3;
    if (request_len == 4 && memcmp(request, "fail", 4) == 0) return 2;
    if (request_len == 9 && memcmp(request, "duplicate", 9) == 0)
        return output(context, (const uint8_t *)"mesh", 4, input, input_len);
    return 0;
}

static const IppResourceProviderV1 provider = {
    PROVIDER_VERSION, sizeof(IppResourceProviderV1), NULL_GENERATE ? NULL : generate
};

const IppResourceProviderV1 *ipp_resource_provider_v1(void) { return &provider; }
