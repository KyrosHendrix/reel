use reel_model::{Action, LegacyPreferences, Track, View};
use serde::{de::DeserializeOwned, Serialize};
use wasm_bindgen::{prelude::*, JsCast};
use yew::Callback;

#[wasm_bindgen(inline_js = r#"
export async function reelInvoke(command, args) {
    return JSON.stringify(await window.__TAURI__.core.invoke(command, JSON.parse(args)));
}
export async function reelListen(name, callback) {
    return window.__TAURI__.event.listen(name, event => callback(JSON.stringify(event.payload)));
}
export async function reelWindow(method, args) {
    const values = JSON.parse(args);
    if (method === "setSize") values[0] = new window.__TAURI__.dpi.LogicalSize(values[0].width, values[0].height);
    if (method === "setPosition") values[0] = new window.__TAURI__.dpi.PhysicalPosition(values[0].x, values[0].y);
    if (method === "currentMonitor") return JSON.stringify(await window.__TAURI__.window.currentMonitor());
    const result = await window.__TAURI__.window.getCurrentWindow()[method](...values);
    return JSON.stringify(result ?? null);
}
"#)]
extern "C" {
    #[wasm_bindgen(catch, js_name = reelInvoke)]
    async fn invoke(command: &str, args: &str) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = reelListen)]
    async fn listen(name: &str, callback: &js_sys::Function) -> Result<JsValue, JsValue>;
    #[wasm_bindgen(catch, js_name = reelWindow)]
    async fn window_call(method: &str, args: &str) -> Result<JsValue, JsValue>;
}

fn error(value: JsValue) -> String {
    value.as_string().unwrap_or_else(|| format!("{value:?}"))
}

fn decode<T: DeserializeOwned>(value: JsValue) -> Result<T, String> {
    serde_json::from_str(&value.as_string().ok_or("Invalid IPC response")?)
        .map_err(|e| e.to_string())
}

async fn call<T: DeserializeOwned>(command: &str, args: impl Serialize) -> Result<T, String> {
    let args = serde_json::to_string(&args).map_err(|e| e.to_string())?;
    decode(invoke(command, &args).await.map_err(error)?)
}

pub fn track_name(track: &Track) -> String {
    if let Some(title) = track.title.as_ref().filter(|s| !s.is_empty()) {
        return title.clone();
    }
    if let Some(lang) = track.lang.as_ref().filter(|s| !s.is_empty()) {
        let options = js_sys::Intl::DisplayNamesOptions::new();
        options.set_type(js_sys::Intl::DisplayNamesType::Language);
        let names = js_sys::Intl::DisplayNames::new(
            &js_sys::Array::of1(&JsValue::from_str("en")),
            options.as_ref(),
        );
        let name = js_sys::Reflect::get(names.as_ref(), &JsValue::from_str("of"))
            .ok()
            .and_then(|method| method.dyn_into::<js_sys::Function>().ok())
            .and_then(|method| method.call1(names.as_ref(), &JsValue::from_str(lang)).ok())
            .and_then(|value| value.as_string());
        return name.unwrap_or_else(|| lang.clone());
    }
    format!("Track {}", track.id)
}

pub async fn action(action: &Action) -> Result<View, String> {
    call("player_action", serde_json::json!({ "action": action })).await
}

pub async fn snapshot() -> Result<View, String> {
    let read = |key| {
        web_sys::window()
            .and_then(|w| w.local_storage().ok().flatten())
            .and_then(|s| s.get_item(key).ok().flatten())
    };
    let legacy = LegacyPreferences {
        volume: read("volume"),
        remaining: read("remaining"),
        subtitle_appearance: read("subtitle-appearance"),
    };
    call(
        "player_snapshot",
        serde_json::json!({ "legacyPreferences": legacy }),
    )
    .await
}

pub async fn window<T: DeserializeOwned>(method: &str, args: impl Serialize) -> Result<T, String> {
    let args = serde_json::to_string(&args).map_err(|e| e.to_string())?;
    decode(window_call(method, &args).await.map_err(error)?)
}

pub struct Subscription {
    stop: js_sys::Function,
    _callback: Closure<dyn FnMut(String)>,
}

impl Drop for Subscription {
    fn drop(&mut self) {
        let _ = self.stop.call0(&JsValue::NULL);
    }
}

pub async fn subscribe<T: DeserializeOwned + 'static>(
    name: &str,
    callback: Callback<T>,
) -> Result<Subscription, String> {
    let closure = Closure::new(move |payload: String| {
        if let Ok(value) = serde_json::from_str(&payload) {
            callback.emit(value);
        }
    });
    let stop = listen(name, closure.as_ref().unchecked_ref())
        .await
        .map_err(error)?
        .dyn_into::<js_sys::Function>()
        .map_err(error)?;
    Ok(Subscription {
        stop,
        _callback: closure,
    })
}
