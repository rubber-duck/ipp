#import <CommonCrypto/CommonDigest.h>
#import <QuartzCore/CAMetalLayer.h>
#import <UIKit/UIKit.h>

#import "ipp_ios.h"
#import "gallery_sources.h"

// Record the installed binary and device conditions before opening the
// benchmark transport.
static void recordLaunch(NSURL *documents) {
  NSData *executable =
      [NSData dataWithContentsOfURL:NSBundle.mainBundle.executableURL
                            options:NSDataReadingMappedIfSafe
                              error:nil];
  if (!executable || executable.length > UINT32_MAX)
    return;
  unsigned char digest[CC_SHA256_DIGEST_LENGTH];
  CC_SHA256(executable.bytes, (CC_LONG)executable.length, digest);
  NSMutableString *hex =
      [NSMutableString stringWithCapacity:2 * sizeof(digest)];
  for (size_t i = 0; i < sizeof(digest); i++)
    [hex appendFormat:@"%02x", digest[i]];
  NSProcessInfo *process = NSProcessInfo.processInfo;
  NSDictionary *info = @{
    @"executableSha256" : hex,
    @"os" : process.operatingSystemVersionString,
    @"lowPowerAtLaunch" : @(process.lowPowerModeEnabled),
    @"thermalStateAtLaunch" : @(process.thermalState),
    @"simulator" : @(TARGET_OS_SIMULATOR),
    @"startedUnixSeconds" : @(NSDate.date.timeIntervalSince1970)
  };
  NSData *json = [NSJSONSerialization dataWithJSONObject:info
                                                 options:0
                                                   error:nil];
  [json writeToURL:[documents URLByAppendingPathComponent:@"launch.json"]
        atomically:YES];
}

@interface GallerySurface : UIView
@end

@implementation GallerySurface
+ (Class)layerClass {
  return CAMetalLayer.class;
}
@end

@interface GalleryController : UIViewController
@end

@implementation GalleryController {
  GallerySurface *_surface;
}

- (void)viewDidLoad {
  [super viewDidLoad];
  self.view.backgroundColor = UIColor.blackColor;
  _surface = [[GallerySurface alloc] initWithFrame:CGRectZero];
  [self.view addSubview:_surface];
}

- (void)viewDidLayoutSubviews {
  [super viewDidLayoutSubviews];
  // Match the native benchmark's root target and preserve its aspect ratio.
  CGSize viewport = CGSizeMake(1600, 900);
  CGRect bounds = self.view.bounds;
  CGFloat scale = MIN(bounds.size.width / viewport.width,
                      bounds.size.height / viewport.height);
  _surface.bounds =
      CGRectMake(0, 0, viewport.width * scale, viewport.height * scale);
  _surface.center = CGPointMake(CGRectGetMidX(bounds), CGRectGetMidY(bounds));
  ((CAMetalLayer *)_surface.layer).drawableSize = viewport;
}

- (void)viewDidAppear:(BOOL)animated {
  [super viewDidAppear:animated];
  static dispatch_once_t once;
  dispatch_once(&once, ^{
    UIApplication.sharedApplication.idleTimerDisabled = YES;
    CAMetalLayer *layer = (CAMetalLayer *)self->_surface.layer;
    NSString *assets = [NSBundle.mainBundle.resourcePath
        stringByAppendingPathComponent:@"GalleryAssets"];
    NSURL *documents =
        [NSFileManager.defaultManager URLsForDirectory:NSDocumentDirectory
                                             inDomains:NSUserDomainMask]
            .firstObject;
    UIView *webContainer = [[UIView alloc] initWithFrame:CGRectZero];
    webContainer.clipsToBounds = YES;
    webContainer.userInteractionEnabled = NO;
    webContainer.accessibilityElementsHidden = YES;
    [self.view insertSubview:webContainer atIndex:0];
    NSString *pages = [NSBundle.mainBundle.resourcePath stringByAppendingPathComponent:@"WebPages"];
    dispatch_async(dispatch_get_global_queue(QOS_CLASS_USER_INITIATED, 0), ^{
      @autoreleasepool {
        recordLaunch(documents);
        const IPPIosWebPage browserPages[] = {{"gallery:signal", "signal.html"}};
        const IPPIosWebContent web = {(__bridge void *)webContainer,
                                       pages.fileSystemRepresentation, browserPages, 1};
        if (!ipp_ios_run(layer, assets.fileSystemRepresentation,
                         documents.fileSystemRepresentation, 47681,
                         gallerySources, sizeof(gallerySources) / sizeof(gallerySources[0]), &web)) {
          dispatch_async(dispatch_get_main_queue(), ^{
            self.title = @"Metal Host failed";
            UILabel *error = [[UILabel alloc] initWithFrame:self.view.bounds];
            error.text = @"Metal Host failed. See the device console.";
            error.textColor = UIColor.whiteColor;
            error.textAlignment = NSTextAlignmentCenter;
            [self.view addSubview:error];
          });
        }
      }
    });
  });
}

- (BOOL)prefersStatusBarHidden {
  return YES;
}
@end

@interface GalleryScene : UIResponder <UIWindowSceneDelegate>
@property(nonatomic, strong) UIWindow *window;
@end

@implementation GalleryScene
- (void)scene:(UIScene *)scene
    willConnectToSession:(UISceneSession *)session
                 options:(UISceneConnectionOptions *)options {
  self.window = [[UIWindow alloc] initWithWindowScene:(UIWindowScene *)scene];
  self.window.rootViewController = [[GalleryController alloc] init];
  [self.window makeKeyAndVisible];
}
@end

@interface GalleryApp : UIResponder <UIApplicationDelegate>
@end

@implementation GalleryApp
@end

int main(int argc, char **argv) {
  @autoreleasepool {
    return UIApplicationMain(argc, argv, nil,
                             NSStringFromClass(GalleryApp.class));
  }
}
