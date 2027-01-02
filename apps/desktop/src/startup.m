// WebKit may spend seconds launching its content or GPU process. Keep a
// native view above it until the document has had a chance to paint.
#import <Cocoa/Cocoa.h>

@interface HarnessStartupView : NSView
@property(nonatomic, strong) NSTextField *status;
@end

@implementation HarnessStartupView
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)dirty {
    [[NSColor windowBackgroundColor] setFill];
    NSRectFill(dirty);
    CGFloat width = NSWidth(self.bounds);
    CGFloat rail = width >= 720 ? 200 : 0;
    CGFloat col = width - rail - 64;
    void (^bar)(CGFloat, CGFloat, CGFloat, CGFloat) =
    ^(CGFloat x, CGFloat y, CGFloat w, CGFloat h) {
        [[NSBezierPath bezierPathWithRoundedRect:NSMakeRect(x,y,w,h)
                                        xRadius:5 yRadius:5] fill];
    };
    [[NSColor tertiaryLabelColor] setFill];
    if (rail) {
        bar(24, 32, 96, 18);
        for (int i=0; i<6; i++) bar(24, 96+i*40, 112-i%3*15, 12);
    }
    [[NSColor separatorColor] setFill];
    for (int i=0; i<6; i++) {
        CGFloat y = 128+i*76;
        bar(rail+32, y, 32, 32);
        bar(rail+80, y, col*(0.52-i%3*0.09), 13);
        bar(rail+80, y+23, col*0.27, 9);
    }
}
- (void)layout {
    [super layout];
    self.status.frame = NSMakeRect(NSWidth(self.bounds)>=720 ? 232 : 32, 32,
                                   NSWidth(self.bounds)>=720 ? NSWidth(self.bounds)-260 : NSWidth(self.bounds)-48, 80);
}
@end

void harness_startup(void *ptr, bool visible) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    NSView *content = window.contentView;
    for (NSView *view in content.subviews) {
        if ([view isKindOfClass:HarnessStartupView.class]) {
            if (!visible) { [view removeFromSuperview]; NSLog(@"Harness startup cover dismissed"); }
            return;
        }
    }
    if (!visible || !content) return;
    HarnessStartupView *cover = [[HarnessStartupView alloc] initWithFrame:content.bounds];
    cover.autoresizingMask = NSViewWidthSizable | NSViewHeightSizable;
    BOOL zh = [NSLocale.preferredLanguages.firstObject hasPrefix:@"zh"];
    cover.status = [NSTextField wrappingLabelWithString:
        zh ? @"Harness   正在打开工作区…" : @"Harness   Opening workspace…"];
    cover.status.font = [NSFont systemFontOfSize:17 weight:NSFontWeightSemibold];
    [cover addSubview:cover.status];
    [content addSubview:cover];
    [cover setNeedsLayout:YES];
    [cover displayIfNeeded];
    __weak HarnessStartupView *weakCover = cover;
    dispatch_after(dispatch_time(DISPATCH_TIME_NOW, 12 * NSEC_PER_SEC), dispatch_get_main_queue(), ^{
        weakCover.status.stringValue = zh
            ? @"界面启动较慢。可从菜单栏的 Harness 图标选择“Reload window”重新加载。"
            : @"Startup is taking longer. Choose Reload window from the Harness menu bar icon.";
    });
}

static NSMutableArray<NSString *> *events;
void harness_metric(const char *stage, uint64_t ms) {
    NSString *line = [NSString stringWithFormat:@"%llu ms    %s", (unsigned long long)ms, stage];
    dispatch_async(dispatch_get_main_queue(), ^{
        if (!events) events = [NSMutableArray array];
        if (events.count >= 24) [events removeObjectAtIndex:0];
        [events addObject:line];
    });
    NSLog(@"harness.startup stage=%s elapsed_ms=%llu", stage, (unsigned long long)ms);
}

void harness_report(void) {
    BOOL zh = [NSLocale.preferredLanguages.firstObject hasPrefix:@"zh"];
    NSAlert *report = [NSAlert new];
    report.messageText = zh ? @"启动诊断 · 从程序入口开始计时" : @"Startup diagnostics · time since main";
    report.informativeText = [events componentsJoinedByString:@"\n"] ?: @"…";
    [report addButtonWithTitle:zh ? @"关闭" : @"Close"];
    [report addButtonWithTitle:zh ? @"复制诊断" : @"Copy diagnostics"];
    if ([report runModal] == NSAlertSecondButtonReturn) {
        NSPasteboard *board = NSPasteboard.generalPasteboard;
        [board clearContents];
        [board setString:report.informativeText forType:NSPasteboardTypeString];
    }
}

// Create this only after Tao owns NSApplication, before WKWebView starts.
// The actual window takes the same position and its cover keeps the hint.
static NSWindow *launchWindow;
static NSString *hint;
void harness_launch(double width, double height) {
    NSRect screen = NSScreen.mainScreen.visibleFrame;
    NSRect frame = NSMakeRect(0, 0, MIN(width, screen.size.width), MIN(height, screen.size.height - 30));
    launchWindow = [[NSWindow alloc] initWithContentRect:frame
        styleMask:NSWindowStyleMaskTitled backing:NSBackingStoreBuffered defer:NO];
    launchWindow.releasedWhenClosed = NO;
    launchWindow.title = @"Harness";
    [launchWindow center];
    harness_startup((__bridge void *)launchWindow, true);
    [launchWindow orderFront:nil];
    [launchWindow display];
}

void harness_hint(uint64_t at, uint64_t open, uint64_t blocked, uint64_t closed) {
    BOOL zh = [NSLocale.preferredLanguages.firstObject hasPrefix:@"zh"];
    NSString *time = [NSDateFormatter localizedStringFromDate:[NSDate dateWithTimeIntervalSince1970:at]
        dateStyle:NSDateFormatterShortStyle timeStyle:NSDateFormatterShortStyle];
    hint = [NSString stringWithFormat:zh
        ? @"上次同步 %@（只读） · 未结束 %llu 项，其中 %llu 项受阻 · 已结束 %llu 项"
        : @"Last sync %@ (read only) · %llu open · %llu blocked · %llu closed",
        time, (unsigned long long)open, (unsigned long long)blocked, (unsigned long long)closed];
    for (NSView *view in launchWindow.contentView.subviews) {
        if ([view isKindOfClass:HarnessStartupView.class])
            ((HarnessStartupView *)view).status.stringValue = hint;
    }
    [launchWindow displayIfNeeded];
}

void harness_transfer(void *ptr) {
    NSWindow *window = (__bridge NSWindow *)ptr;
    if (window && launchWindow) {
        [window setFrame:launchWindow.frame display:NO];
        if (hint) for (NSView *view in window.contentView.subviews) {
            if ([view isKindOfClass:HarnessStartupView.class])
                ((HarnessStartupView *)view).status.stringValue = hint;
        }
    }
    hint = nil;
}

void harness_end_launch(void) {
    [launchWindow orderOut:nil];
    launchWindow = nil;
}
