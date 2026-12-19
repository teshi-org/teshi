//! Same-origin personal assistant launch, independent of the hosted workbench.
use gpui::prelude::*;
use serde_json::Value;
use std::{borrow::Cow, rc::Rc};
use teshi_ui::{AssistantBackend, BackendFuture, PersonalAssistantShell};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::JsFuture;

struct Browser {
    action: js_sys::Function,
    load_image: js_sys::Function,
}

impl AssistantBackend for Browser {
    fn action(&self, action: Value) {
        if let Err(error) = self
            .action
            .call1(&JsValue::NULL, &JsValue::from_str(&action.to_string()))
        {
            web_sys::console::error_1(&error);
        }
    }

    fn image(&self, id: String) -> BackendFuture<Vec<u8>> {
        let load = self.load_image.clone();
        Box::pin(async move {
            let request = load
                .call1(&JsValue::NULL, &JsValue::from_str(&id))
                .map_err(|_| "image request failed")?;
            let data = JsFuture::from(js_sys::Promise::resolve(&request))
                .await
                .map_err(|_| "image read")?;
            Ok(js_sys::Uint8Array::new(&data).to_vec())
        })
    }
}

/// Boot without a project or a hosted-Web launch token.
#[wasm_bindgen]
pub fn run_assistant(
    ready: js_sys::Function,
    error: js_sys::Function,
    action: js_sys::Function,
    load_image: js_sys::Function,
    font: Vec<u8>,
) {
    console_error_panic_hook::set_once();
    let (app, cell) = super::web_application();
    app.run(move |cx| {
        let backend = Rc::new(Browser { action, load_image });
        let fonts = cx.text_system();
        let before = fonts.all_font_names();
        if !font.is_empty()
            && let Err(e) = fonts.add_fonts(vec![Cow::Owned(font)])
        {
            web_sys::console::warn_1(&JsValue::from_str(&e.to_string()));
        }
        let family = fonts
            .all_font_names()
            .into_iter()
            .filter(|name| !before.contains(name))
            .min_by_key(|name| !(name.ends_with(" SC") || name == "Microsoft YaHei"));
        match cx.open_window(gpui::WindowOptions::default(), move |_, cx| {
            cx.new(|_| PersonalAssistantShell::new(backend, family))
        }) {
            Ok(handle) => {
                cx.activate(true);
                let update = Closure::wrap(Box::new(move |raw: String| -> bool {
                    let Ok(state) = serde_json::from_str(&raw) else {
                        return false;
                    };
                    let Ok(mut cx) = cell.try_borrow_mut() else {
                        return false;
                    };
                    let app: &mut gpui::App = std::ops::DerefMut::deref_mut(&mut cx);
                    handle
                        .update(app, |shell, _, cx| {
                            shell.update_state(state, cx);
                        })
                        .is_ok()
                }) as Box<dyn FnMut(String) -> bool>);
                if let Err(err) = ready.call1(&JsValue::NULL, update.as_ref()) {
                    web_sys::console::error_1(&err);
                }
                update.forget();
            }
            Err(e) => {
                let _ = error.call1(&JsValue::NULL, &JsValue::from_str(&e.to_string()));
            }
        }
    });
}
