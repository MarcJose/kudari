// SPDX-FileCopyrightText: 2026 Marc Jose <marc@hahn-jose.de>
// SPDX-License-Identifier: MIT
//
// The hands and eyes of tests/macos/gui.py: keys and the mouse as from a person, and what a screen
// reader finds in a program. macOS asks the user to allow both.
//
//   hands allowed                        what macOS allows this program
//   hands key CODE...                    presses keys together, by their places on the keyboard
//   hands click|rclick X Y               clicks there, counted from the upper left of the screen
//   hands drag X Y TO_X TO_Y             moves there with the left button held
//   hands tree PID                       the elements of a program, one JSON object for each line
//   hands press|menu PID PLACE NAME      does what an element does, or opens its menu
//   hands windows PID                    the places of its windows on the screen, as JSON
//
//   clang -fobjc-arc -framework Cocoa -o hands hands.m

#import <Cocoa/Cocoa.h>

static void rest(double seconds) { [NSThread sleepForTimeInterval:seconds]; }

// Keys.

static CGEventFlags flag_of(CGKeyCode code) {
    switch (code) {
        case 55: return kCGEventFlagMaskCommand;
        case 56: return kCGEventFlagMaskShift;
        case 58: return kCGEventFlagMaskAlternate;
        case 59: return kCGEventFlagMaskControl;
        default: return 0;
    }
}

// The arrows and function keys count as pressed with fn. Only they: macOS would keep it for the next
// keys as well otherwise, and takes fn with some letters for itself.
static CGEventFlags own_flags(CGKeyCode code) {
    if (code >= 123 && code <= 126) {
        return kCGEventFlagMaskSecondaryFn | kCGEventFlagMaskNumericPad;
    }
    // F5 to F12 and those around them. Return, the keypad and the letters are below.
    return code >= 96 && code <= 122 ? kCGEventFlagMaskSecondaryFn : 0;
}

static void press_keys(CGEventSourceRef source, NSArray<NSNumber *> *codes) {
    CGEventFlags held = 0;
    for (int down = 1; down >= 0; down--) {
        for (NSNumber *number in down ? codes : codes.reverseObjectEnumerator.allObjects) {
            CGKeyCode code = number.unsignedShortValue;
            CGEventFlags flag = flag_of(code);
            held = down ? held | flag : held & ~flag;
            CGEventRef event = CGEventCreateKeyboardEvent(source, code, down);
            CGEventSetFlags(event, held | own_flags(code));
            CGEventPost(kCGHIDEventTap, event);
            CFRelease(event);
            rest(0.01);
        }
    }
}

// The mouse.

static void mouse(CGEventSourceRef source, CGEventType type, CGPoint place, CGMouseButton button) {
    CGEventRef event = CGEventCreateMouseEvent(source, type, place, button);
    CGEventSetIntegerValueField(event, kCGMouseEventClickState, 1);
    CGEventPost(kCGHIDEventTap, event);
    CFRelease(event);
    rest(0.03);
}

static void drag(CGEventSourceRef source, CGPoint from, CGPoint to) {
    const int steps = 20;
    mouse(source, kCGEventMouseMoved, from, kCGMouseButtonLeft);
    mouse(source, kCGEventLeftMouseDown, from, kCGMouseButtonLeft);
    for (int step = 1; step <= steps; step++) {
        double part = (double)step / steps;
        CGPoint place = CGPointMake(from.x + (to.x - from.x) * part, from.y + (to.y - from.y) * part);
        mouse(source, kCGEventLeftMouseDragged, place, kCGMouseButtonLeft);
    }
    rest(0.2);
    mouse(source, kCGEventLeftMouseUp, to, kCGMouseButtonLeft);
}

// What a screen reader finds.

static id value_of(AXUIElementRef element, CFStringRef name) {
    CFTypeRef value = NULL;
    return AXUIElementCopyAttributeValue(element, name, &value) == kAXErrorSuccess ? CFBridgingRelease(value) : nil;
}

static id plain(id value) {
    return [value isKindOfClass:NSString.class] || [value isKindOfClass:NSNumber.class] ? value : NSNull.null;
}

static NSString *name_of(AXUIElementRef element) {
    for (NSString *key in @[ @"AXTitle", @"AXDescription" ]) {
        id text = value_of(element, (__bridge CFStringRef)key);
        if ([text isKindOfClass:NSString.class] && [text length] > 0) {
            return text;
        }
    }
    return @"";
}

static NSArray *place_of(AXUIElementRef element) {
    id origin = value_of(element, kAXPositionAttribute), extent = value_of(element, kAXSizeAttribute);
    CGPoint point = CGPointZero;
    CGSize size = CGSizeZero;
    if (origin == nil || extent == nil
        || !AXValueGetValue((__bridge AXValueRef)origin, kAXValueTypeCGPoint, &point)
        || !AXValueGetValue((__bridge AXValueRef)extent, kAXValueTypeCGSize, &size)) {
        return @[ @0, @0, @0, @0 ];
    }
    return @[ @(point.x), @(point.y), @(size.width), @(size.height) ];
}

// An element goes by the numbers of the children on the way to it.
static NSArray *children_of(AXUIElementRef element) {
    id children = value_of(element, kAXChildrenAttribute);
    return [children isKindOfClass:NSArray.class] ? children : @[];
}

static void print_json(id object) {
    NSData *data = [NSJSONSerialization dataWithJSONObject:object options:0 error:nil];
    fwrite(data.bytes, 1, data.length, stdout);
    putchar('\n');
}

