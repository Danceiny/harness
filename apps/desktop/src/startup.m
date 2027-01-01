// WebKit may spend seconds launching its content or GPU process. Keep a
// native view above it until the document has had a chance to paint.
#import <Cocoa/Cocoa.h>
#import <WebKit/WebKit.h>

@interface HarnessStartupView : NSView
@property(nonatomic, strong) NSTextField *status;
@end

@implementation HarnessStartupView
- (BOOL)isFlipped { return YES; }
- (BOOL)isOpaque { return YES; }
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
            if (!visible) [view removeFromSuperview];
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
