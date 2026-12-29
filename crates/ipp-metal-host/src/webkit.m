// UI objects never leave the main thread. The Host retains one opaque handle
// per exact request. Navigation callbacks touch only that handle's page.
#import <Metal/Metal.h>
#import <QuartzCore/QuartzCore.h>
#import <WebKit/WebKit.h>
#if TARGET_OS_OSX
#import <AppKit/AppKit.h>
#else
#import <UIKit/UIKit.h>
#endif

// Keep in sync with PageMode in webkit.rs.
typedef NS_ENUM(uint8_t, IPPWebPageMode) {
  IPPDisplay = 0,
  IPPLocal = 1,
  IPPLocalWithHTTPS = 2,
  IPPHTTPS = 3,
};

#if TARGET_OS_OSX
static BOOL validHTTPS(NSURL *url) {
  return [url.scheme.lowercaseString isEqualToString:@"https"] &&
         url.host.length && !url.user && !url.password &&
         url.absoluteString.length < 4096;
}

bool ipp_webkit_valid_https(const char *address) {
  @autoreleasepool {
    return validHTTPS([NSURL URLWithString:@(address)]);
  }
}
#endif

#if TARGET_OS_OSX
// WebKit checks both window visibility and occlusion before scheduling DOM
// timers and animation frames. Our only viewer is the Metal compositor.
// Report that visibility while attached, without ordering a window onscreen.
@interface IPPWebLayerWindow : NSWindow
@property(nonatomic) BOOL renderingToMetal;
@property(nonatomic) BOOL interactive;
@end

@implementation IPPWebLayerWindow

- (BOOL)isVisible {
  return self.renderingToMetal || super.isVisible;
}

- (BOOL)isKeyWindow {
  // WebKit filters hover in inactive windows. This offscreen window only
  // represents the routed page. Never call makeKeyWindow or activate NSApp.
  return self.interactive || super.isKeyWindow;
}

- (NSWindowOcclusionState)occlusionState {
  return self.renderingToMetal ? NSWindowOcclusionStateVisible
                               : super.occlusionState;
}

@end
#endif

@interface IPPWebPage : NSObject <WKNavigationDelegate>
@property(nonatomic, strong) WKWebView *view;
@property(nonatomic, strong) CARenderer *renderer;
@property(nonatomic, strong) NSURL *initialURL;
@property(nonatomic, strong) id<MTLCommandQueue> queue;
@property(nonatomic, strong) id<MTLTexture> texture;
@property(nonatomic) int state;
#if TARGET_OS_OSX
@property(nonatomic, strong) IPPWebLayerWindow *window;
@property(nonatomic, strong) NSMutableArray<NSString *> *links;
@property(nonatomic) BOOL dragging;
@property(nonatomic) BOOL focused;
@property(nonatomic) IPPWebPageMode mode;
@property(nonatomic, copy) NSString *reportedURL;
#else
@property(nonatomic, strong) UIView *wrapper;
#endif
@end

@implementation IPPWebPage

- (void)webView:(WKWebView *)view
    decidePolicyForNavigationAction:(WKNavigationAction *)action
                    decisionHandler:(void (^)(WKNavigationActionPolicy))decide {
  NSURL *url = action.request.URL;
  BOOL allowed =
      action.targetFrame.isMainFrame && [url isEqual:self.initialURL];
#if TARGET_OS_OSX
  // Only an explicitly authorized page may embed HTTPS frames. Leave
  // WebKit's origin, certificate, CSP and frame policies intact.
  if (!action.targetFrame) {
    allowed = NO;
  } else if (!action.targetFrame.isMainFrame) {
    allowed = (self.mode == IPPHTTPS || self.mode == IPPLocalWithHTTPS) &&
              (validHTTPS(url) ||
               [url.absoluteString isEqualToString:@"about:blank"] ||
               [url.absoluteString isEqualToString:@"about:srcdoc"]);
  } else if (self.mode == IPPHTTPS) {
    // Keep redirects, POSTs and same-tab navigation in this remote view.
    // The client observes its location and owns the address bar and history.
    allowed = validHTTPS(url);
  } else if (action.navigationType == WKNavigationTypeLinkActivated) {
    allowed = NO;
    if (action.sourceFrame.isMainFrame && self.links.count < 16 &&
        ((url.isFileURL && url.absoluteString.length < 4096) ||
         (self.mode == IPPLocalWithHTTPS && validHTTPS(url))))
      [self.links addObject:url.absoluteString];
  }
#endif
  decide(allowed ? WKNavigationActionPolicyAllow
                 : WKNavigationActionPolicyCancel);
}

