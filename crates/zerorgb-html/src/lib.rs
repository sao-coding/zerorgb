//! HTML/CSS template rendering for zerorgb LCD screens (MiniJinja + Takumi).

pub mod context;
pub mod error;
pub mod examples;
pub mod fonts;
pub mod renderer;
pub mod widget;

pub use context::{
    CpuCtx, FanCtx, GpuCtx, NetCtx, NowCtx, RamCtx, ScreenCtx, SensorCtx, SensorInput,
    TemplateContext,
};
pub use error::{Diagnostic, DiagnosticKind, HtmlError, Result};
pub use examples::{example_widgets, load_example_widget, ExampleWidgetDef};
pub use image::RgbaImage;
pub use renderer::{
    analyze_css_animations, apply_round_mask, encode_rgba_jpeg, flatten_rgba_to_rgb,
    preview_html_jpeg, AnimationPlan, HtmlRenderer, MAX_HTML_FPS, MAX_HTML_OUTPUT_BYTES,
    MAX_PERIODIC_CYCLE_MS, RENDER_TIMEOUT, TEMPLATE_FUEL_LIMIT,
};
pub use widget::{
    detect_zip_package_kind, export_design_bundle, export_widget_package, export_widget_zip,
    import_design_zip, import_widget_zip, load_widget, resolve_asset_path, save_widget,
    validate_asset_url, validate_relative_path, validate_widget_id, ImportedDesign, ParamType,
    WidgetManifest, WidgetPackage, WidgetParam, WidgetSize, ZipPackageKind, MAX_DATA_URL_BYTES,
    MAX_WIDGET_ZIP_BYTES,
};

#[cfg(test)]
mod tests;
