#pragma once

#import <QuartzCore/CAMetalLayer.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>

typedef struct {
  const char *prefix;
  const char *directory; // Relative to the application's asset root.
} IPPIosReadSource;

typedef struct {
  const char *name; // CanvasHtml source.
  const char *file; // Relative HTML path inside the page directory.
} IPPIosWebPage;

typedef struct {
  void *container; // Borrowed, clipped UIView attached to the application's
                   // window.
  const char *directory;
  const IPPIosWebPage *pages;
  size_t count;
} IPPIosWebContent;

// Pass NULL for web when the application supplies no pages. Keep the optional
// WebKit container and page table alive and the main queue running until
// return. Call once on a dedicated thread. Keep the layer, array and strings
// alive throughout the call. The Host listens on loopback only.
bool ipp_ios_run(CAMetalLayer *layer, const char *assets, const char *documents,
                 uint16_t port, const IPPIosReadSource *sources, size_t count,
                 const IPPIosWebContent *web);
