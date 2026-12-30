//! The desktop app (Linux, macOS, Windows, FreeBSD) and the web app (WebAssembly) start here.

#[cfg(not(target_arch = "wasm32"))]
fn main() -> eframe::Result {
    env_logger::init();
    let options = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([1100.0, 720.0])
            .with_min_inner_size([320.0, 420.0])
            .with_title("rxmltv"),
        ..Default::default()
    };
    eframe::run_native("rxmltv", options, Box::new(|cc| Ok(Box::new(rxmltv_gui::App::new(cc)))))
}

#[cfg(target_arch = "wasm32")]
fn main() {
    use eframe::wasm_bindgen::JsCast as _;

    eframe::WebLogger::init(log::LevelFilter::Info).ok();
    wasm_bindgen_futures::spawn_local(async {
        let document = web_sys::window().expect("no window").document().expect("no document");
        let canvas = document
            .get_element_by_id("the_canvas_id")
            .expect("no canvas")
            .dyn_into::<web_sys::HtmlCanvasElement>()
            .expect("not a canvas");
        let started = eframe::WebRunner::new()
            .start(canvas, eframe::WebOptions::default(), Box::new(|cc| Ok(Box::new(rxmltv_gui::App::new(cc)))))
            .await;
        if let Err(e) = started {
            log::error!("cannot start: {e:?}");
        }
    });
}
