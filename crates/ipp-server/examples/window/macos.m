// AppKit owns window/input lifetime; ANGLE borrows the CAMetalLayer. Calls are
// confined to the Host's main thread. This shim contains no IPP runtime state.
#import <AppKit/AppKit.h>
#import <QuartzCore/CAMetalLayer.h>

#include <stdint.h>
#include <string.h>

typedef struct {
    uint32_t kind, code, modifiers, length;
    double x, y, dx, dy;
    uint8_t text[128];
} IppWindowEvent;

_Static_assert(sizeof(IppWindowEvent) == 176, "Rust window event ABI");

// Equivalent to CEF's CrAppControlProtocol, without a CEF build dependency.
@interface IppApplication : NSApplication {
    BOOL sending;
}
@end
@implementation IppApplication
- (BOOL)isHandlingSendEvent { return sending; }
- (void)setHandlingSendEvent:(BOOL)value { sending = value; }
- (void)sendEvent:(NSEvent *)event {
    BOOL previous = sending;
    sending = YES;
    @try { [super sendEvent:event]; } @finally { sending = previous; }
}
@end

@interface IppView : NSView <NSWindowDelegate, NSTextInputClient> {
    IppWindowEvent events[256];
    NSUInteger count;
    NSSize lastSize;
    CGFloat lastScale;
    uint32_t textOwner;
    NSString *mark;
    NSRange selection;
    NSRect caret;
}
- (void)setTextOwner:(uint32_t)owner caret:(NSRect)bounds;
- (void)cancelMark;
- (void)key:(uint32_t)code shift:(BOOL)shift;
- (void)enqueue:(IppWindowEvent)event;
- (void)metrics;
- (uint32_t)drain:(IppWindowEvent *)output capacity:(uint32_t)capacity;
@end

@implementation IppView
- (BOOL)acceptsFirstResponder { return YES; }
- (BOOL)acceptsFirstMouse:(NSEvent *)event { return YES; }
- (BOOL)isFlipped { return YES; }
- (CALayer *)makeBackingLayer { return [CAMetalLayer layer]; }

- (void)overflow {
    // Drop the complete burst, including any partially queued UTF-8 string.
    count = 0;
    events[count++] = (IppWindowEvent){.kind = 7};
    lastSize = NSZeroSize;
    [self setTextOwner:0 caret:NSZeroRect];
}

- (void)enqueue:(IppWindowEvent)event {
    if (count && event.kind == 1 && events[count - 1].kind == 1) {
        events[count - 1] = event;
        return;
    }
    if (count == 256) {
        [self overflow];
        if (event.kind != 9) return;
    }
    events[count++] = event;
}

- (void)metrics {
    CGFloat scale = self.window.backingScaleFactor;
    NSSize size = self.bounds.size;
    if (NSEqualSizes(size, lastSize) && scale == lastScale) return;
    [self setTextOwner:0 caret:NSZeroRect];
    lastSize = size;
    lastScale = scale;
    self.layer.contentsScale = scale;
    ((CAMetalLayer *)self.layer).drawableSize = NSMakeSize(round(size.width * scale), round(size.height * scale));
    [self enqueue:(IppWindowEvent){.kind = 8, .x = round(size.width * scale), .y = round(size.height * scale), .dx = scale}];
}

- (uint32_t)drain:(IppWindowEvent *)output capacity:(uint32_t)capacity {
    uint32_t length = (uint32_t)MIN(count, capacity);
    memcpy(output, events, length * sizeof(*output));
    count -= length;
    memmove(events, events + length, count * sizeof(*events));
    return length;
}

- (void)pointer:(NSEvent *)event kind:(uint32_t)kind {
    if (kind == 2) [self cancelMark];
    NSPoint point = [self convertPoint:event.locationInWindow fromView:nil];
    [self enqueue:(IppWindowEvent){.kind = kind, .code = (uint32_t)event.buttonNumber,
        .modifiers = (event.modifierFlags & NSEventModifierFlagShift) != 0,
        .x = point.x / self.bounds.size.width, .y = point.y / self.bounds.size.height,
        .dx = kind == 4 ? -event.scrollingDeltaX : 0, .dy = kind == 4 ? -event.scrollingDeltaY : 0}];
}

