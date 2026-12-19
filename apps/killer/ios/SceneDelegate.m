#import <UIKit/UIKit.h>

// winit 0.30 creates the UIWindow in ApplicationHandler::resumed. UIKit may
// reconnect the scene without recreating that window. Support either order.
static __weak UIWindowScene *gameScene;
static __weak UIWindow *gameWindow;

static void attachWindow(void) {
    UIWindow *window = gameWindow;
    UIWindowScene *scene = gameScene;
    if (!window || !scene) return;
    if (window.windowScene != scene) window.windowScene = scene;
    window.frame = scene.coordinateSpace.bounds;
    [window makeKeyAndVisible];
}

// Landscape safe-area insets are symmetric even with the cutout on the left.
int killer_right_edge_clear(void) {
    return gameScene.effectiveGeometry.interfaceOrientation == UIInterfaceOrientationLandscapeRight;
}

void killer_attach_view(void *view) {
    gameWindow = ((__bridge UIView *)view).window;
    attachWindow();
}

@interface KillerSceneDelegate : UIResponder <UIWindowSceneDelegate>
@end

@implementation KillerSceneDelegate
- (void)scene:(UIScene *)scene willConnectToSession:(UISceneSession *)session
      options:(UISceneConnectionOptions *)options {
    gameScene = (UIWindowScene *)scene;
    attachWindow();
}

- (void)sceneDidDisconnect:(UIScene *)scene {
    if (gameScene == scene) {
        gameScene = nil;
        gameWindow.windowScene = nil;
    }
}
@end