#if TARGET_OS_OSX
- (void)webView:(WKWebView *)view
    didCommitNavigation:(WKNavigation *)navigation {
  // A remote document may keep loading resources long after its first paint.
  if (self.mode == IPPHTTPS) {
    self.state = 1;
    self.reportedURL = nil;
  }
}
#endif

- (void)webView:(WKWebView *)view
    didFinishNavigation:(WKNavigation *)navigation {
  self.state = 1;
}

- (void)webView:(WKWebView *)view
    didFailNavigation:(WKNavigation *)navigation
            withError:(NSError *)error {
  if (![error.domain isEqualToString:NSURLErrorDomain] ||
      error.code != NSURLErrorCancelled)
    self.state = -1;
}

- (void)webView:(WKWebView *)view
    didFailProvisionalNavigation:(WKNavigation *)navigation
                       withError:(NSError *)error {
  if (![error.domain isEqualToString:NSURLErrorDomain] ||
      error.code != NSURLErrorCancelled)
    self.state = -1;
}

- (void)webViewWebContentProcessDidTerminate:(WKWebView *)view {
  self.state = -1;
}

- (BOOL)open:(NSURL *)file
        root:(NSURL *)root
      parent:(void *)parent
 videoScript:(const char *)videoScript {
  self.initialURL = file;
  CGRect rect = CGRectMake(0, 0, self.texture.width, self.texture.height);
  WKWebViewConfiguration *config = [WKWebViewConfiguration new];
  config.websiteDataStore = WKWebsiteDataStore.nonPersistentDataStore;
  if (@available(macOS 14.0, iOS 17.0, *)) {
    config.preferences.inactiveSchedulingPolicy =
        WKInactiveSchedulingPolicyNone;
  }
#if TARGET_OS_OSX
  // Every frame handles its own video under WebKit's origin policy. Keep
  // the script's globals separate from page code, with no native handlers.
  WKContentWorld *world = [WKContentWorld worldWithName:@"ipp.video"];
  [config.userContentController
      addUserScript:[[WKUserScript alloc]
                          initWithSource:@(videoScript)
                           injectionTime:WKUserScriptInjectionTimeAtDocumentStart
                        forMainFrameOnly:NO
                          inContentWorld:world]];
#else
  (void)videoScript;
  // Give local pages without an authored viewport one CSS pixel per point.
  NSString *viewport =
      @"if (!document.querySelector('meta[name=viewport]')) {"
       "const meta=document.createElement('meta');meta.name='viewport';"
       "meta.content='width=device-width, "
       "initial-scale=1';document.head.append(meta);}";
  [config.userContentController
      addUserScript:[[WKUserScript alloc]
                          initWithSource:viewport
                           injectionTime:WKUserScriptInjectionTimeAtDocumentEnd
                        forMainFrameOnly:YES]];
#endif
  self.view = [[WKWebView alloc] initWithFrame:rect configuration:config];
  self.view.navigationDelegate = self;
#if TARGET_OS_OSX
  (void)parent;
  self.view.wantsLayer = YES;
  // AppKit needs a window for WebKit to populate its layer tree. Never order
  // it on screen or allow desktop mouse events to reach it.
  self.window =
      [[IPPWebLayerWindow alloc] initWithContentRect:rect
                                           styleMask:NSWindowStyleMaskBorderless
                                             backing:NSBackingStoreBuffered
                                               defer:NO];
  self.window.releasedWhenClosed = NO;
  self.window.opaque = NO;
  self.window.backgroundColor = NSColor.clearColor;
  self.window.ignoresMouseEvents = YES;
  self.window.contentView.wantsLayer = YES;
  self.window.renderingToMetal = YES;
  // WebKit caches the window's activity when the view is attached.
  self.window.interactive = self.links != nil;
  [self.window.contentView addSubview:self.view];
#else
  UIView *container = (__bridge UIView *)parent;
  if (!container.window)
    return NO;
  self.view.opaque = NO;
  self.view.backgroundColor = UIColor.clearColor;
  self.view.scrollView.backgroundColor = UIColor.clearColor;
  self.view.scrollView.contentInsetAdjustmentBehavior =
      UIScrollViewContentInsetAdjustmentNever;
  self.view.userInteractionEnabled = NO;
  // CARenderer takes ownership of its root layer. Keep WebKit's backing
  // layer and its scroll view inside a separate UIKit hierarchy.
  self.wrapper = [[UIView alloc] initWithFrame:rect];
  [container addSubview:self.wrapper];
  [self.wrapper addSubview:self.view];
#endif
  [CATransaction flush];
  CGColorSpaceRef color = CGColorSpaceCreateWithName(kCGColorSpaceSRGB);
  self.renderer =
      [CARenderer rendererWithMTLTexture:self.texture
                                 options:@{
                                   kCARendererMetalCommandQueue : self.queue,
                                   kCARendererColorSpace : (__bridge id)color
                                 }];
  CGColorSpaceRelease(color);
  if (!self.renderer)
    return NO;
  self.renderer.bounds = rect;
#if TARGET_OS_OSX
  self.renderer.layer = self.view.layer;
#else
  self.renderer.layer = self.wrapper.layer;
#endif
#if TARGET_OS_OSX
  if (self.mode == IPPHTTPS)
    return validHTTPS(file) &&
           [self.view loadRequest:[NSURLRequest requestWithURL:file]] != nil;
#endif
  return [self.view loadFileURL:file allowingReadAccessToURL:root] != nil;
}

