#import <Foundation/Foundation.h>

/// The display exists only as long as this object is retained.
@interface CobaltDesktop : NSObject
@property (nonatomic,readonly) uint32_t displayID;
- (nullable instancetype)initWithWidth:(uint32_t)width height:(uint32_t)height;
@end