- (void)mouseMoved:(NSEvent *)event { [self pointer:event kind:1]; }
- (void)mouseDragged:(NSEvent *)event { [self pointer:event kind:1]; }
- (void)rightMouseDragged:(NSEvent *)event { [self pointer:event kind:1]; }
- (void)otherMouseDragged:(NSEvent *)event { [self pointer:event kind:1]; }
- (void)mouseDown:(NSEvent *)event { [self.window makeFirstResponder:self]; [self pointer:event kind:2]; }
- (void)rightMouseDown:(NSEvent *)event { [self pointer:event kind:2]; }
- (void)otherMouseDown:(NSEvent *)event { [self pointer:event kind:2]; }
- (void)mouseUp:(NSEvent *)event { [self pointer:event kind:3]; }
- (void)rightMouseUp:(NSEvent *)event { [self pointer:event kind:3]; }
- (void)otherMouseUp:(NSEvent *)event { [self pointer:event kind:3]; }
- (void)scrollWheel:(NSEvent *)event { [self pointer:event kind:4]; }

// AppKit only needs the active marked range. Keep committed text, including
// passwords, on the IPP side of the focus boundary. The local document starts
// at the current insertion point and contains only provisional text.
- (void)clearMark {
    mark = nil;
    selection = NSMakeRange(0, 0);
}

- (void)setTextOwner:(uint32_t)owner caret:(NSRect)bounds {
    if (textOwner != owner) {
        textOwner = 0;
        [self clearMark];
        [self.inputContext discardMarkedText];
        textOwner = owner;
    }
    caret = bounds;
    [self.inputContext invalidateCharacterCoordinates];
}

- (void)cancelMark {
    if (!mark) return;
    [self clearMark];
    [self.inputContext discardMarkedText];
    [self enqueue:(IppWindowEvent){.kind = 12, .code = textOwner}];
}

- (void)sendText:(NSString *)value kind:(uint32_t)kind {
    NSData *utf8 = [value dataUsingEncoding:NSUTF8StringEncoding];
    if (!utf8.length) { [self cancelMark]; return; }
    const uint8_t *bytes = utf8.bytes;
    NSUInteger offset = 0;
    while (offset < utf8.length) {
        if (count == 256) { [self overflow]; return; }
        IppWindowEvent item = {.kind = kind, .code = textOwner,
            .x = selection.location, .y = NSMaxRange(selection)};
        NSUInteger end = MIN(utf8.length, offset + sizeof(item.text));
        if (end < utf8.length) {
            // Every record is independently decodable. All records of this
            // value are contiguous and the receiver reassembles them once.
            while ((bytes[end] & 0xC0) == 0x80) --end;
            item.modifiers = 2;
        }
        item.length = (uint32_t)(end - offset);
        memcpy(item.text, bytes + offset, item.length);
        events[count++] = item;
        offset = end;
    }
}

- (BOOL)hasMarkedText { return mark != nil; }
- (NSRange)markedRange { return mark ? NSMakeRange(0, mark.length) : NSMakeRange(NSNotFound, 0); }
- (NSRange)selectedRange { return selection; }
- (NSArray<NSAttributedStringKey> *)validAttributesForMarkedText { return @[]; }

- (NSAttributedString *)attributedSubstringForProposedRange:(NSRange)range actualRange:(NSRangePointer)actual {
    if (!mark || range.location >= mark.length) return nil;
    range.length = MIN(range.length, mark.length - range.location);
    if (actual) *actual = range;
    return [[NSAttributedString alloc] initWithString:[mark substringWithRange:range]];
}

- (NSRect)firstRectForCharacterRange:(NSRange)range actualRange:(NSRangePointer)actual {
    if (actual) *actual = selection;
    NSSize size = self.bounds.size;
    NSRect rect = NSMakeRect(caret.origin.x * size.width, caret.origin.y * size.height,
        MAX(1, caret.size.width * size.width), MAX(1, caret.size.height * size.height));
    return [self.window convertRectToScreen:[self convertRect:rect toView:nil]];
}

- (NSUInteger)characterIndexForPoint:(NSPoint)point {
    return NSPointInRect(point, [self firstRectForCharacterRange:selection actualRange:NULL])
        ? selection.location : NSNotFound;
}

