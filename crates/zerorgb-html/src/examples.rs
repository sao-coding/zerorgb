//! Built-in example widgets shipped with zerorgb (`widgets/<id>` in the repository).

use crate::widget::{WidgetManifest, WidgetPackage};

pub struct ExampleWidgetDef {
    pub id: &'static str,
    pub manifest_json: &'static str,
    pub html: &'static str,
    pub css: &'static str,
}

macro_rules! example {
    ($id:literal) => {
        ExampleWidgetDef {
            id: $id,
            manifest_json: include_str!(concat!("../../../widgets/", $id, "/widget.json")),
            html: include_str!(concat!("../../../widgets/", $id, "/widget.html")),
            css: include_str!(concat!("../../../widgets/", $id, "/style.css")),
        }
    };
}

pub fn example_widgets() -> Vec<ExampleWidgetDef> {
    vec![
        example!("cpu-gpu-card"),
        example!("stat-card"),
        example!("ring"),
    ]
}

pub fn load_example_widget(id: &str) -> Option<WidgetPackage> {
    let def = example_widgets().into_iter().find(|e| e.id == id)?;
    let manifest: WidgetManifest = serde_json::from_str(def.manifest_json).ok()?;
    Some(WidgetPackage {
        manifest,
        html: def.html.to_owned(),
        css: def.css.to_owned(),
        dir: None,
    })
}