- (int)render {
  if (self.state != 1)
    return self.state;
  [self.renderer beginFrameAtTime:CACurrentMediaTime() timeStamp:NULL];
  if (CGRectIsEmpty(self.renderer.updateBounds)) {
    [self.renderer endFrame];
    return 0;
  }
  // CARenderer blends onto its destination. A full transparent clear avoids
  // accumulating prior alpha. The Metal import follows on this same queue.
  id<MTLCommandBuffer> clear = [self.queue commandBuffer];
  MTLRenderPassDescriptor *pass =
      [MTLRenderPassDescriptor renderPassDescriptor];
  pass.colorAttachments[0].texture = self.texture;
  pass.colorAttachments[0].loadAction = MTLLoadActionClear;
  pass.colorAttachments[0].storeAction = MTLStoreActionStore;
  pass.colorAttachments[0].clearColor = MTLClearColorMake(0, 0, 0, 0);
  id<MTLRenderCommandEncoder> encoder =
      [clear renderCommandEncoderWithDescriptor:pass];
  if (!encoder) {
    [self.renderer endFrame];
    return -1;
  }
  [encoder endEncoding];
  [clear commit];
  [self.renderer addUpdateRect:self.renderer.bounds];
  [self.renderer render];
  [self.renderer endFrame];
  return 1;
}

- (void)close {
  self.view.navigationDelegate = nil;
  [self.view stopLoading];
  // UIKit consults the current layer hierarchy while detaching the view.
  // Removing the renderer root first invalidates that lookup on iOS.
  [self.view removeFromSuperview];
#if TARGET_OS_OSX
  self.window.interactive = NO;
  self.window.renderingToMetal = NO;
  [self.window close];
#else
  [self.wrapper removeFromSuperview];
#endif
  self.renderer.layer = nil;
}

@end

static void onMain(dispatch_block_t block) {
  if (NSThread.isMainThread)
    block();
  else
    dispatch_sync(dispatch_get_main_queue(), block);
}

#if TARGET_OS_OSX
// Native HTML input runs on this Host's AppKit thread. Never post events to
// the desktop or send them through the application's active window.
static NSEvent *mouseEvent(IPPWebPage *page, NSEventType type, NSPoint point) {
  return [NSEvent mouseEventWithType:type
                            location:point
                       modifierFlags:0
                           timestamp:NSProcessInfo.processInfo.systemUptime
                        windowNumber:page.window.windowNumber
                             context:nil
                         eventNumber:0
                          clickCount:type == NSEventTypeMouseMoved ? 0 : 1
                            pressure:0];
}