- (NSString *)replacement:(id)input range:(NSRange)range {
    NSString *value = [input isKindOfClass:NSAttributedString.class] ? [input string] : input;
    if (range.location == NSNotFound) return value;
    if (range.location > mark.length || range.length > mark.length - range.location) return nil;
    return mark ? [mark stringByReplacingCharactersInRange:range withString:value] : value;
}

- (void)setMarkedText:(id)input selectedRange:(NSRange)selected replacementRange:(NSRange)range {
    if (!textOwner) return;
    NSString *value = [self replacement:input range:range];
    if (!value.length) { [self cancelMark]; return; }
    mark = [value copy];
    NSUInteger offset = range.location == NSNotFound ? 0 : range.location;
    NSUInteger start = offset + MIN(selected.location, mark.length - offset);
    selection = NSMakeRange(start, MIN(selected.length, mark.length - start));
    [self sendText:mark kind:10];
}

- (void)insertText:(id)input replacementRange:(NSRange)range {
    if (!textOwner) return;
    NSString *value = [self replacement:input range:range];
    if (!value.length) { [self cancelMark]; return; }
    [self clearMark];
    [self sendText:value kind:6];
}

- (void)unmarkText {
    if (!mark) return;
    [self clearMark];
    [self enqueue:(IppWindowEvent){.kind = 11, .code = textOwner}];
}

- (void)doCommandBySelector:(SEL)selector {
    if (selector == @selector(cancelOperation:)) [self cancelMark];
    else if (selector == @selector(insertNewline:)) [self unmarkText];
    else [super doCommandBySelector:selector];
}

- (void)key:(uint32_t)code shift:(BOOL)shift {
    [self enqueue:(IppWindowEvent){.kind = 5, .code = code, .modifiers = shift, .x = textOwner}];
}

- (void)keyDown:(NSEvent *)event {
    uint32_t code = 0;
    BOOL shift = (event.modifierFlags & NSEventModifierFlagShift) != 0;
    BOOL command = (event.modifierFlags & NSEventModifierFlagCommand) != 0;
    switch (event.keyCode) {
        case 48: code = shift ? 2 : 1; break;
        case 36: case 76: code = 3; break;
        case 53: code = 5; break;
        case 123: code = 6; break;
        case 124: code = 7; break;
        case 126: code = 8; break;
        case 125: code = 9; break;
        case 115: code = 10; break;
        case 119: code = 11; break;
        case 109: code = 13; break;
        case 51: code = 14; break;
        case 117: code = 15; break;
        case 0: if (command) code = 16; break;
    }
    // The IME gets command keys (candidate navigation, Enter, Escape)
    // while composing. Ordinary navigation remains an ordered physical key.
    if (textOwner && (mark || (!code && !command))) {
        if ([self.inputContext handleEvent:event]) return;
        if (mark && code == 5) { [self cancelMark]; return; }
        if (mark && code == 3) { [self unmarkText]; return; }
    }
    if (code) {
        [self key:code shift:shift];
    } else if (!command && !(event.modifierFlags & NSEventModifierFlagControl)) {
        if (textOwner) [self insertText:event.characters replacementRange:NSMakeRange(NSNotFound, 0)];
        else if ([event.characters isEqualToString:@" "]) [self sendText:@" " kind:6];
    }
}

- (void)blur {
    [self setTextOwner:0 caret:NSZeroRect];
    [self enqueue:(IppWindowEvent){.kind = 7}];
}

- (BOOL)resignFirstResponder {
    if (![super resignFirstResponder]) return NO;
    [self blur];
    return YES;
}

- (void)windowDidResignKey:(NSNotification *)note { [self blur]; }

- (BOOL)windowShouldClose:(NSWindow *)sender { [self enqueue:(IppWindowEvent){.kind = 9}]; return NO; }
@end

