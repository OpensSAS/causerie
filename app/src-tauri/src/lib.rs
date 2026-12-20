//! Application Causerie : la même interface Vue que dans le navigateur, avec en plus
//! sur ordinateur une icône près de l'horloge, un badge de non-lus, une seule fenêtre
//! et le lancement au démarrage du système.

#[cfg(desktop)]
mod desktop {
    use std::sync::Mutex;

    use tauri::{
        image::Image,
        menu::{Menu, MenuItem},
        tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent},
        AppHandle, Manager, State, WebviewWindow,
    };

    /// Icône de la zone de notification, et ses deux versions (avec et sans pastille).
    pub struct Tray {
        icon: TrayIcon,
        plain: Image<'static>,
        dotted: Image<'static>,
        unread: Mutex<u32>,
    }

    const RED: [u8; 4] = [0xE5, 0x53, 0x4B, 0xFF];

    /// Pastille rouge en bas à droite d'une copie de l'icône.
    fn with_dot(base: &Image<'_>) -> Image<'static> {
        let (w, h) = (base.width(), base.height());
        let mut rgba = base.rgba().to_vec();
        let r = (w.min(h) as f32 * 0.22).max(3.0);
        let (cx, cy) = (w as f32 - r - 1.0, h as f32 - r - 1.0);
        for y in 0..h {
            for x in 0..w {
                let (dx, dy) = (x as f32 + 0.5 - cx, y as f32 + 0.5 - cy);
                if dx * dx + dy * dy <= r * r {
                    let i = ((y * w + x) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&RED);
                }
            }
        }
        Image::new_owned(rgba, w, h)
    }

    /// Petite pastille seule, posée sur l'icône de la barre des tâches (Windows).
    #[cfg(windows)]
    fn overlay_dot() -> Image<'static> {
        let size = 16u32;
        let mut rgba = vec![0u8; (size * size * 4) as usize];
        let c = size as f32 / 2.0;
        for y in 0..size {
            for x in 0..size {
                let (dx, dy) = (x as f32 + 0.5 - c, y as f32 + 0.5 - c);
                if dx * dx + dy * dy <= (c - 0.5) * (c - 0.5) {
                    let i = ((y * size + x) * 4) as usize;
                    rgba[i..i + 4].copy_from_slice(&RED);
                }
            }
        }
        Image::new_owned(rgba, size, size)
    }

    pub fn show_main(app: &AppHandle) {
        if let Some(w) = app.get_webview_window("main") {
            let _ = w.unminimize();
            let _ = w.show();
            let _ = w.set_focus();
        }
    }

    pub fn setup(app: &tauri::App) -> tauri::Result<()> {
        let plain = app.default_window_icon().cloned().expect("icône de l'application").to_owned();
        let dotted = with_dot(&plain);

        let open = MenuItem::with_id(app, "open", "Ouvrir Causerie", true, None::<&str>)?;
        let quit = MenuItem::with_id(app, "quit", "Quitter", true, None::<&str>)?;
        let menu = Menu::with_items(app, &[&open, &quit])?;

        let icon = TrayIconBuilder::with_id("main")
            .icon(plain.clone())
            .tooltip("Causerie")
            .menu(&menu)
            .show_menu_on_left_click(false)
            .on_menu_event(|app, event| match event.id().as_ref() {
                "open" => show_main(app),
                "quit" => app.exit(0),
                _ => {}
            })
            .on_tray_icon_event(|tray, event| {
                if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                    show_main(tray.app_handle());
                }
            })
            .build(app)?;

        app.manage(Tray { icon, plain, dotted, unread: Mutex::new(0) });
        Ok(())
    }

    /// Appelé par l'interface à chaque changement du nombre de non-lus.
    #[tauri::command]
    pub fn set_unread(count: u32, window: WebviewWindow, tray: State<'_, Tray>) {
        let mut last = tray.unread.lock().unwrap();
        if *last == count {
            return;
        }
        *last = count;
        let _ = tray.icon.set_icon(Some(if count > 0 { tray.dotted.clone() } else { tray.plain.clone() }));
        let tip = match count {
            0 => "Causerie".to_string(),
            1 => "Causerie : 1 non lu".to_string(),
            n => format!("Causerie : {n} non lus"),
        };
        let _ = tray.icon.set_tooltip(Some(tip));
        #[cfg(windows)]
        let _ = window.set_overlay_icon(if count > 0 { Some(overlay_dot()) } else { None });
        #[cfg(not(windows))]
        let _ = window.set_badge_count(if count > 0 { Some(count as i64) } else { None });
    }
}