void ipp_webkit_pointer(void *handle, uint8_t kind, uint32_t button,
                        const double *values) {
  @autoreleasepool {
    IPPWebPage *page = (__bridge IPPWebPage *)handle;
    WKWebView *view = page.view;
    if (page.state != 1 || !page.window.interactive)
      return;
    NSPoint location = NSMakePoint(values[0], values[1]);
    if (!view.isFlipped)
      location.y = NSHeight(view.bounds) - location.y;
    NSPoint point = [view convertPoint:location toView:nil];

    if (kind == 4) {
      CGEventRef wheel = CGEventCreateScrollWheelEvent2(
          NULL, kCGScrollEventUnitPixel, 2, -lround(values[3]),
          -lround(values[2]), 0);
      if (!wheel)
        return;
      NSPoint screen = [page.window convertPointToScreen:point];
      CGEventSetLocation(
          wheel,
          CGPointMake(screen.x,
                      NSMaxY(NSScreen.screens.firstObject.frame) - screen.y));
      NSEvent *event = [NSEvent eventWithCGEvent:wheel];
      if (event)
        [view scrollWheel:event];
      CFRelease(wheel);
      return;
    }

    if (kind == 1) {
      if (page.dragging) {
        [view
            mouseDragged:mouseEvent(page, NSEventTypeLeftMouseDragged, point)];
        return;
      }
      NSEvent *move = mouseEvent(page, NSEventTypeMouseMoved, point);
      for (NSTrackingArea *area in view.trackingAreas) {
        if ((area.options & NSTrackingMouseMoved) &&
            [area.owner respondsToSelector:@selector(mouseMoved:)]) {
          [area.owner mouseMoved:move];
          return;
        }
      }
      [view mouseMoved:move];
      return;
    }

    // Only primary activation belongs to the embedded page. Native context
    // menus would escape the offscreen presentation.
    if (button != 0)
      return;
    if (kind == 2) {
      if (page.window.firstResponder != view)
        [page.window makeFirstResponder:view];
      page.focused = YES;
      page.dragging = YES;
      [view mouseDown:mouseEvent(page, NSEventTypeLeftMouseDown, point)];
    } else if (kind == 3 && page.dragging) {
      page.dragging = NO;
      [view mouseUp:mouseEvent(page, NSEventTypeLeftMouseUp, point)];
    }
  }
}

void ipp_webkit_blur(void *handle) {
  @autoreleasepool {
    IPPWebPage *page = (__bridge IPPWebPage *)handle;
    page.dragging = NO;
    page.focused = NO;
    [page.window makeFirstResponder:nil];
  }
}

void ipp_webkit_text(void *handle, const uint8_t *bytes, size_t length) {
  @autoreleasepool {
    IPPWebPage *page = (__bridge IPPWebPage *)handle;
    if (page.state != 1 || !page.focused ||
        page.window.firstResponder != page.view)
      return;
    NSString *text = [[NSString alloc] initWithBytes:bytes
                                              length:length
                                            encoding:NSUTF8StringEncoding];
    [page.view insertText:text];
  }
}