void *ipp_window_open(void) {
    if (![NSThread isMainThread]) return NULL;
    @autoreleasepool {
        [IppApplication sharedApplication];
        [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
        [NSApp finishLaunching];
        NSWindow *window = [[NSWindow alloc] initWithContentRect:NSMakeRect(0, 0, 960, 640)
            styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable | NSWindowStyleMaskMiniaturizable | NSWindowStyleMaskResizable
            backing:NSBackingStoreBuffered defer:NO];
        window.title = @"IPP — Native Demo";
        window.releasedWhenClosed = NO;
        window.contentMinSize = NSMakeSize(400, 300);
        IppView *view = [[IppView alloc] initWithFrame:NSMakeRect(0, 0, 960, 640)];
        view.wantsLayer = YES;
        window.contentView = view;
        window.delegate = view;
        window.acceptsMouseMovedEvents = YES;
        [window center];
        [window makeKeyAndOrderFront:nil];
        [window makeFirstResponder:view];
        [NSApp activateIgnoringOtherApps:YES];
        [view metrics];
        return (__bridge_retained void *)window;
    }
}

void *ipp_window_layer(void *handle) {
    NSWindow *window = (__bridge NSWindow *)handle;
    return (__bridge void *)window.contentView.layer;
}

uint32_t ipp_window_pump(void *handle, IppWindowEvent *output, uint32_t capacity) {
    @autoreleasepool {
        // Bound each pump so sustained input cannot starve the Host clock.
        for (NSUInteger i = 0; i < 256; ++i) {
            NSEvent *event = [NSApp nextEventMatchingMask:NSEventMaskAny untilDate:[NSDate distantPast]
                inMode:NSDefaultRunLoopMode dequeue:YES];
            if (!event) break;
            [NSApp sendEvent:event];
        }
        [NSApp updateWindows];
        IppView *view = (IppView *)((__bridge NSWindow *)handle).contentView;
        [view metrics];
        return [view drain:output capacity:capacity];
    }
}

void ipp_window_resize(void *handle, uint32_t width, uint32_t height) {
    NSWindow *window = (__bridge NSWindow *)handle;
    // ANGLE calculates drawable extent from bounds * contentsScale, rather
    // than preserving a caller-assigned drawableSize on its own.
    window.contentView.layer.contentsScale = (CGFloat)width / window.contentView.bounds.size.width;
    ((CAMetalLayer *)window.contentView.layer).drawableSize = NSMakeSize(width, height);
}

void ipp_window_text(void *handle, uint32_t token, double x, double y, double width, double height) {
    @autoreleasepool {
        IppView *view = (IppView *)((__bridge NSWindow *)handle).contentView;
        [view setTextOwner:token caret:NSMakeRect(x, y, width, height)];
    }
}

void ipp_window_close(void *handle) {
    @autoreleasepool {
        NSWindow *window = (__bridge_transfer NSWindow *)handle;
        [(IppView *)window.contentView setTextOwner:0 caret:NSZeroRect];
        window.delegate = nil;
        [window close];
    }
}

#ifdef IPP_INSTRUMENTATION
// Tests post AppKit pointer events and invoke the same view callbacks as
// the input method. Coordinates are normalized and resize uses logical points.
void ipp_window_test(void *handle, uint32_t kind, double x, double y) {
    @autoreleasepool {
        NSWindow *window = (__bridge NSWindow *)handle;
        IppView *view = (IppView *)window.contentView;
        NSRange current = NSMakeRange(NSNotFound, 0);
        if (kind == 5) { [view key:1 shift:NO]; return; }
        if (kind == 6) { [view insertText:@"é🙂" replacementRange:current]; return; }
        if (kind == 7) { [view blur]; return; }
        if (kind == 10) {
            NSString *text = @"漢🙂";
            if (x == 1) text = [text stringByPaddingToLength:192 withString:text startingAtIndex:0];
            [view setMarkedText:text selectedRange:NSMakeRange(text.length, 0) replacementRange:current];
            return;
        }
        if (kind == 11) { [view unmarkText]; return; }
        if (kind == 12) { [view cancelMark]; return; }
        if (kind == 8) { [window setContentSize:NSMakeSize(x, y)]; return; }
        if (kind == 9) { [window performClose:nil]; return; }
        NSEventType type = kind == 2 ? NSEventTypeLeftMouseDown : kind == 3 ? NSEventTypeLeftMouseUp : NSEventTypeMouseMoved;
        NSPoint point = [window.contentView convertPoint:NSMakePoint(x * window.contentView.bounds.size.width, y * window.contentView.bounds.size.height) toView:nil];
        NSEvent *event = [NSEvent mouseEventWithType:type location:point modifierFlags:0 timestamp:NSProcessInfo.processInfo.systemUptime
            windowNumber:window.windowNumber context:nil eventNumber:0 clickCount:1 pressure:1];
        [NSApp postEvent:event atStart:NO];
    }
}
#endif
