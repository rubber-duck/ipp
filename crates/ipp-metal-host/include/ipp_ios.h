#pragma once

#import <QuartzCore/CAMetalLayer.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
  const char *prefix;
  const char *directory; // Relative to the application's asset root.
} IPPIosReadSource;

// Call once on a dedicated thread. Keep the layer, array and strings alive
// throughout the call. The Host listens on loopback only.
bool ipp_ios_run(CAMetalLayer *layer, const char *assets, const char *documents,
                 uint16_t port, const IPPIosReadSource *sources, size_t count);