void ipp_webkit_key(void *handle, uint32_t code, uint32_t modifiers) {
  @autoreleasepool {
    IPPWebPage *page = (__bridge IPPWebPage *)handle;
    if (page.state != 1 || !page.focused ||
        page.window.firstResponder != page.view)
      return;
    // Printable characters arrive once, through the committed text event.
    // Forward editing/navigation keys with their Mac virtual key codes.
    unichar character;
    unsigned short key;
    switch (code) {
    case 8:
      character = NSDeleteCharacter;
      key = 51;
      break;
    case 9:
      character = NSTabCharacter;
      key = 48;
      break;
    case 13:
      character = NSCarriageReturnCharacter;
      key = 36;
      break;
    case 27:
      character = 27;
      key = 53;
      break;
    case 33:
      character = NSPageUpFunctionKey;
      key = 116;
      break;
    case 34:
      character = NSPageDownFunctionKey;
      key = 121;
      break;
    case 35:
      character = NSEndFunctionKey;
      key = 119;
      break;
    case 36:
      character = NSHomeFunctionKey;
      key = 115;
      break;
    case 37:
      character = NSLeftArrowFunctionKey;
      key = 123;
      break;
    case 38:
      character = NSUpArrowFunctionKey;
      key = 126;
      break;
    case 39:
      character = NSRightArrowFunctionKey;
      key = 124;
      break;
    case 40:
      character = NSDownArrowFunctionKey;
      key = 125;
      break;
    case 46:
      character = NSDeleteFunctionKey;
      key = 117;
      break;
    default:
      return;
    }
    NSEventModifierFlags flags = 0;
    if (modifiers & 2)
      flags |= NSEventModifierFlagShift;
    if (modifiers & 4)
      flags |= NSEventModifierFlagControl;
    if (modifiers & 8)
      flags |= NSEventModifierFlagOption;
    if (modifiers & 128)
      flags |= NSEventModifierFlagCommand;
    NSString *characters = [NSString stringWithCharacters:&character length:1];
    for (int down = 1; down >= 0; --down) {
      NSEvent *event =
          [NSEvent keyEventWithType:down ? NSEventTypeKeyDown : NSEventTypeKeyUp
                                 location:NSZeroPoint
                            modifierFlags:flags
                                timestamp:NSProcessInfo.processInfo.systemUptime
                             windowNumber:page.window.windowNumber
                                  context:nil
                               characters:characters
              charactersIgnoringModifiers:characters
                                isARepeat:NO
                                  keyCode:key];
      if (down)
        [page.view keyDown:event];
      else
        [page.view keyUp:event];
    }
  }
}

size_t ipp_webkit_link(void *handle, char *buffer, size_t capacity) {
  @autoreleasepool {
    IPPWebPage *page = (__bridge IPPWebPage *)handle;
    NSString *link;
    if (page.mode == IPPHTTPS) {
      // Observe same-document history changes too. Suppress provisional URLs.
      NSURL *url = page.view.URL;
      if (page.state != 1 || page.view.loading || !validHTTPS(url) ||
          [page.reportedURL isEqualToString:url.absoluteString])
        return 0;
      link = url.absoluteString;
      page.reportedURL = link;
    } else {
      link = page.links.firstObject;
      if (!link)
        return 0;
      [page.links removeObjectAtIndex:0];
    }
    if (![link getCString:buffer
                maxLength:capacity
                 encoding:NSUTF8StringEncoding])
      return 0;
    return strlen(buffer);
  }
}

void ipp_webkit_pump(void) {
  @autoreleasepool {
    // The dedicated macOS executable runs the Host loop on the main thread.
    if (!NSApp) {
      [NSApplication sharedApplication];
      [NSApp setActivationPolicy:NSApplicationActivationPolicyProhibited];
      [NSApp finishLaunching];
    }
    CFRunLoopRunInMode(kCFRunLoopDefaultMode, 0, false);
  }
}
#endif

void *ipp_webkit_open(const char *file, const char *root, void *parent,
                      void *texture, void *queue, uint8_t mode,
                      const char *videoScript) {
  __block void *result = NULL;
  onMain(^{
    @autoreleasepool {
      IPPWebPage *page = [IPPWebPage new];
#if TARGET_OS_OSX
      page.mode = mode;
      if (mode != IPPDisplay)
        page.links = [NSMutableArray array];
#else
      (void)mode;
#endif
      page.texture = (__bridge id<MTLTexture>)texture;
      page.queue = (__bridge id<MTLCommandQueue>)queue;
      NSURL *url = mode == IPPHTTPS ? [NSURL URLWithString:@(file)]
                                    : [NSURL fileURLWithPath:@(file)];
      if ([page open:url
                root:[NSURL fileURLWithPath:@(root) isDirectory:YES]
              parent:parent
         videoScript:videoScript])
        result = (__bridge_retained void *)page;
      else
        [page close];
    }
  });
  return result;
}

int ipp_webkit_render(void *handle) {
  __block int result;
  onMain(^{
    @autoreleasepool {
      result = [(__bridge IPPWebPage *)handle render];
    }
  });
  return result;
}

void ipp_webkit_close(void *handle) {
  onMain(^{
    @autoreleasepool {
      IPPWebPage *page = (__bridge_transfer IPPWebPage *)handle;
      [page close];
    }
  });
}
