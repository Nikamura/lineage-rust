#![cfg(target_os = "android")]

include!("main.rs");

use winit::platform::android::EventLoopBuilderExtAndroid;
use winit::platform::android::activity::AndroidApp;

#[unsafe(no_mangle)]
fn android_main(app: AndroidApp) {
    android_logger::init_once(android_logger::Config::default().with_max_level(log::LevelFilter::Info));
    std::panic::set_hook(Box::new(|info| log::error!("{info}")));
    // Prefer app-private storage. Keep existing external imports readable on upgrades.
    let internal = app.internal_data_path().map(|path| path.join("L2Killer"));
    let external = app.external_data_path().map(|path| path.join("L2Killer"));
    let client = internal.iter().chain(external.iter())
        .find(|root| root.join("system/logongrp.dat").is_file())
        .cloned().or(internal).or(external);
    log::info!("Interlude asset directory: {client:?}");
    let event_loop = EventLoop::builder().with_android_app(app).build();
    let demo = option_env!("KILLER_ANDROID_DEMO") == Some("1");
    run(Args {
        client,
        chronicle: Some("interlude".into()),
        demo,
        tile: demo.then(|| "22_22".into()),
        ..Args::default()
    }, event_loop);
}
