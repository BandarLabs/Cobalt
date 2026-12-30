// macOS does not publish the virtual display API. Resolve it at runtime
// and refuse extended mode on systems without this interface. Normal
// window sharing uses only ScreenCaptureKit.
#import "DisplayBridge.h"
#import <CoreGraphics/CoreGraphics.h>

@protocol DesktopAPI <NSObject>
- (id)initWithDescriptor:(id)descriptor;
- (id)initWithWidth:(unsigned int)width height:(unsigned int)height refreshRate:(double)rate;
- (BOOL)applySettings:(id)settings;
- (uint32_t)displayID;
@end

@implementation CobaltDesktop {
    id _screen;
}
- (instancetype)initWithWidth:(uint32_t)width height:(uint32_t)height {
    self = [super init];
    if (!self || width < 320 || height < 320) return nil;
    Class desc = NSClassFromString(@"CGVirtualDisplayDescriptor");
    Class display = NSClassFromString(@"CGVirtualDisplay");
    Class mode = NSClassFromString(@"CGVirtualDisplayMode");
    Class settings = NSClassFromString(@"CGVirtualDisplaySettings");
    if (!desc || !display || !mode || !settings) return nil;
    @try {
        NSObject *info = [desc new];
        [info setValue:@"Cobalt · Kobo" forKey:@"name"];
        [info setValue:dispatch_get_main_queue() forKey:@"queue"];
        [info setValue:@(width) forKey:@"maxPixelsWide"];
        [info setValue:@(height) forKey:@"maxPixelsHigh"];
        [info setValue:@(0x4342) forKey:@"vendorID"];
        [info setValue:@(1) forKey:@"productID"];
        [info setValue:@(1) forKey:@"serialNum"];
        CGSize mm = CGSizeMake(width * 25.4 / 150, height * 25.4 / 150);
        [info setValue:[NSValue valueWithBytes:&mm objCType:@encode(CGSize)] forKey:@"sizeInMillimeters"];
        id<DesktopAPI> screen = [(id<DesktopAPI>)[display alloc] initWithDescriptor:info];
        id resolution = [(id<DesktopAPI>)[mode alloc] initWithWidth:width height:height refreshRate:60];
        if (!screen || !resolution) return nil;
        NSObject *config = [settings new];
        [config setValue:@[resolution] forKey:@"modes"];
        if (![screen applySettings:config]) return nil;
        _screen = screen;
        _displayID = screen.displayID;
        return _displayID ? self : nil;
    } @catch (NSException *exception) {
        return nil;
    }
}
@end