static void walk(AXUIElementRef element, NSString *path, int depth) {
    CFArrayRef names = NULL;
    AXUIElementCopyActionNames(element, &names);
    NSArray *actions = names != NULL ? CFBridgingRelease(names) : @[];
    print_json(@{
        @"path" : path,
        @"role" : value_of(element, kAXRoleAttribute) ?: @"",
        @"subrole" : value_of(element, kAXSubroleAttribute) ?: @"",
        @"name" : name_of(element),
        @"value" : plain(value_of(element, kAXValueAttribute)),
        @"focused" : value_of(element, kAXFocusedAttribute) ?: @NO,
        @"enabled" : value_of(element, kAXEnabledAttribute) ?: @YES,
        @"place" : place_of(element),
        @"actions" : actions,
    });
    if (depth == 0) {
        return;
    }
    NSUInteger number = 0;
    for (id child in children_of(element)) {
        walk((__bridge AXUIElementRef)child, [path stringByAppendingFormat:@"/%lu", (unsigned long)number++], depth - 1);
    }
}

static int act(AXUIElementRef program, NSString *path, NSString *name, CFStringRef action) {
    id element = (__bridge id)program;
    for (NSString *part in [path componentsSeparatedByString:@"/"]) {
        if (part.length == 0) {
            continue;
        }
        NSArray *children = children_of((__bridge AXUIElementRef)element);
        if ((NSUInteger)part.integerValue >= children.count) {
            return 3;
        }
        element = children[part.integerValue];
    }
    AXUIElementRef found = (__bridge AXUIElementRef)element;
    // It may have changed since the test looked.
    if (![name_of(found) isEqualToString:name]) {
        return 3;
    }
    // A menu or a dialog that opens keeps the answer until it closes.
    AXUIElementSetMessagingTimeout(found, 1.0);
    AXError error = AXUIElementPerformAction(found, action);
    return error == kAXErrorSuccess || error == kAXErrorCannotComplete ? 0 : 4;
}

static void print_windows(pid_t pid) {
    CGWindowListOption which = kCGWindowListOptionOnScreenOnly | kCGWindowListExcludeDesktopElements;
    NSArray *all = CFBridgingRelease(CGWindowListCopyWindowInfo(which, kCGNullWindowID));
    NSMutableArray *found = [NSMutableArray array];
    for (NSDictionary *window in all) {
        if ([window[(id)kCGWindowOwnerPID] intValue] == pid) {
            NSDictionary *bounds = window[(id)kCGWindowBounds];
            [found addObject:@[ bounds[@"X"], bounds[@"Y"], bounds[@"Width"], bounds[@"Height"], window[(id)kCGWindowLayer] ]];
        }
    }
    print_json(found);
}

int main(int count, char **words) {
    @autoreleasepool {
        NSMutableArray<NSString *> *given = [NSMutableArray array];
        for (int number = 1; number < count; number++) {
            [given addObject:@(words[number])];
        }
        NSString *order = given.firstObject ?: @"";
        CGEventSourceRef source = CGEventSourceCreate(kCGEventSourceStateHIDSystemState);
        double (^at)(NSUInteger) = ^(NSUInteger place) { return given[place].doubleValue; };
        if ([order isEqualToString:@"allowed"]) {
            print_json(@{
                @"elements" : @(AXIsProcessTrusted()),
                @"input" : @(CGPreflightPostEventAccess()),
                @"pictures" : @(CGPreflightScreenCaptureAccess()),
            });
        } else if ([order isEqualToString:@"key"] && given.count > 1) {
            NSMutableArray *codes = [NSMutableArray array];
            for (NSUInteger number = 1; number < given.count; number++) {
                [codes addObject:@(given[number].integerValue)];
            }
            press_keys(source, codes);
        } else if (([order isEqualToString:@"click"] || [order isEqualToString:@"rclick"]) && given.count == 3) {
            BOOL right = [order isEqualToString:@"rclick"];
            CGPoint place = CGPointMake(at(1), at(2));
            CGMouseButton button = right ? kCGMouseButtonRight : kCGMouseButtonLeft;
            mouse(source, kCGEventMouseMoved, place, button);
            mouse(source, right ? kCGEventRightMouseDown : kCGEventLeftMouseDown, place, button);
            mouse(source, right ? kCGEventRightMouseUp : kCGEventLeftMouseUp, place, button);
        } else if ([order isEqualToString:@"drag"] && given.count == 5) {
            drag(source, CGPointMake(at(1), at(2)), CGPointMake(at(3), at(4)));
        } else if ([order isEqualToString:@"tree"] && given.count == 2) {
            walk((__bridge AXUIElementRef)CFBridgingRelease(AXUIElementCreateApplication(given[1].intValue)), @"", 24);
        } else if (([order isEqualToString:@"press"] || [order isEqualToString:@"menu"]) && given.count == 4) {
            id program = CFBridgingRelease(AXUIElementCreateApplication(given[1].intValue));
            CFStringRef action = [order isEqualToString:@"press"] ? kAXPressAction : kAXShowMenuAction;
            return act((__bridge AXUIElementRef)program, given[2], given[3], action);
        } else if ([order isEqualToString:@"windows"] && given.count == 2) {
            print_windows(given[1].intValue);
        } else {
            fputs("hands: see the start of hands.m\n", stderr);
            return 2;
        }
    }
    return 0;
}
