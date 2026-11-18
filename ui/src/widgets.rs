use web_sys::HtmlInputElement;
use yew::prelude::*;

#[derive(Properties, PartialEq)]
pub struct IconProps {
    pub name: AttrValue,
}

#[function_component(Icon)]
pub fn icon(props: &IconProps) -> Html {
    let paths = match props.name.as_str() {
        "play" => "m8 5 12 7-12 7Z",
        "pause" => "M7 5h3v14H7Zm7 0h3v14h-3Z",
        "previous" => "M5 5v14m14-14L9 12l10 7Z",
        "next" => "M19 5v14M5 5l10 7-10 7Z",
        "back" => "M3 10a9 9 0 1 1 2 8M3 3v7h7",
        "forward" => "M21 10a9 9 0 1 0-2 8m2-15v7h-7",
        "volume" => "m11 5-6 4H2v6h3l6 4ZM15 8a6 6 0 0 1 0 8m3-11a10 10 0 0 1 0 14",
        "mute" => "m11 5-6 4H2v6h3l6 4Zm6 4 5 6m0-6-5 6",
        "queue" => "M4 5h16M4 9h16M4 13h8m-8 4h8m4-4 5 4-5 4Z",
        "up" => "m6 15 6-6 6 6",
        "down" => "m6 9 6 6 6-6",
        "video-adjustments" => "M3 5h18v14H3Zm4 10 4-6m2 6 4-6",
        "expand" => "M8 3H3v5m13-5h5v5M3 16v5h5m13-5v5h-5",
        "shrink" => "M3 8h5V3m8 0v5h5M8 21v-5H3m18 0h-5v5",
        "captions" => "M4 4h16a2 2 0 0 1 2 2v12a2 2 0 0 1-2 2H4a2 2 0 0 1-2-2V6a2 2 0 0 1 2-2Zm6 5H7v6h3m7-6h-3v6h3",
        "music" => "M9 18V5l12-2v13M9 8l12-2M9 18a3 3 0 1 1-3-3c2 0 3 1 3 3Zm12-2a3 3 0 1 1-3-3c2 0 3 1 3 3Z",
        "lock" => "M6 10h12v11H6ZM8 10V6a4 4 0 0 1 8 0v4m-4 5v2",
        "unlock" => "M6 10h12v11H6ZM8 10V6a4 4 0 0 1 8 0m-4 9v2",
        "minus" => "M5 12h14",
        "square" => "M5 5h14v14H5Z",
        "x" => "m6 6 12 12M6 18 18 6",
        _ => "",
    };
    html! {
        <svg aria-hidden="true" width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round">
            <path d={paths}/>
            if matches!(props.name.as_str(), "back" | "forward") {
                <text x="12" y="16" text-anchor="middle" font-size="8" font-weight="700" fill="currentColor" stroke="none">{"10"}</text>
            }
        </svg>
    }
}

#[derive(Properties, PartialEq)]
pub struct IconButtonProps {
    pub label: AttrValue,
    pub icon: AttrValue,
    pub onclick: Callback<MouseEvent>,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub class: Classes,
    #[prop_or_default]
    pub expanded: Option<bool>,
}

#[function_component(IconButton)]
pub fn icon_button(props: &IconButtonProps) -> Html {
    html! {
        <button type="button" class={classes!("icon-button", props.class.clone())}
            aria-label={props.label.clone()} title={props.label.clone()}
            aria-expanded={props.expanded.map(|v| v.to_string())}
            disabled={props.disabled} onclick={props.onclick.clone()}>
            <Icon name={props.icon.clone()}/>
        </button>
    }
}

#[derive(Properties, PartialEq)]
pub struct SliderProps {
    pub label: AttrValue,
    pub value: f64,
    #[prop_or(0.0)]
    pub min: f64,
    pub max: f64,
    #[prop_or(1.0)]
    pub step: f64,
    #[prop_or_default]
    pub disabled: bool,
    #[prop_or_default]
    pub text: AttrValue,
    pub oninput: Callback<f64>,
    #[prop_or_default]
    pub oncommit: Callback<f64>,
}

#[function_component(Slider)]
pub fn slider(props: &SliderProps) -> Html {
    let input = props.oninput.clone();
    let commit = props.oncommit.clone();
    let percent = ((props.value - props.min) / (props.max - props.min) * 100.0).clamp(0.0, 100.0);
    html! {
        <input type="range" role="slider" data-slot="slider" aria-label={props.label.clone()}
            aria-valuetext={props.text.clone()} min={props.min.to_string()} max={props.max.to_string()}
            step={props.step.to_string()} value={props.value.to_string()} disabled={props.disabled}
            style={format!("--fill:{percent}%")}
            oninput={Callback::from(move |e: InputEvent| {
                if let Some(input_el) = e.target_dyn_into::<HtmlInputElement>() { input.emit(input_el.value_as_number()); }
            })}
            onchange={Callback::from(move |e: Event| {
                if let Some(input_el) = e.target_dyn_into::<HtmlInputElement>() { commit.emit(input_el.value_as_number()); }
            })}/>
    }
}
