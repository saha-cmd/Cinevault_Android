pub mod android_bridge;
pub mod config;
pub mod db;
pub mod google_drive;
pub mod image_cache;
pub mod imdb;
pub mod media_service;
pub mod models;
pub mod tmdb;
pub mod ui;
pub mod updater;

/// Install the pure-Rust `ring` crypto provider for `rustls` / `reqwest` once per process.
pub fn init_crypto_provider() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
    });
}

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub extern "C" fn android_main(app: android_activity::AndroidApp) {
    use android_logger::Config;
    use log::LevelFilter;

    android_logger::init_once(
        Config::default()
            .with_max_level(LevelFilter::Info)
            .with_tag("CineVault"),
    );
    let prev_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("PANIC in CineVault: {info}");
        prev_hook(info);
    }));
    init_crypto_provider();
    log::info!("CineVault android_main initialized (crypto provider + logger ready)");
    android_bridge::init_android_activity(app.vm_as_ptr(), app.activity_as_ptr());

    if let Some(data_path) = app.internal_data_path() {
        let _ = std::fs::create_dir_all(&data_path);
        android_bridge::set_internal_data_path(data_path);
    }

    let native_options = eframe::NativeOptions {
        android_app: Some(app),
        renderer: eframe::Renderer::Glow,
        ..Default::default()
    };

    if let Err(err) = eframe::run_native(
        "CineVault",
        native_options,
        Box::new(|cc| Ok(Box::new(ui::app::CineVaultApp::new(cc)))),
    ) {
        log::error!("eframe exited with error: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crypto_provider_installs_cleanly() {
        init_crypto_provider();
        init_crypto_provider();
    }

    #[test]
    fn safe_area_insets_convert_to_margin() {
        let insets = android_bridge::SafeAreaInsets {
            top: 96.0,
            right: 0.0,
            bottom: 48.0,
            left: 0.0,
        };
        let margin = insets.to_egui_margin(3.0);
        assert_eq!(margin.top, 32);
        assert_eq!(margin.bottom, 16);
    }
}