#[cfg(mobile)]
#[tauri::command]
fn set_unread(_count: u32) {}

/// Partage reçu d'une autre application (Android). MainActivity copie le texte et les fichiers
/// dans le dossier de cache « partage » et écrit « partage.json » en dernier ; la page vient
/// les chercher ici.
#[cfg(mobile)]
mod share {
    use std::path::PathBuf;
    use tauri::{AppHandle, Manager};

    fn dir(app: &AppHandle) -> Result<PathBuf, String> {
        app.path().app_cache_dir().map(|d| d.join("partage")).map_err(|e| e.to_string())
    }

    /// Le partage en attente, s'il y en a un ; il n'est remis qu'une fois.
    #[tauri::command]
    pub fn share_take(app: AppHandle) -> Option<serde_json::Value> {
        let file = dir(&app).ok()?.join("partage.json");
        let text = std::fs::read_to_string(&file).ok()?;
        let _ = std::fs::remove_file(&file);
        let value = serde_json::from_str(&text).ok();
        log::info!("partage reçu : {}", if value.is_some() { "lu" } else { "illisible" });
        value
    }

    /// Contenu d'un fichier partagé, désigné par son nom dans le dossier de partage.
    #[tauri::command]
    pub fn share_read(app: AppHandle, name: String) -> Result<tauri::ipc::Response, String> {
        if name.is_empty() || name.contains(['/', '\\']) || name.starts_with('.') {
            return Err("nom de fichier refusé".into());
        }
        std::fs::read(dir(&app)?.join(&name)).map(tauri::ipc::Response::new).map_err(|e| {
            log::warn!("partage : lecture de {name} impossible : {e}");
            e.to_string()
        })
    }

    #[tauri::command]
    pub fn share_clear(app: AppHandle) {
        if let Ok(d) = dir(&app) {
            let _ = std::fs::remove_dir_all(d);
        }
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    let mut builder = tauri::Builder::default();

    #[cfg(desktop)]
    {
        // Relancer l'application ramène la fenêtre existante au lieu d'en ouvrir une seconde.
        builder = builder
            .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| desktop::show_main(app)))
            .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec!["--hidden"])))
            .invoke_handler(tauri::generate_handler![desktop::set_unread])
            // Fermer la fenêtre la cache : Causerie reste joignable depuis l'icône près de l'horloge.
            .on_window_event(|window, event| {
                if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                    api.prevent_close();
                    let _ = window.hide();
                }
            });
    }
    #[cfg(mobile)]
    {
        builder = builder.invoke_handler(tauri::generate_handler![set_unread, share::share_take, share::share_read, share::share_clear]);
    }

    builder
        // Ouvre les liens et les fichiers joints dans le navigateur / l'application du système.
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .setup(|app| {
            if cfg!(debug_assertions) {
                app.handle().plugin(
                    tauri_plugin_log::Builder::default()
                        .level(log::LevelFilter::Info)
                        .build(),
                )?;
            }
            #[cfg(desktop)]
            {
                desktop::setup(app)?;
                // Lancé au démarrage du système : on reste discret dans la zone de notification.
                if !std::env::args().any(|a| a == "--hidden") {
                    desktop::show_main(app.handle());
                }
            }
            Ok(())
        })
        .run(tauri::generate_context!())
        .expect("impossible de démarrer Causerie");
}
